//! The render loop over a fake renderer.

use super::*;

// #1439: coming back to a project flashed the agent's terminal grey with a bell rung while it was away.
#[test]
fn a_bell_that_is_over_does_not_tint_the_frame_drawn_later() {
    let rang = Instant::now();
    let until = Some(rang + std::time::Duration::from_millis(120));
    assert!(ringing(until, rang));
    assert!(!ringing(until, rang + std::time::Duration::from_secs(30)));
    assert!(!ringing(None, rang));
}
use atlas_core::scaling::HANG;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// What the fake renderer does on each `render`.
#[derive(Clone, Copy)]
enum Mode {
    Draw,
    /// The swapchain had no texture (lost/outdated after sleep).
    NoTexture,
    /// The swapchain says the window is occluded.
    Occluded,
    /// `get_current_texture` never returns: the layer is wedged.
    Hang,
}

#[derive(Default)]
struct Log {
    renders: AtomicUsize,
    presented: AtomicUsize,
    rebuilds: Mutex<Vec<Why>>,
    incidents: Mutex<Vec<String>>,
    first_frames: AtomicUsize,
    /// Text of the VT at each render, for "draws the latest content".
    seen: Mutex<Vec<String>>,
    /// `(over, scroll_frac)` of each frame handed to the renderer.
    smooth: Mutex<Vec<(u32, f32)>>,
    /// The characters of the glyphs of each frame handed to the renderer (preedit included).
    drawn: Mutex<Vec<String>>,
    release: AtomicBool,
    /// What the window itself answers.
    visible: AtomicBool,
    /// What `on_scrolled` was told.
    scrolled: Mutex<Vec<u32>>,
    /// While set, `rebuild` cannot make a new surface and gives the old renderer back.
    rebuild_fails: AtomicBool,
    /// Renderers alive now (a `Fake` counts itself in `new` and out in `drop`): what a release gives back.
    alive: AtomicUsize,
    /// The size each renderer built after a release was asked for.
    acquires: Mutex<Vec<(u32, u32)>>,
    /// Every `acquire` attempt, failed or not.
    acquire_tries: AtomicUsize,
    /// While set, `acquire` fails.
    acquire_fails: AtomicBool,
    /// The renderers' sizes as `resize` set them, in order.
    resizes: Mutex<Vec<(u32, u32)>>,
}

struct Fake {
    mode: std::sync::Arc<Mutex<Mode>>,
    log: std::sync::Arc<Log>,
    sh: Arc<Shared>,
    size: (u32, u32),
    spec: FontSpec,
    /// Which generation of surface this is: a rebuild produces the next.
    generation: usize,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.log.alive.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Present for Fake {
    fn set_ligatures(&mut self, _: bool) {}
    fn font_spec(&self) -> &FontSpec {
        &self.spec
    }
    fn set_font(&mut self, _: f32, _: &FontSpec) -> ((u16, u16), FontResolution) {
        unreachable!("no font change in these tests")
    }
    fn resize(&mut self, w: u32, h: u32) -> (u16, u16) {
        self.size = (w, h);
        self.log.resizes.lock().push((w, h));
        ((w / 8) as u16, (h / 16) as u16)
    }
    fn pixel_size(&self) -> (u32, u32) {
        self.size
    }
    fn cell_px(&self) -> [f32; 2] {
        [8.0, 16.0]
    }
    fn stats(&self) -> atlas_term::Stats {
        Default::default()
    }
    fn reset_stats(&mut self) {}
    fn render(&mut self, f: &Frame) -> Result<Drawn, String> {
        self.log.renders.fetch_add(1, Ordering::SeqCst);
        self.log.smooth.lock().push((f.over, f.scroll_frac));
        self.log
            .drawn
            .lock()
            .push(f.glyphs.iter().map(|g| g.ch).collect());
        self.log.seen.lock().push(self.sh.vt.text());
        match *self.mode.lock() {
            Mode::Draw => {
                self.log.presented.fetch_add(1, Ordering::SeqCst);
                Ok(Drawn::Presented)
            }
            Mode::NoTexture => Ok(Drawn::NoTexture),
            Mode::Occluded => Ok(Drawn::Occluded),
            Mode::Hang => {
                while !self.log.release.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(Drawn::NoTexture)
            }
        }
    }
}

struct Rig {
    sh: Arc<Shared>,
    log: std::sync::Arc<Log>,
    mode: std::sync::Arc<Mutex<Mode>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Rig {
    fn start(mode: Mode) -> Rig {
        Self::start_releasing(mode, None)
    }

    /// A terminal whose hidden view gives its renderer back after `release_after`.
    fn start_releasing(mode: Mode, release_after: Option<Duration>) -> Rig {
        let sh = Shared::for_test(20, 4);
        let log = std::sync::Arc::new(Log::default());
        let mode = std::sync::Arc::new(Mutex::new(mode));
        log.alive.fetch_add(1, Ordering::SeqCst);
        let fake = Fake {
            mode: mode.clone(),
            log: log.clone(),
            sh: sh.clone(),
            size: (160, 64),
            spec: FontSpec::default(),
            generation: 0,
        };
        let (l1, l2, l3, l4, l6, m2, s2) = (
            log.clone(),
            log.clone(),
            log.clone(),
            log.clone(),
            log.clone(),
            mode.clone(),
            sh.clone(),
        );
        let (l5, m3, s3) = (log.clone(), mode.clone(), sh.clone());
        let l7 = log.clone();
        let hooks = Hooks {
            on_resize: Box::new(|_, _| {}),
            on_font: Box::new(|_, _| {}),
            window_visible: Box::new(move || l7.visible.load(Ordering::SeqCst)),
            on_scrolled: Box::new(move |offset, _| l6.scrolled.lock().push(offset)),
            on_first_frame: Box::new(move || {
                l1.first_frames.fetch_add(1, Ordering::SeqCst);
            }),
            rebuild: Box::new(move |old: Fake, size, why| {
                l2.rebuilds.lock().push(why);
                if l2.rebuild_fails.load(Ordering::SeqCst) {
                    return Err(Box::new(old));
                }
                l3.alive.fetch_add(1, Ordering::SeqCst);
                Ok(Fake {
                    mode: m2.clone(),
                    log: l3.clone(),
                    sh: s2.clone(),
                    size,
                    spec: old.spec.clone(),
                    generation: old.generation + 1,
                })
            }),
            acquire: Box::new(move |size| {
                l5.acquire_tries.fetch_add(1, Ordering::SeqCst);
                if l5.acquire_fails.load(Ordering::SeqCst) {
                    return Err("no GPU".into());
                }
                l5.acquires.lock().push(size);
                l5.alive.fetch_add(1, Ordering::SeqCst);
                Ok(Fake {
                    mode: m3.clone(),
                    log: l5.clone(),
                    sh: s3.clone(),
                    size,
                    spec: FontSpec::default(),
                    generation: 0,
                })
            }),
            release_after,
            incident: Box::new(move |k, d| l4.incidents.lock().push(format!("{k}: {d}"))),
        };
        let s = sh.clone();
        let thread = std::thread::spawn(move || render_loop(fake, s, hooks));
        Rig {
            sh,
            log,
            mode,
            thread: Some(thread),
        }
    }

    fn put_on_screen(&self) {
        self.sh
            .placement
            .lock()
            .request((0.0, 0.0, 160.0, 64.0), true);
    }

    /// The page parks the view (`term_bounds` with `visible: false`), which also wakes the thread.
    fn hide(&self) {
        self.sh
            .placement
            .lock()
            .request((0.0, 0.0, 160.0, 64.0), false);
        self.sh.wake_for_placement();
    }

    /// The page shows it again at `size` physical pixels (`term_bounds` with `visible: true`).
    fn show_at(&self, size: (u32, u32)) {
        self.sh
            .placement
            .lock()
            .request((0.0, 0.0, size.0 as f64, size.1 as f64), true);
        self.sh.update(|s| s.size = Some(size));
    }

    /// Poll until `cond` or fail after a generous (never-sleeping-to-pass) deadline.
    fn until(&self, what: &str, cond: impl Fn(&Log) -> bool) {
        let end = Instant::now() + HANG;
        while !cond(&self.log) {
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn stop(mut self) {
        self.log.release.store(true, Ordering::SeqCst);
        self.sh.update(|s| s.closed = true);
        self.thread.take().unwrap().join().unwrap();
    }
}

// #1573, fault injection: the surface answers "occluded" for a window that is on screen. The frame was held for
// ever and nothing was recorded.
#[test]
fn a_wrong_occluded_answer_is_doubted_and_the_surface_rebuilt() {
    let rig = Rig::start(Mode::Occluded);
    rig.log.visible.store(true, Ordering::SeqCst);
    rig.put_on_screen();
    rig.sh.vt.feed(b"hello");
    rig.sh.redraw();
    rig.until("the hold is doubted", |l| !l.rebuilds.lock().is_empty());
    assert_eq!(rig.log.rebuilds.lock()[0], Why::Occluded);
    assert!(rig.log.incidents.lock()[0].contains("occluded"));
    rig.stop();
}

// #1573, fault injection: the page shows the pane and takes keys, and the native side has its view parked.
#[test]
fn a_key_for_a_parked_view_asks_the_page_to_place_it_again() {
    let sh = Shared::for_test(20, 4);
    let told = std::sync::Arc::new(Mutex::new(Vec::new()));
    let t = told.clone();
    let _ = sh
        .on_stuck
        .set(Box::new(move |why| t.lock().push(why.to_string())));
    sh.placement.lock().request((0.0, 0.0, 160.0, 64.0), false);
    sh.input(b"a");
    assert_eq!(*told.lock(), ["parked"]);
    sh.placement.lock().request((0.0, 0.0, 160.0, 64.0), true);
    sh.input(b"a");
    assert_eq!(told.lock().len(), 1);
}

// #1573, fault injection: the renderer never returns. Output and keys kept arriving and nothing said so.
#[test]
fn a_renderer_that_does_not_come_back_is_reported_on_the_next_key() {
    let rig = Rig::start(Mode::Hang);
    let told = std::sync::Arc::new(Mutex::new(Vec::new()));
    let t = told.clone();
    let _ = rig
        .sh
        .on_stuck
        .set(Box::new(move |why| t.lock().push(why.to_string())));
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("inside render", |l| l.renders.load(Ordering::SeqCst) == 1);
    rig.sh.input(b"a");
    assert!(told.lock().is_empty(), "a frame may take a moment");
    rig.until("stuck", |_| {
        rig.sh.input(b"a");
        !told.lock().is_empty()
    });
    assert!(rig.sh.stuck());
    assert_eq!(*told.lock(), ["renderer"], "said once");
    rig.log.release.store(true, Ordering::SeqCst);
    rig.until("shown again is said too", |_| {
        told.lock().last() == Some(&String::new())
    });
    rig.stop();
}

// #1573: a view that froze left nothing to read afterwards, so nobody could tell what had happened.
#[test]
fn a_stuck_or_cut_view_leaves_its_line_in_the_app_log() {
    let base = tempfile::tempdir().unwrap();
    let log =
        || std::fs::read_to_string(atlas_host::paths::app_log(base.path())).unwrap_or_default();
    let told = std::sync::Arc::new(Mutex::new(Vec::new()));
    let t = told.clone();
    let rig = Rig::start(Mode::Hang);
    let _ = rig.sh.on_stuck.set(crate::term::shared::stuck_hook(
        base.path().to_path_buf(),
        "t7",
        move |why| t.lock().push(why.to_string()),
    ));
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("inside render", |l| l.renders.load(Ordering::SeqCst) == 1);
    rig.until("stuck", |_| {
        rig.sh.input(b"a");
        !told.lock().is_empty()
    });
    assert_eq!(log().lines().count(), 1, "{}", log());
    assert!(
        log().contains("terminal-stuck: tab t7: renderer"),
        "{}",
        log()
    );

    rig.log.release.store(true, Ordering::SeqCst);
    rig.until("shown again", |_| {
        told.lock().last() == Some(&String::new())
    });
    assert_eq!(log().lines().count(), 1, "shown again is not a fault");

    rig.sh.tell("cut");
    assert!(
        log().contains("terminal-stream: tab t7: cut while the program ran, attached again"),
        "{}",
        log()
    );
    assert_eq!(
        *told.lock(),
        ["renderer", ""],
        "a cut is not said on the page"
    );
    rig.stop();
}

// Regression #104/#108: `render` said Ok(false) after wake, nothing asked again, and the tab
// stayed blank until the next byte. It must come back with no new output.
#[test]
fn a_surface_that_had_no_texture_is_drawn_again_without_new_bytes() {
    let rig = Rig::start(Mode::NoTexture);
    rig.put_on_screen();
    rig.sh.vt.feed(b"hello");
    rig.sh.redraw();
    rig.until("first failed attempt", |l| {
        l.renders.load(Ordering::SeqCst) >= 1
    });
    assert_eq!(rig.log.presented.load(Ordering::SeqCst), 0);
    // The layer recovers; no byte arrives, no resize, nothing asks for a frame.
    *rig.mode.lock() = Mode::Draw;
    rig.until("a frame is presented on its own", |l| {
        l.presented.load(Ordering::SeqCst) >= 1
    });
    assert!(rig.log.seen.lock().last().unwrap().contains("hello"));
    assert_eq!(rig.log.first_frames.load(Ordering::SeqCst), 1);
    rig.stop();
}

#[test]
fn a_surface_that_never_recovers_is_rebuilt_and_the_new_one_draws() {
    let rig = Rig::start(Mode::NoTexture);
    rig.put_on_screen();
    rig.sh.vt.feed(b"scrollback line");
    rig.sh.redraw();
    rig.until("watchdog rebuilds", |l| !l.rebuilds.lock().is_empty());
    assert_eq!(rig.log.rebuilds.lock()[0], Why::Stalled);
    *rig.mode.lock() = Mode::Draw;
    rig.until("new surface presents", |l| {
        l.presented.load(Ordering::SeqCst) >= 1
    });
    assert!(
        rig.log
            .seen
            .lock()
            .last()
            .unwrap()
            .contains("scrollback line")
    );
    assert!(
        rig.log
            .incidents
            .lock()
            .iter()
            .any(|i| i.starts_with("terminal-rebuild: stalled")),
        "{:?}",
        rig.log.incidents.lock()
    );
    rig.until("recovery is recorded", |l| {
        l.incidents
            .lock()
            .iter()
            .any(|i| i.starts_with("terminal-recovered"))
    });
    rig.stop();
}

// #166: a rebuild that cannot make a surface ("receiving on a closed channel", a configure
// error) gives the old renderer back. The terminal must stay alive, keep its screen, and be
// rebuilt again once the GPU cooperates, not stay dead.
#[test]
fn a_failed_rebuild_leaves_the_terminal_alive_and_a_later_one_recovers() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    rig.sh.vt.feed(b"survives");
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);

    rig.log.rebuild_fails.store(true, Ordering::SeqCst);
    rig.sh.rebuild(Why::Screens);
    rig.until("the failing rebuild ran", |l| !l.rebuilds.lock().is_empty());
    // Still alive: new output is drawn by the old renderer (a frame queued by the rebuild
    // itself may present first, so wait for the content, not a frame count).
    rig.sh.vt.feed(b"\r\nstill draws");
    rig.sh.redraw();
    rig.until("the old renderer draws new output", |l| {
        l.seen
            .lock()
            .last()
            .is_some_and(|s| s.contains("still draws"))
    });

    // The GPU cooperates again: the next rebuild takes effect.
    rig.log.rebuild_fails.store(false, Ordering::SeqCst);
    let n = rig.log.rebuilds.lock().len();
    rig.sh.rebuild(Why::Wake);
    rig.until("a rebuild after the failure", |l| {
        l.rebuilds.lock().len() > n
    });
    let before = rig.log.presented.load(Ordering::SeqCst);
    rig.sh.redraw();
    rig.until("the new surface draws", |l| {
        l.presented.load(Ordering::SeqCst) > before
    });
    assert!(rig.log.seen.lock().last().unwrap().contains("survives"));
    rig.stop();
}

// "Reload terminal" and a wake event both ask for a rebuild by flag: the screen and scrollback
// live in the `Vt`, which the rebuild never touches.
#[test]
fn a_requested_rebuild_keeps_the_screen_and_scrollback() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    for i in 0..50 {
        rig.sh.vt.feed(format!("line {i}\r\n").as_bytes());
    }
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    let (before_scroll, before_text) = (rig.sh.vt.scrollbar(), rig.sh.vt.text());
    assert!(
        before_scroll.1 > 4,
        "the test needs scrollback: {before_scroll:?}"
    );
    let n = rig.log.presented.load(Ordering::SeqCst);
    rig.sh.rebuild(Why::Manual);
    rig.until("rebuilt and redrawn", |l| {
        l.presented.load(Ordering::SeqCst) > n && !l.rebuilds.lock().is_empty()
    });
    assert_eq!(rig.log.rebuilds.lock()[0], Why::Manual);
    assert_eq!(rig.sh.vt.scrollbar(), before_scroll);
    assert_eq!(rig.sh.vt.text(), before_text);
    // The new surface is blank until it presents: the view is shown by its first frame again.
    assert_eq!(rig.log.first_frames.load(Ordering::SeqCst), 2);
    rig.stop();
}

// Acceptance #108: a stuck renderer blocks neither the registry nor the other tabs.
#[test]
fn a_stuck_renderer_does_not_block_other_terminals_or_commands() {
    let stuck = Rig::start(Mode::Hang);
    stuck.put_on_screen();
    stuck.sh.redraw();
    stuck.until("it is inside the hung render", |l| {
        l.renders.load(Ordering::SeqCst) >= 1
    });
    let healthy = Rig::start(Mode::Draw);
    healthy.put_on_screen();
    healthy.sh.vt.feed(b"still alive");
    healthy.sh.redraw();
    healthy.until("the healthy tab presents while the other hangs", |l| {
        l.presented.load(Ordering::SeqCst) >= 1
    });
    // Commands on the stuck terminal return: they only take its small state lock. The renderer stays hung until
    // `stop`, so a command that waited for it would never return: the wait on the real event (the commands
    // finished) is bounded by the hang ceiling, not by a stopwatch.
    let sh = stuck.sh.clone();
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        sh.rebuild(Why::Manual);
        sh.redraw();
        sh.update(|s| s.focused = true);
        let _ = sh.vt.text();
        let _ = done.send(());
    });
    assert!(
        finished.recv_timeout(HANG).is_ok(),
        "a command on the stuck terminal blocked behind the hung renderer"
    );
    healthy.stop();
    stuck.stop();
}

// FreezeHunt: a parked (invisible) terminal must not draw on every byte burst, and the
// watchdog must not call that a stall.
#[test]
fn a_parked_terminal_skips_frames_and_is_never_rebuilt_then_draws_once_when_shown() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    rig.sh
        .placement
        .lock()
        .request((0.0, 0.0, 160.0, 64.0), false);
    let drawn = rig.log.renders.load(Ordering::SeqCst);
    for i in 0..40 {
        rig.sh.vt.feed(format!("burst {i}\r\n").as_bytes());
        rig.sh.redraw();
        std::thread::sleep(Duration::from_millis(2));
    }
    // A failing renderer would be rebuilt if parked frames counted as owed.
    *rig.mode.lock() = Mode::NoTexture;
    std::thread::sleep(crate::term::watchdog::REBUILD_AFTER + Duration::from_millis(600));
    assert_eq!(
        rig.log.renders.load(Ordering::SeqCst),
        drawn,
        "parked: nothing drawn"
    );
    assert!(
        rig.log.rebuilds.lock().is_empty(),
        "parked: nothing to rebuild"
    );
    *rig.mode.lock() = Mode::Draw;
    rig.put_on_screen();
    rig.sh.update(|s| s.size = Some((160, 64)));
    rig.until("one draw on show", |l| {
        l.renders.load(Ordering::SeqCst) == drawn + 1
    });
    assert!(rig.log.seen.lock().last().unwrap().contains("burst 39"));
    rig.stop();
}

#[test]
fn a_terminal_parked_before_its_first_frame_still_draws_that_frame() {
    let rig = Rig::start(Mode::Draw);
    rig.sh
        .placement
        .lock()
        .request((0.0, 0.0, 160.0, 64.0), false);
    rig.sh.redraw();
    rig.until("first frame despite being parked", |l| {
        l.first_frames.load(Ordering::SeqCst) == 1
    });
    rig.stop();
}

// #104 at the logic level: the wake notification flags every terminal, and each rebuilds on
// its own thread with the reason recorded.
#[test]
fn a_wake_event_rebuilds_every_terminal() {
    use crate::term::system::{SystemEvent, on_system_event};
    let (a, b) = (Rig::start(Mode::Draw), Rig::start(Mode::Draw));
    for r in [&a, &b] {
        r.put_on_screen();
        r.sh.redraw();
        r.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    }
    let n = on_system_event(SystemEvent::Wake, &[a.sh.clone(), b.sh.clone()], None);
    assert_eq!(n, 2);
    for r in [&a, &b] {
        r.until("rebuilt", |l| !l.rebuilds.lock().is_empty());
        assert_eq!(r.log.rebuilds.lock()[0], Why::Wake);
    }
    // A new scale (the rig's terminals are at 2x) needs a new surface.
    on_system_event(
        SystemEvent::ScreensChanged,
        std::slice::from_ref(&a.sh),
        Some(1.0),
    );
    a.until("rebuilt for the screen change", |l| {
        l.rebuilds.lock().len() == 2
    });
    assert_eq!(a.log.rebuilds.lock()[1], Why::Screens);
    a.stop();
    b.stop();
}

// The page sends the size with every placement. A repeated one must not draw the half of a synchronized update
// that a prompt mark put on the grid.
#[test]
fn half_a_synchronized_update_is_not_drawn_when_the_page_repeats_the_size() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    rig.sh.vt.feed(b"old");
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    rig.sh
        .vt
        .feed(b"\x1b[?2026h\x1b[2J\x1b[H\x1b]133;A\x07half");
    // Twice: once the second is taken, whatever the first one drew has been drawn.
    for n in 1..=2 {
        rig.sh.update(|s| s.size = Some((160, 64)));
        rig.until("size taken", |l| l.resizes.lock().len() >= n);
    }
    assert!(!rig.log.seen.lock().iter().any(|s| s.contains("half")));
    rig.sh.vt.feed(b" and whole\x1b[?2026l");
    rig.sh.redraw();
    rig.until("the whole update", |l| {
        l.seen.lock().iter().any(|s| s.contains("half and whole"))
    });
    rig.stop();
}

// Smooth scrolling: while a sub-row offset is on screen the frame carries the overscan rows and the offset;
// at rest it is the plain snapshot (no extra rows to build or draw).
#[test]
fn a_sub_row_offset_is_drawn_with_overscan_and_a_rest_frame_is_plain() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    rig.sh.vt.feed(
        &(0..40)
            .flat_map(|i| format!("l{i}\r\n").into_bytes())
            .collect::<Vec<_>>(),
    );
    rig.sh.vt.scroll(10);
    rig.sh.update(|s| {
        s.scroll_frac = 0.4;
        s.dirty = true;
    });
    rig.until("an offset frame", |l| {
        l.smooth.lock().iter().any(|&(o, f)| o == 1 && f == 0.4)
    });
    rig.sh.update(|s| {
        s.scroll_frac = 0.0;
        s.dirty = true;
    });
    let n = rig.log.renders.load(Ordering::SeqCst);
    rig.until("a plain frame after", |l| {
        l.renders.load(Ordering::SeqCst) > n && l.smooth.lock().last() == Some(&(0, 0.0))
    });
    rig.stop();
}

// Incident (agent TUI flicker): every pty read woke the render thread and drew, so a redraw an agent wrote in
// many small chunks showed each intermediate state. Ghostty draws at most once per display refresh and always
// the latest state (`renderer/Thread.zig`: output only marks the screen dirty).
// The jump-to-bottom button: the page is told once when a presented frame leaves the live bottom, once when it
// is back, and nothing for the frames in between.
#[test]
fn the_page_is_told_when_the_view_leaves_the_bottom_and_when_it_returns() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    for i in 0..30 {
        rig.sh.vt.feed(format!("line {i}\r\n").as_bytes());
    }
    for delta in [0, 3, 2, -5] {
        let n = rig.log.presented.load(Ordering::SeqCst);
        rig.sh.vt.scroll(delta);
        rig.sh.redraw();
        rig.until("the frame of this scroll", |l| {
            l.presented.load(Ordering::SeqCst) > n
        });
    }
    assert_eq!(*rig.log.scrolled.lock(), [0, 3, 5, 0]);
    rig.stop();
}

#[test]
fn a_burst_of_output_is_one_frame_per_refresh_not_one_per_read() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    let before = rig.log.renders.load(Ordering::SeqCst);
    let t0 = Instant::now();
    for i in 0..40 {
        rig.sh.vt.feed(format!("chunk {i}\r\n").as_bytes());
        rig.sh.redraw();
        std::thread::sleep(Duration::from_millis(2));
    }
    rig.until("the last state is drawn", |l| {
        l.seen.lock().last().is_some_and(|t| t.contains("chunk 39"))
    });
    // From the first byte to the last frame: frames are at least one refresh interval apart, so no more than
    // one per interval of that span fit, plus the first (an idle terminal draws at once). The span is
    // measured, so a loaded runner that stretches it gets a larger allowance and a per-read loop (40 frames
    // however long it takes) is still over.
    let span = t0.elapsed();
    let drawn = rig.log.renders.load(Ordering::SeqCst) - before;
    let allowed = (span.as_micros() / FRAME_INTERVAL.as_micros()) as usize + 1;
    assert!(
        drawn <= allowed,
        "{drawn} frames in a {span:?} burst (at most {allowed} at one per refresh)"
    );
    rig.stop();
}

// The cost side of pacing: output after an idle period is drawn at once (no refresh to wait for), so typing
// latency does not gain a frame. A decision, not a wall-clock race: the threaded version of this test measured
// the runner's scheduler (39 ms on a loaded macOS CI runner, 19551a16).
#[test]
fn output_after_idle_is_drawn_without_waiting_for_a_refresh() {
    let last = Instant::now();
    assert_eq!(
        pace_until(last, last + FRAME_INTERVAL * 3, FRAME_INTERVAL),
        None
    );
    assert_eq!(
        pace_until(last, last + FRAME_INTERVAL, FRAME_INTERVAL),
        None
    );
    let soon = last + FRAME_INTERVAL / 4;
    assert_eq!(
        pace_until(last, soon, FRAME_INTERVAL),
        Some(last + FRAME_INTERVAL)
    );
}

// IME on Linux: the page forwards the input method's preedit (`term_preedit`); it is drawn at the cursor on the next
// frame, never written to the grid, and gone with the next empty preedit.
#[test]
fn a_preedit_is_drawn_until_it_is_cleared_and_never_reaches_the_screen() {
    let rig = Rig::start(Mode::Draw);
    rig.put_on_screen();
    rig.sh.vt.feed(b"$ ");
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    rig.sh.update(|s| {
        s.preedit = "ni".into();
        s.dirty = true;
    });
    rig.until("a frame with the preedit", |l| {
        l.drawn.lock().last().is_some_and(|d| d.ends_with("ni"))
    });
    assert_eq!(rig.sh.vt.text(), "$", "the preedit is not program output");
    rig.sh.update(|s| {
        s.preedit.clear();
        s.dirty = true;
    });
    rig.until("a frame without it", |l| {
        l.drawn.lock().last().is_some_and(|d| !d.contains('n'))
    });
    rig.stop();
}

// #254: a hidden view keeps its renderer for this long in these tests (the real delay is `RELEASE_AFTER`).
const SHORT: Duration = Duration::from_millis(60);

/// Show the terminal, let it draw once, hide it, and wait until its renderer is gone.
fn released_rig() -> Rig {
    let rig = Rig::start_releasing(Mode::Draw, Some(SHORT));
    rig.put_on_screen();
    rig.sh.vt.feed(b"before");
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 1);
    rig.hide();
    rig.until("the renderer is released", |l| {
        l.alive.load(Ordering::SeqCst) == 0
    });
    rig
}

// #254: 20 terminals of a crew kept 20 swapchains, atlases and buffers for views nobody sees.
#[test]
fn a_view_hidden_for_the_delay_gives_its_renderer_back_and_draws_nothing_more() {
    let rig = released_rig();
    let renders = rig.log.renders.load(Ordering::SeqCst);
    // Output and a resize while hidden and released: nothing to draw with, nothing built, nothing applied.
    rig.sh.vt.feed(b"\r\nwhile hidden");
    rig.sh.update(|s| {
        s.size = Some((320, 128));
        s.dirty = true;
    });
    std::thread::sleep(SHORT * 3);
    assert_eq!(rig.log.renders.load(Ordering::SeqCst), renders);
    assert_eq!(rig.log.acquire_tries.load(Ordering::SeqCst), 0);
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 0);
    rig.stop();
}

// The rebuild on show draws the CURRENT screen at the size the page asks for, and shows the view only with its
// first frame (no flash of an empty or stale surface).
#[test]
fn showing_a_released_view_builds_a_renderer_at_the_new_size_and_draws_the_latest_screen() {
    let rig = released_rig();
    rig.sh.vt.feed(b"\r\nwhile hidden");
    let (first_frames, presented) = (
        rig.log.first_frames.load(Ordering::SeqCst),
        rig.log.presented.load(Ordering::SeqCst),
    );
    rig.show_at((320, 128));
    rig.until("a frame from the new renderer", |l| {
        l.presented.load(Ordering::SeqCst) > presented
    });
    assert_eq!(*rig.log.acquires.lock(), vec![(320, 128)]);
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 1);
    assert!(rig.log.seen.lock().last().unwrap().contains("while hidden"));
    assert_eq!(
        rig.log.first_frames.load(Ordering::SeqCst),
        first_frames + 1,
        "the view is shown by the new renderer's first frame"
    );
    assert_eq!(rig.log.resizes.lock().last(), Some(&(320, 128)));
    rig.stop();
}

// A worktree switch A, B, A must not rebuild A: it was hidden for less than the delay.
#[test]
fn a_view_shown_again_before_the_delay_keeps_its_renderer() {
    let rig = Rig::start_releasing(Mode::Draw, Some(Duration::from_secs(3600)));
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    rig.hide();
    std::thread::sleep(Duration::from_millis(80));
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("drawn again", |l| l.presented.load(Ordering::SeqCst) >= 2);
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 1);
    assert_eq!(rig.log.acquire_tries.load(Ordering::SeqCst), 0);
    rig.stop();
}

// A platform that has not opted in never releases, however long the view is hidden.
#[test]
fn without_a_delay_a_hidden_view_keeps_its_renderer() {
    let rig = Rig::start_releasing(Mode::Draw, None);
    rig.put_on_screen();
    rig.sh.redraw();
    rig.until("first frame", |l| l.presented.load(Ordering::SeqCst) >= 1);
    rig.hide();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 1);
    rig.stop();
}

// "Reload terminal", a wake or a display change while released has no surface to rebuild: the renderer built on
// show is already fresh, so no rebuild runs (a rebuild of nothing would also mean a second surface).
#[test]
fn a_rebuild_request_while_released_builds_nothing_until_the_view_is_shown() {
    let rig = released_rig();
    rig.sh.rebuild(Why::Screens);
    std::thread::sleep(SHORT * 3);
    assert!(rig.log.rebuilds.lock().is_empty());
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 0);
    let presented = rig.log.presented.load(Ordering::SeqCst);
    rig.show_at((160, 64));
    rig.until("drawn after the show", |l| {
        l.presented.load(Ordering::SeqCst) > presented
    });
    assert!(
        rig.log.rebuilds.lock().is_empty(),
        "the new renderer is not rebuilt again"
    );
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 1);
    rig.stop();
}

// A GPU that refuses the new surface leaves the terminal released and retrying, never a blank view shown: the view
// stays off screen until a frame is on it. When the GPU is back the next try draws.
#[test]
fn a_failed_acquire_is_retried_until_it_draws_and_the_requests_survive() {
    let rig = released_rig();
    rig.log.acquire_fails.store(true, Ordering::SeqCst);
    let presented = rig.log.presented.load(Ordering::SeqCst);
    rig.show_at((320, 128));
    rig.until("two failed tries", |l| {
        l.acquire_tries.load(Ordering::SeqCst) >= 2
    });
    assert_eq!(rig.log.presented.load(Ordering::SeqCst), presented);
    assert_eq!(
        rig.log.first_frames.load(Ordering::SeqCst),
        1,
        "never shown without a frame"
    );
    rig.log.acquire_fails.store(false, Ordering::SeqCst);
    rig.until("the retry draws", |l| {
        l.presented.load(Ordering::SeqCst) > presented
    });
    assert_eq!(
        *rig.log.acquires.lock(),
        vec![(320, 128)],
        "the size asked for survived the failures"
    );
    rig.stop();
}

// Hidden again after a rebuild: the cycle repeats (the delay restarts from the new hide).
#[test]
fn a_view_can_be_released_shown_and_released_again() {
    let rig = released_rig();
    let presented = rig.log.presented.load(Ordering::SeqCst);
    rig.show_at((160, 64));
    rig.until("shown", |l| l.presented.load(Ordering::SeqCst) > presented);
    rig.hide();
    rig.until("released again", |l| l.alive.load(Ordering::SeqCst) == 0);
    assert_eq!(rig.log.acquires.lock().len(), 1);
    rig.stop();
}

// #247 with #254: an input method composing into a terminal whose renderer was given back. The preedit update has
// nothing to draw with (and must not touch the missing renderer); the renderer built on show draws it.
#[test]
fn a_preedit_set_while_the_renderer_is_released_is_drawn_by_the_one_built_on_show() {
    let rig = released_rig();
    let renders = rig.log.renders.load(Ordering::SeqCst);
    rig.sh.update(|s| {
        s.preedit = "ni".into();
        s.dirty = true;
    });
    std::thread::sleep(SHORT * 3);
    assert_eq!(rig.log.renders.load(Ordering::SeqCst), renders);
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 0);
    let presented = rig.log.presented.load(Ordering::SeqCst);
    rig.show_at((320, 128));
    rig.until("a frame of the new renderer with the preedit", |l| {
        l.presented.load(Ordering::SeqCst) > presented
            && l.drawn.lock().last().is_some_and(|d| d.ends_with("ni"))
    });
    assert_eq!(rig.log.alive.load(Ordering::SeqCst), 1);
    assert_eq!(
        rig.sh.vt.text(),
        "before",
        "the preedit is not program output"
    );
    rig.stop();
}

// A hide that lands while the render thread is between its "is the view shown?" check and its wait must still
// start the release delay: the page's `term_bounds` is not synchronised with that thread, and a hide it missed
// left the renderer alive for good (#1200). Many terminals, the hide at every offset after a redraw.
#[test]
fn a_hide_that_races_the_render_thread_is_never_missed() {
    let stuck = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for t in 0..8u64 {
            let stuck = &stuck;
            scope.spawn(move || {
                for i in 0..60u64 {
                    let rig = Rig::start_releasing(Mode::Draw, Some(SHORT));
                    rig.put_on_screen();
                    rig.sh.vt.feed(b"x");
                    rig.sh.redraw();
                    // 0..~400 us after the redraw, whichever step the render thread is on.
                    let spin = Instant::now() + Duration::from_micros((i * 7 + t * 13) % 400);
                    while Instant::now() < spin {
                        std::hint::spin_loop();
                    }
                    rig.hide();
                    let end = Instant::now() + Duration::from_secs(2);
                    while rig.log.alive.load(Ordering::SeqCst) != 0 && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if rig.log.alive.load(Ordering::SeqCst) != 0 {
                        stuck.fetch_add(1, Ordering::SeqCst);
                    }
                    rig.stop();
                }
            });
        }
    });
    assert_eq!(
        stuck.load(Ordering::SeqCst),
        0,
        "hides the render thread never saw"
    );
}
