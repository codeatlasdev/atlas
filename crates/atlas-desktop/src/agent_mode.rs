//! Agent instances: an Atlas Desktop started by an agent (to debug, screenshot or record it) must never appear on the
//! user's desktop: no window on his monitors or Spaces, no Dock icon or bounce, no focus theft, no mouse/keyboard.
//!
//! It runs with `ATLAS_AGENT=1` (debug builds only: a release app ignores it) and then
//!   * its activation policy is `Prohibited` (never frontmost, no Dock icon, no menu bar takeover),
//!   * its window is ordered in outside every display, below the desktop picture, and told it is visible: it draws at
//!     full rate and is capturable, and it needs no display of its own, awake or not (measured on macOS 27: 60 frames
//!     a second and full snapshots with `NSWindow.screen` nil),
//!   * nothing in the app activates it or steals focus (`show_main` consults [`Mode::focus_allowed`]).
//!
//! This module is the pure part: the decision, and where a window goes. `agent_display.rs` does it.
//!
//! It had a virtual display until 2026-12-30: that day the window server, and the person's login with it, was killed in the
//! seconds after one was removed (the cause is not proven), and none could be made while the Mac was locked.

/// Environment variable that switches the mode on.
pub const ENV: &str = "ATLAS_AGENT";

/// How this process was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The user's own app.
    User,
    /// Started by an agent: invisible to the user.
    Agent,
}

impl Mode {
    /// `value` = the `ATLAS_AGENT` variable, `debug_build` = `cfg!(debug_assertions)`. A release app is always the user's.
    pub fn resolve(value: Option<&str>, debug_build: bool) -> Self {
        match value {
            Some("1" | "true") if debug_build => Mode::Agent,
            _ => Mode::User,
        }
    }

    pub fn current() -> Self {
        Self::resolve(std::env::var(ENV).ok().as_deref(), cfg!(debug_assertions))
    }

    /// Whether the app may raise itself, take focus, or switch Spaces.
    pub fn focus_allowed(self) -> bool {
        self == Mode::User
    }

    /// macOS activation policy: the user's app is a normal app (Dock icon, can be frontmost); an agent instance is
    /// `Prohibited` (no Dock icon or bounce, can never become frontmost, no menu bar takeover).
    pub fn policy(self) -> Policy {
        match self {
            Mode::User => Policy::Regular,
            Mode::Agent => Policy::Prohibited,
        }
    }

    /// The menu-bar tray icon is the user's; an agent instance has none (it would appear in HIS menu bar).
    pub fn tray_allowed(self) -> bool {
        self == Mode::User
    }

    /// Native UI outside the app's window (message boxes, pickers, notifications, popped menus, launched apps): the OS
    /// places it on the user's active display, so an agent instance never raises it
    /// (`native_ui.rs` is the one gate that asks).
    pub fn native_ui_allowed(self) -> bool {
        self == Mode::User
    }

    /// Whether this process registers the single-instance guard of its app id (D-Bus name on Linux, a mutex on
    /// Windows): a second launch of the user's app hands off to the first and exits. An agent instance is meant to run
    /// beside the user's app and beside other agents; with the guard it would be absorbed by his window (#281).
    /// macOS has no guard to register (LaunchServices keeps one instance per bundle id), so it only exists
    /// where `main` calls it, and for the tests that pin the rule on every OS.
    #[cfg(any(not(target_os = "macos"), test))]
    pub fn single_instance(self) -> bool {
        self == Mode::User
    }
}

/// Linux: an agent instance shows and captures only on its own private display (`atlas_core::agent_display`); `Err`
/// says why its environment points anywhere else, and the instance refuses (exit 3) instead of reaching the user.
#[cfg(target_os = "linux")]
pub fn verify_display() -> Result<(), String> {
    atlas_core::agent_display::verify_linux(|k| std::env::var(k).ok())
}

/// The macOS activation policies this app uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Regular,
    Prohibited,
}

/// A rectangle in global display coordinates (points, origin top-left like `CGDisplayBounds`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// How far from every display an agent window stands, in points.
const AWAY: f64 = 4000.0;
/// The window server draws a window one point larger on every side than AppKit says (seen as one column of pixels on the
/// user's panel): a frame has to clear a display by more than that.
const SAFE_MARGIN: f64 = 4.0;

/// Where a window of `size` goes: below and right of every display, asleep ones included, so that none shows any of it.
pub fn away(displays: &[Rect], size: (f64, f64)) -> Rect {
    let end = |edge: fn(&Rect) -> f64| displays.iter().map(edge).fold(0.0, f64::max) + AWAY;
    Rect {
        x: end(|d| d.x + d.w),
        y: end(|d| d.y + d.h),
        w: size.0,
        h: size.1,
    }
}

/// The display that shows some of a window at `frame`.
pub fn shown_on(frame: Rect, displays: &[Rect]) -> Option<&Rect> {
    let drawn = frame.outset(SAFE_MARGIN);
    displays.iter().find(|d| d.intersects(&drawn))
}

/// A top-left global frame as AppKit's bottom-left one: Cocoa's origin is the bottom-left of the PRIMARY display, and
/// `primary_h` is that display's height. `y` flips about it.
pub fn cocoa_frame(frame: Rect, primary_h: f64) -> Rect {
    Rect {
        y: primary_h - (frame.y + frame.h),
        ..frame
    }
}

/// Proof that [`show_decision`] said yes. The only way to get one; `agent_display` needs it to order the window in,
/// so no other path can show an agent window.
#[derive(Debug)]
pub struct ShowGranted(());

impl Rect {
    /// This rectangle grown by `m` on every side.
    fn outset(&self, m: f64) -> Rect {
        Rect {
            x: self.x - m,
            y: self.y - m,
            w: self.w + 2.0 * m,
            h: self.h + 2.0 * m,
        }
    }

    /// Same rectangle to within a point (AppKit may round a frame).
    fn same_as(&self, o: &Rect) -> bool {
        (self.x - o.x).abs() <= 1.0
            && (self.y - o.y).abs() <= 1.0
            && (self.w - o.w).abs() <= 1.0
            && (self.h - o.h).abs() <= 1.0
    }
}

/// The one decision before an agent window is shown: its frame, read back from AppKit after the placement, is the one it
/// was given and no display shows any of it. Any doubt keeps it hidden.
pub fn show_decision(frame: Rect, target: Rect, displays: &[Rect]) -> Result<ShowGranted, String> {
    if !frame.same_as(&target) {
        return Err(format!(
            "the placement was not applied: AppKit reports {frame:?}, the target is {target:?}"
        ));
    }
    match shown_on(frame, displays) {
        Some(d) => Err(format!("the window {frame:?} is on the display {d:?}")),
        None => Ok(ShowGranted(())),
    }
}

/// Pixel ratio of an agent window from `ATLAS_AGENT_SCALE`: `1` (a standard monitor) or `2` (retina, the default).
/// Anything else is the default: a typo must not silently give an unexpected ratio such as 3.
pub fn scale_from(value: Option<&str>) -> u32 {
    match value {
        Some("1") => 1,
        _ => 2,
    }
}

/// Which WebKit data store a webview gets. WKWebView ignores `HOME`: its default store is
/// `~/Library/WebKit/<bundle id>` of the real user, so an agent instance on the default store reads and writes the
/// user's own localStorage (incident 2026-10-22: an instance rewrote the installed app's store).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    /// The bundle's default store: the user's app only.
    Default,
    /// A persistent store of its own (`WKWebsiteDataStore(forIdentifier:)`, macOS 14+), stable per instance.
    Isolated([u8; 16]),
    /// In memory, gone at exit: an agent instance on a macOS without custom stores.
    Ephemeral,
}

/// `instance` = something unique and stable per agent instance (its debug socket path); `macos_major` = 0 off macOS.
pub fn webview_store(mode: Mode, instance: &str, macos_major: u32) -> Store {
    match mode {
        Mode::User => Store::Default,
        Mode::Agent if macos_major >= 14 || macos_major == 0 => {
            Store::Isolated(atlas_core::agent_store::id(instance))
        }
        Mode::Agent => Store::Ephemeral,
    }
}

/// The store for this process's webviews.
pub fn current_store() -> Store {
    #[cfg(target_os = "macos")]
    let major = objc2_foundation::NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion as u32;
    #[cfg(not(target_os = "macos"))]
    let major = 0; // WebKitGTK and WebView2 keep data under HOME / the instance's dirs already
    webview_store(
        Mode::current(),
        &std::env::var("ATLAS_DEBUG_SOCK").unwrap_or_default(),
        major,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_users_app_joins_the_single_instance_guard() {
        // Regression (#281): `atlas desktop --agent` on Linux exited 0 at once while the user's Atlas ran, and the
        // user's window was raised: the guard handed the agent's launch to his app.
        assert!(!Mode::resolve(Some("1"), true).single_instance());
        assert!(Mode::resolve(None, true).single_instance());
        // A release app ignores ATLAS_AGENT, so it stays the single instance it always was.
        assert!(Mode::resolve(Some("1"), false).single_instance());
    }

    #[test]
    fn an_agent_instance_never_gets_the_users_default_webkit_store() {
        // Regression: 2026-10-22, the `lab` instance wrote into ~/Library/WebKit/<the installed app's id>.
        for major in [0, 13, 14, 15, 26] {
            assert_ne!(
                webview_store(Mode::Agent, "/tmp/atlas-agent-a/debug.sock", major),
                Store::Default,
                "{major}"
            );
        }
        assert_eq!(webview_store(Mode::Agent, "x", 13), Store::Ephemeral);
        assert_eq!(webview_store(Mode::User, "x", 26), Store::Default);
    }

    #[test]
    fn each_instance_has_its_own_store_and_keeps_it_across_restarts() {
        let a = webview_store(Mode::Agent, "/tmp/atlas-agent-a/debug.sock", 26);
        assert_eq!(
            a,
            webview_store(Mode::Agent, "/tmp/atlas-agent-a/debug.sock", 26)
        );
        assert_ne!(
            a,
            webview_store(Mode::Agent, "/tmp/atlas-agent-b/debug.sock", 26)
        );
    }

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    const SIZE: (f64, f64) = (1280.0, 820.0);

    /// The displays of the machines this ran on: a laptop, one with a monitor beside, above and below it, and none (the
    /// lid is closed).
    fn desks() -> Vec<Vec<Rect>> {
        let panel = r(0.0, 0.0, 1352.0, 878.0);
        vec![
            vec![],
            vec![panel],
            vec![panel, r(-1920.0, 0.0, 1920.0, 1080.0)],
            vec![panel, r(1352.0, -200.0, 6016.0, 3384.0)],
            vec![
                panel,
                r(0.0, -1440.0, 2560.0, 1440.0),
                r(0.0, 878.0, 2560.0, 1440.0),
            ],
        ]
    }

    #[test]
    fn an_agent_window_is_on_no_display_and_only_there_is_it_shown() {
        for d in desks() {
            let t = away(&d, SIZE);
            assert_eq!((t.w, t.h), SIZE);
            assert_eq!(shown_on(t, &d), None, "{d:?}");
            assert!(show_decision(t, t, &d).is_ok(), "{d:?}");
        }
    }

    /// Incident (three agent instances started at once, pid 60923): a window at (36, 59) 1280x790 was on the built-in
    /// display for ~25 s.
    #[test]
    fn a_window_any_display_shows_is_refused_also_when_it_was_put_there() {
        let d = &desks()[1];
        let seen = r(36.0, 59.0, 1280.0, 790.0);
        assert!(
            show_decision(seen, seen, d)
                .unwrap_err()
                .contains("is on the display")
        );
        // AppKit moved it there: the frame is not the one it was given.
        assert!(
            show_decision(seen, away(d, SIZE), d)
                .unwrap_err()
                .contains("not applied")
        );
    }

    /// Incident (real run, sampled every 50 ms): a window flush with the panel's right edge (1352) was drawn from 1351,
    /// one column of the user's screen.
    #[test]
    fn a_window_that_only_touches_a_display_counts_as_shown() {
        let d = &desks()[1];
        assert!(shown_on(r(1352.0, 0.0, 1280.0, 820.0), d).is_some());
        assert!(shown_on(r(1352.0 + SAFE_MARGIN, 0.0, 1280.0, 820.0), d).is_none());
        assert!(shown_on(r(1300.0, 800.0, 600.0, 400.0), d).is_some());
    }

    /// A monitor that is plugged in later may take the place where the window stands.
    #[test]
    fn a_display_that_appears_under_the_window_is_noticed() {
        let mut d = desks()[1].clone();
        let t = away(&d, SIZE);
        d.push(r(t.x - 100.0, t.y - 100.0, 1920.0, 1080.0));
        assert!(shown_on(t, &d).is_some());
        assert_eq!(shown_on(away(&d, SIZE), &d), None);
    }

    #[test]
    fn only_a_debug_build_with_the_variable_set_is_an_agent_instance() {
        assert_eq!(Mode::resolve(Some("1"), true), Mode::Agent);
        assert_eq!(Mode::resolve(Some("true"), true), Mode::Agent);
        assert_eq!(Mode::resolve(None, true), Mode::User);
        assert_eq!(Mode::resolve(Some("0"), true), Mode::User);
        assert_eq!(Mode::resolve(Some(""), true), Mode::User);
        // a release app must never be silenced by a leftover variable
        assert_eq!(Mode::resolve(Some("1"), false), Mode::User);
    }

    #[test]
    fn an_agent_instance_has_no_dock_icon_no_tray_and_cannot_be_frontmost() {
        assert_eq!(Mode::Agent.policy(), Policy::Prohibited);
        assert!(!Mode::Agent.tray_allowed());
        assert!(!Mode::Agent.native_ui_allowed());
        assert!(Mode::User.native_ui_allowed());
        assert_eq!(Mode::User.policy(), Policy::Regular);
        assert!(Mode::User.tray_allowed());
    }

    #[test]
    fn an_agent_instance_may_never_take_focus_the_users_app_may() {
        assert!(!Mode::Agent.focus_allowed());
        assert!(Mode::User.focus_allowed());
    }

    /// Incident (first agent run): the window was placed with a top-left position but read back in AppKit's
    /// bottom-left space, so frames never matched; the conversion is its own inverse about the primary display.
    #[test]
    fn cocoa_and_global_frames_convert_both_ways_about_the_primary_display() {
        let primary_h = 878.0;
        let top_left = Rect {
            x: 1352.0,
            y: 0.0,
            w: 1280.0,
            h: 820.0,
        };
        let cocoa = cocoa_frame(top_left, primary_h);
        assert_eq!(
            cocoa,
            Rect {
                x: 1352.0,
                y: 58.0,
                w: 1280.0,
                h: 820.0
            }
        );
        assert_eq!(cocoa_frame(cocoa, primary_h), top_left);
        // a display above the primary has a negative top-left y
        let above = Rect {
            x: 0.0,
            y: -820.0,
            w: 1280.0,
            h: 820.0,
        };
        assert_eq!(cocoa_frame(above, primary_h).y, 878.0);
    }

    #[test]
    fn an_agent_window_is_retina_unless_one_is_asked_for_and_nothing_else_is_accepted() {
        assert_eq!(scale_from(None), 2);
        assert_eq!(scale_from(Some("2")), 2);
        assert_eq!(scale_from(Some("1")), 1);
        for bad in ["", "3", "0", "1.5", "retina", "-1"] {
            assert_eq!(scale_from(Some(bad)), 2, "{bad:?}");
        }
    }
}
