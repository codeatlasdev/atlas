//! State shared between a terminal's reader task, its render thread and the Tauri commands.

#[cfg(test)]
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use atlas_term::Stats;
use atlas_term::Vt;
use atlas_term::colors::Palette;
use parking_lot::{Condvar, Mutex};

use super::watchdog::Why;

pub(super) struct State {
    /// Pending physical size for the render thread.
    pub(super) size: Option<(u32, u32)>,
    pub(super) dirty: bool,
    /// The render thread must replace its surface and renderer (wake, display change, "Reload
    /// terminal"); the first reason asked wins until it has done so.
    pub(super) rebuild: Option<Why>,
    pub(super) reset: bool,
    pub(super) closed: bool,
    pub(super) stats: Stats,
    /// Cell size in physical pixels, from the renderer.
    pub(super) cell: [f32; 2],
    /// Keyboard focus is in this terminal's input sink.
    pub(super) focused: bool,
    /// Visual bell: tint the frame until then.
    pub(super) bell_until: Option<Instant>,
    /// The scrollbar thumb at the live bottom: until then after a scroll, and while the pointer is on it.
    pub(super) thumb_until: Option<Instant>,
    pub(super) thumb_held: bool,
    /// Theme colors; `term_recolor` swaps them and sets `pal_new` for the render thread.
    pub(super) pal: Palette,
    pub(super) pal_new: bool,
    /// Pending font size (pt) for the render thread (`term_set_prefs`).
    pub(super) font_pt: Option<f32>,
    /// Pending ligature setting for the renderer.
    pub(super) ligatures: Option<bool>,
    /// Font size (pt) the terminal is at, or will be once `font_pt` is applied.
    pub(super) font_cur: f32,
    /// Pending font request (`term_set_prefs`) for the render thread.
    pub(super) font_new: Option<atlas_term::FontSpec>,
    /// The font request the terminal is at, or will be once `font_new` is applied.
    pub(super) font_spec: atlas_term::FontSpec,
    /// Rows (-1..1) the content is drawn below its row grid: the sub-row offset of a smooth scroll
    /// (`wheel::term_wheel`). The render thread asks the snapshot for overscan rows while it is not 0.
    pub(super) scroll_frac: f32,
    /// While a wheel gesture runs (until this instant) frames are paced at the display's `refresh`, not at 60 Hz.
    pub(super) fast_until: Option<Instant>,
    pub(super) refresh: Duration,
    /// Physical pixels per logical pixel the terminal is drawn at (its font and swapchain are sized by it). Linux: the
    /// compositor's scale for the window, which changes when the window moves to another output.
    pub(super) scale: f64,
    /// The input method's preedit text (what is being composed, not yet committed): drawn at the cursor while it is
    /// not empty (`term_preedit`, from the page's composition events).
    pub(super) preedit: String,
    /// Rebuilds that failed in a row (reset by one that worked): at `REBUILD_GIVE_UP` the page is told on Linux.
    pub(super) rebuild_failures: u32,
}

pub(super) const BELL: Duration = Duration::from_millis(120);

/// The render thread inside one call this long is stuck.
pub(super) const STUCK_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

/// Told why nothing shows (`Shared::tell`).
pub(super) type StuckHook = Box<dyn Fn(&str) + Send + Sync>;

/// Why nothing shows in `tab`: a line in the app log under `base`, and `page` to say so.
pub(super) fn stuck_hook(
    base: std::path::PathBuf,
    tab: &str,
    page: impl Fn(&str) + Send + Sync + 'static,
) -> StuckHook {
    let tab = tab.to_string();
    Box::new(move |reason| {
        // The stream was cut and is open again: for the record, the person sees it go on.
        if reason == "cut" {
            let line = format!("tab {tab}: cut while the program ran, attached again");
            crate::diag::incident_in(&base, "terminal-stream", &line);
            return;
        }
        if !reason.is_empty() {
            crate::diag::incident_in(&base, "terminal-stuck", &format!("tab {tab}: {reason}"));
        }
        page(reason);
    })
}

pub(super) struct Shared {
    /// Since when the render thread is inside one call, and whether the page was told (`check_stuck`).
    pub(super) busy: Mutex<Option<(Instant, bool)>>,
    pub(super) on_stuck: std::sync::OnceLock<StuckHook>,
    pub(super) pumped: super::pumped::Pumped,
    pub(super) vt: Vt,
    pub(super) state: Mutex<State>,
    /// OSC 52 policy (`allow` | `ask` | `deny`), live-updatable.
    pub(super) osc52: Mutex<String>,
    pub(super) wake: Condvar,
    /// Where the native view belongs, and whether its first frame is drawn yet.
    pub(super) placement: Mutex<Placement>,
    /// Retained `NSView*` the renderer draws into; touched only on the main thread. Here, not in
    /// `Term`, so the render thread can swap it when it rebuilds the surface without ever
    /// taking the `TERMS` registry lock (see `render_loop`).
    pub(super) view: AtomicUsize,
    /// The view a rebuild replaced, kept on screen with its last picture until the new one has drawn. 0: none.
    pub(super) retired: AtomicUsize,
    /// Bytes for the pty, sent in order by one drain task (`super::drain`).
    pub(super) writer: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    /// Wheel accumulator and sub-row offset (`atlas_term::wheel`).
    pub(super) wheel: Mutex<atlas_term::wheel::Wheel>,
    /// When the last wheel event arrived: the settle task acts only if it is still the latest.
    pub(super) last_wheel: Mutex<Option<Instant>>,
    /// The output stream is over (the program exited, or its host is gone): the wheel is the terminal's.
    pub(super) ended: std::sync::atomic::AtomicBool,
    /// The button is down on a selection (`term_select_start` until `term_select_end`): a scroll extends it.
    pub(super) selecting: std::sync::atomic::AtomicBool,
}

/// hostd drops a request line over 1 MiB; base64 grows a chunk by 4/3.
const WRITE_CHUNK: usize = 512 * 1024;

impl Shared {
    pub(super) fn view(&self) -> usize {
        self.view.load(Ordering::Acquire)
    }

    pub(super) fn set_view(&self, v: usize) -> usize {
        self.view.swap(v, Ordering::AcqRel)
    }

    /// Ask the render thread for a new frame.
    pub(super) fn redraw(&self) {
        self.update(|s| s.dirty = true);
    }

    /// Ask the render thread to replace its surface and renderer, keeping the screen and scrollback.
    pub(super) fn rebuild(&self, why: Why) {
        self.update(|s| {
            s.rebuild.get_or_insert(why);
        });
    }

    /// A display was added, removed or reconfigured. A terminal whose window is still at its scale keeps its surface
    /// (a new one was a blank pane for a few frames, on every dock, lid and AirPlay change) and just draws again; a
    /// surface that did get lost fails that draw and the watchdog rebuilds it. Only a new scale needs a new surface
    /// and font. `scale`: the window's now, `None` when it cannot be read.
    #[cfg(any(target_os = "macos", test))]
    pub(super) fn screens_changed(&self, scale: Option<f64>) -> bool {
        let mut rebuilt = false;
        self.update(|s| match scale {
            Some(now) if (now - s.scale).abs() > 1e-3 => {
                s.scale = now;
                let placement = self.placement.lock();
                if let Some((x, y, w, h)) = placement.rect().filter(|_| placement.is_shown()) {
                    s.size = Some(super::native::pixel_size(x, y, w, h, now));
                }
                s.rebuild.get_or_insert(Why::Screens);
                rebuilt = true;
            }
            _ => s.dirty = true,
        });
        rebuilt
    }

    /// Wake the render thread for a change it reads outside `State` (the `placement`: a view hidden or shown). The
    /// notify goes out after taking the `State` lock, which the thread holds from its check of that change to its
    /// wait: a bare `notify_one` between the two is lost and the thread sleeps through the change (#1200).
    pub(super) fn wake_for_placement(&self) {
        self.update(|_| {});
    }

    pub(super) fn update(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock());
        self.wake.notify_one();
        self.check_stuck();
    }

    /// The render thread goes into the GPU, or into the main thread for a new surface.
    pub(super) fn busy<T>(&self, call: impl FnOnce() -> T) -> T {
        *self.busy.lock() = Some((Instant::now(), false));
        let out = call();
        if self.busy.lock().take().is_some_and(|(_, told)| told) {
            self.tell("");
        }
        out
    }

    /// Has the render thread been inside one call for [`STUCK_AFTER`]? Looked at when something arrives for it
    /// (output, a key), never on a timer: an idle or hidden terminal wakes nothing.
    fn check_stuck(&self) {
        let mut busy = self.busy.lock();
        let Some((since, told)) = busy.as_mut() else {
            return;
        };
        if *told || since.elapsed() < STUCK_AFTER {
            return;
        }
        *told = true;
        drop(busy);
        self.tell("renderer");
    }

    pub(super) fn stuck(&self) -> bool {
        self.busy
            .lock()
            .is_some_and(|(since, _)| since.elapsed() >= STUCK_AFTER)
    }

    /// Tell the page why nothing shows; `""`: it shows again.
    pub(super) fn tell(&self, reason: &str) {
        if let Some(hook) = self.on_stuck.get() {
            hook(reason);
        }
    }

    /// The input method's preedit. Composing is typing: the view goes to the cursor it is drawn at.
    pub(super) fn set_preedit(&self, text: String) {
        if !text.is_empty() {
            self.wheel_reset();
            self.vt.scroll_to_bottom();
        }
        self.update(|s| {
            s.preedit = text;
            s.dirty = true;
        });
    }

    /// Queue bytes for the pty.
    pub(super) fn write(&self, bytes: &[u8]) {
        for c in bytes.chunks(WRITE_CHUNK) {
            let _ = self.writer.send(c.to_vec());
        }
    }

    /// User input (keys, paste): back to the live screen first (Ghostty
    /// `scroll-to-bottom = keystroke`); output alone never moves the viewport (#97).
    pub(super) fn input(&self, bytes: &[u8]) {
        // Keys come from a pane the page shows: a view parked here is one it lost track of.
        if !self.placement.lock().is_shown()
            && !self.ended.load(std::sync::atomic::Ordering::Relaxed)
        {
            self.tell("parked");
        }
        self.check_stuck();
        self.wheel_reset();
        if self.vt.scrollbar().0 != 0 {
            self.vt.scroll_to_bottom();
            self.redraw();
        }
        self.write(bytes);
    }
}

/// Where the native view belongs and whether it may be shown yet.
///
/// A new `CAMetalLayer` is empty until the render thread presents its first frame, so a view placed over the
/// pane at once shows the webview through it for a frame (a flash). The view therefore stays parked off screen
/// until `drawn()`; `term_bounds` calls in between only record where it belongs.
#[derive(Default)]
pub(super) struct Placement {
    rect: Option<(f64, f64, f64, f64)>,
    shown: bool,
    drawn: bool,
    /// The drawn view has been moved over the pane.
    landed: bool,
    /// Dropped (which resolves their receivers) once it has, or once the view is not wanted any more.
    waiters: Vec<tokio::sync::oneshot::Sender<()>>,
}

impl Placement {
    /// JS asked for this rect; `show: false` parks it (dialog open, space moving). Returns the frame to apply
    /// to the view: the rect, or `None` to park it off screen.
    pub(super) fn request(
        &mut self,
        rect: (f64, f64, f64, f64),
        show: bool,
    ) -> Option<(f64, f64, f64, f64)> {
        // Back from parked: the layer holds the picture from before (a parked view does not draw), so it stays off
        // screen until a fresh frame is on it (`drawn`). Showing it at once flashed the stale picture.
        if show && !self.shown {
            self.drawn = false;
            self.landed = false;
        }
        if !show {
            self.waiters.clear();
        }
        self.rect = Some(rect);
        self.shown = show;
        self.frame()
    }

    /// Shown but waiting for a fresh frame: the render loop must draw one now and then call `drawn`.
    pub(super) fn awaiting(&self) -> bool {
        self.shown && !self.drawn
    }

    /// The page wants the view on screen (as opposed to parked under a dialog or in a hidden tab),
    /// whether or not its first frame is drawn yet.
    pub(super) fn is_shown(&self) -> bool {
        self.shown
    }

    /// A new view replaced the old one: it is empty until its first frame, so it is parked again.
    pub(super) fn parked(&mut self) {
        self.drawn = false;
        self.landed = false;
    }

    /// Resolves when the view is over the pane; `None` when it already is, or is not wanted there. The page opens its
    /// hole on the answer: opened before, it showed nothing where the terminal goes.
    pub(super) fn landing(&mut self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        (self.shown && !self.landed).then(|| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.waiters.push(tx);
            rx
        })
    }

    /// The frame `drawn` returned has been applied to the view.
    pub(super) fn landed(&mut self) {
        // Not when it was parked and shown again meanwhile: that show waits for its own frame.
        if self.drawn {
            self.landed = true;
            self.waiters.clear();
        }
    }

    /// The first frame is on the layer. Returns the frame to apply now (`None`: still parked).
    pub(super) fn drawn(&mut self) -> Option<(f64, f64, f64, f64)> {
        self.drawn = true;
        self.frame()
    }

    fn frame(&self) -> Option<(f64, f64, f64, f64)> {
        self.rect.filter(|_| self.shown && self.drawn)
    }

    /// The rect the page last asked for, shown or not (a scale change re-fits the swapchain to it).
    pub(super) fn rect(&self) -> Option<(f64, f64, f64, f64)> {
        self.rect
    }
}

#[cfg(test)]
impl Shared {
    /// A terminal with no pty, GPU or app: what the render-loop tests drive.
    pub(super) fn for_test(cols: u16, rows: u16) -> Arc<Shared> {
        let (writer, _rx) = tokio::sync::mpsc::unbounded_channel();
        Arc::new(Self::with_writer(cols, rows, writer))
    }

    /// Like `for_test`, with the channel the pty writes go to, so a test can read what the program was sent.
    pub(super) fn with_writer(
        cols: u16,
        rows: u16,
        writer: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    ) -> Shared {
        let reply = writer.clone();
        Shared {
            busy: Default::default(),
            on_stuck: Default::default(),
            pumped: Default::default(),
            vt: Vt::new(cols, rows, move |e| {
                if let atlas_term::VtEvent::Write(s) = e {
                    let _ = reply.send(s.into_bytes());
                }
            }),
            state: Mutex::new(State {
                size: None,
                dirty: false,
                rebuild: None,
                reset: false,
                closed: false,
                stats: Stats::default(),
                cell: [0.0; 2],
                focused: false,
                bell_until: None,
                thumb_until: None,
                thumb_held: false,
                pal: Palette::new(
                    atlas_term::colors::parse_hex("#c8c8c8").unwrap(),
                    atlas_term::colors::parse_hex("#0a0a0a").unwrap(),
                    None,
                ),
                pal_new: false,
                font_pt: None,
                ligatures: None,
                font_cur: 12.5,
                font_new: None,
                font_spec: Default::default(),
                scroll_frac: 0.0,
                fast_until: None,
                refresh: super::render_loop::FRAME_INTERVAL,
                scale: 2.0,
                rebuild_failures: 0,
                preedit: String::new(),
            }),
            osc52: Mutex::new("ask".into()),
            wake: Condvar::new(),
            placement: Mutex::new(Placement::default()),
            view: AtomicUsize::new(0),
            retired: AtomicUsize::new(0),
            writer,
            wheel: Mutex::default(),
            last_wheel: Mutex::new(None),
            ended: Default::default(),
            selecting: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: (f64, f64, f64, f64) = (10.0, 20.0, 300.0, 200.0);

    // A wake and a display change arriving together are one rebuild, attributed to the first.
    #[test]
    fn rebuild_requests_coalesce_and_keep_the_first_reason() {
        let sh = Shared::for_test(10, 2);
        sh.rebuild(Why::Wake);
        sh.rebuild(Why::Screens);
        assert_eq!(sh.state.lock().rebuild, Some(Why::Wake));
        assert_eq!(sh.state.lock().rebuild.take(), Some(Why::Wake));
        sh.rebuild(Why::Manual);
        assert_eq!(sh.state.lock().rebuild, Some(Why::Manual));
    }

    // Incident (the terminal blinking empty on a tab switch): the command answered before the view had a frame, so the
    // page opened its hole over nothing.
    #[test]
    fn the_answer_waits_until_the_drawn_view_is_over_the_pane() {
        use tokio::sync::oneshot::error::TryRecvError;
        let mut p = Placement::default();
        p.request(R, true);
        let mut rx = p.landing().expect("not there yet");
        p.drawn();
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty), "drawn, not moved");
        p.landed();
        assert_eq!(rx.try_recv(), Err(TryRecvError::Closed));
        assert!(
            p.landing().is_none(),
            "already there: a move answers at once"
        );
        // Parked and shown again it waits for the fresh frame; parked while waiting, it is let go.
        p.request(R, false);
        assert!(p.landing().is_none());
        p.request(R, true);
        let mut rx = p.landing().expect("waiting for a fresh frame");
        p.request(R, false);
        assert_eq!(rx.try_recv(), Err(TryRecvError::Closed));
    }

    #[test]
    fn a_rebuilt_view_is_parked_again_until_its_first_frame_but_stays_wanted() {
        let mut p = Placement::default();
        p.request(R, true);
        assert_eq!(p.drawn(), Some(R));
        p.parked();
        assert!(p.is_shown(), "the page still wants it on screen");
        assert_eq!(p.request(R, true), None, "blank layer stays off screen");
        assert_eq!(p.drawn(), Some(R));
    }

    /// Incident (desktop flicker): the native view was placed over the pane the moment it was created, before its
    /// first frame, so the empty layer flashed over the terminal.
    #[test]
    fn a_new_view_stays_parked_until_its_first_frame_is_drawn() {
        let mut p = Placement::default();
        assert_eq!(p.request(R, true), None);
        assert_eq!(p.drawn(), Some(R));
    }

    #[test]
    fn rect_changes_before_the_first_frame_are_remembered_and_the_last_one_wins() {
        let mut p = Placement::default();
        let moved = (10.0, 20.0, 400.0, 220.0);
        assert_eq!(p.request(R, true), None);
        assert_eq!(p.request(moved, true), None);
        assert_eq!(p.drawn(), Some(moved));
    }

    #[test]
    fn parked_by_js_stays_parked_even_after_the_first_frame() {
        let mut p = Placement::default();
        assert_eq!(p.request(R, false), None);
        assert_eq!(p.drawn(), None);
        assert_eq!(
            p.request(R, true),
            None,
            "shown again: waits for a fresh frame"
        );
        assert_eq!(p.drawn(), Some(R));
    }

    #[test]
    fn while_shown_requests_apply_at_once_and_parking_still_works() {
        let mut p = Placement::default();
        p.request(R, true);
        p.drawn();
        let moved = (10.0, 20.0, 400.0, 220.0);
        assert_eq!(
            p.request(moved, true),
            Some(moved),
            "a move while shown is immediate"
        );
        assert_eq!(p.request(R, false), None);
    }

    // Incident (2026-10-26, ghost frames switching tabs): a parked terminal does not draw, so its layer still holds
    // the picture from before it was parked. Shown again at once, it flashed that stale picture until the next
    // frame. Back from parked, a view waits (off screen, the slot's own colour shows) until a fresh frame is drawn.
    #[test]
    fn a_view_shown_again_waits_for_a_fresh_frame() {
        let mut p = Placement::default();
        p.request(R, true);
        p.drawn();
        p.request(R, false);
        assert_eq!(p.request(R, true), None);
        assert!(p.awaiting(), "the render loop must draw one frame now");
        assert_eq!(p.drawn(), Some(R));
        assert!(!p.awaiting());
    }
}
