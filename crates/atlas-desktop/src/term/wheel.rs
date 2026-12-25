//! The wheel of a GPU terminal: one command per page event (`term_wheel`), Ghostty's accumulator and routing in
//! `atlas_term::wheel`, applied here (one write to the program, or a scroll of the scrollback plus the sub-row
//! offset the renderer draws). A short silence after the last event snaps the offset to the nearest row.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use atlas_term::Side;
use atlas_term::wheel::{Delta, Route};

use super::shared::Shared;
use super::with_term;

/// Silence after the last wheel event (fingers up and momentum over) before the offset snaps to a row.
pub(super) const SETTLE: Duration = Duration::from_millis(110);
/// How long the scrollbar thumb stays after the last wheel event (macOS overlay scrollbars).
const THUMB: Duration = Duration::from_millis(1000);

/// What the page sends for one `wheel` event. `rows` is the delta in rows of the page's own cell height (the page
/// knows its CSS cell size, the renderer its physical one): positive = up. `precise` = a trackpad (pixel deltas).
#[derive(serde::Deserialize, Clone, Copy, Debug)]
pub struct WheelArgs {
    pub rows: f64,
    /// Sideways, in cell widths (a notch wheel: in notches): positive = left.
    #[serde(default)]
    pub cols: f64,
    pub precise: bool,
    /// The cell under the pointer (0-based), for reports to a program that owns the mouse.
    pub col: u16,
    pub row: u16,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub readonly: bool,
}

impl Shared {
    /// Apply one wheel event. Returns whether a settle must be scheduled (an offset is on screen).
    pub(super) fn wheel_event(&self, a: &WheelArgs) -> bool {
        let cell = self.state.lock().cell;
        let (cell_w, cell_h) = (f64::from(cell[0]).max(1.0), f64::from(cell[1]).max(1.0));
        let mode = self.vt.mode();
        let at = self.vt.scrollbar();
        let sideways = self.wheel.lock().sideways(
            Delta {
                px: if a.precise { a.cols * cell_w } else { a.cols },
                precise: a.precise,
            },
            cell_w,
            mode,
            a.shift,
            a.readonly,
            (a.col, a.row),
            (a.alt, a.ctrl),
        );
        if let Some(bytes) = sideways {
            self.write(&bytes);
        }
        let out = self.wheel.lock().event(
            // Rows of the page's cell → pixels of the renderer's: both are "one cell tall".
            Delta {
                px: if a.precise { a.rows * cell_h } else { a.rows },
                precise: a.precise,
            },
            cell_h,
            mode,
            at,
            a.shift,
            a.readonly,
            (a.col, a.row),
            (a.alt, a.ctrl),
        );
        match out.route {
            Route::Write(bytes) => self.write(&bytes),
            Route::Scroll(n) => {
                self.vt.scroll(n);
                // A scroll while the button selects moves the text under a still pointer: the selection ends there.
                if self.selecting.load(Ordering::Relaxed) {
                    self.vt
                        .update_selection(a.col as usize, i32::from(a.row), Side::Right);
                }
            }
            Route::None => {}
        }
        self.update(|s| {
            s.scroll_frac = out.frac as f32;
            s.dirty = true;
        });
        out.frac != 0.0
    }

    /// The gesture is over: snap the offset to the nearest row.
    pub(super) fn wheel_settle(&self) {
        let cell_h = f64::from(self.state.lock().cell[1]).max(1.0);
        let rows = self.wheel.lock().settle(cell_h);
        if rows != 0 {
            self.vt.scroll(rows);
        }
        self.update(|s| {
            s.scroll_frac = 0.0;
            s.dirty = true;
        });
    }

    /// A key, new output at the bottom or a resize: whatever offset is on screen is dropped.
    pub(super) fn wheel_reset(&self) {
        self.wheel.lock().reset();
        let had = std::mem::take(&mut self.state.lock().scroll_frac) != 0.0;
        if had {
            self.redraw();
        }
    }
}

/// One wheel event of the page (trackpad or wheel). Returns nothing: the effect is a write to the program, a
/// scroll of the scrollback, or both nothing and a smaller offset.
#[tauri::command]
pub fn term_wheel(tab: String, e: WheelArgs) -> Result<(), String> {
    apply(with_term(&tab)?, &e, false);
    Ok(())
}

/// One wheel event, from the page or from AppKit. `touching`: fingers still on the trackpad, so nothing snaps yet.
fn apply(sh: Arc<Shared>, e: &WheelArgs, touching: bool) {
    let stamp = Instant::now();
    sh.last_wheel.lock().replace(stamp);
    super::probe::wheel();
    {
        let mut s = sh.state.lock();
        s.fast_until = Some(stamp + SETTLE);
        s.thumb_until = Some(stamp + THUMB);
    }
    if sh.wheel_event(e) && !touching {
        schedule_settle(sh, stamp);
    }
}

/// One scroll event as AppKit delivers it, over the terminal view of `tab`.
#[cfg(target_os = "macos")]
pub struct NativeScroll {
    /// `scrollingDeltaY`: points (precise) or lines.
    pub dy: f64,
    /// `scrollingDeltaX`, same units: positive = left.
    pub dx: f64,
    pub precise: bool,
    /// Fingers on the trackpad (the gesture phase began or changed): no snap until they lift.
    pub touching: bool,
    /// The pointer from the view's top left corner, points.
    pub at: (f64, f64),
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    /// The refresh interval of the window's display.
    pub refresh: std::time::Duration,
}

/// Scroll the terminal of `tab` with a native event: no trip through WebKit and IPC, every event with its own delta.
/// `false`: no such terminal (the event stays the page's).
#[cfg(target_os = "macos")]
pub fn native_scroll(tab: &str, s: &NativeScroll) -> bool {
    let Ok(sh) = with_term(tab) else {
        return false;
    };
    let (cell, scale, cols, rows) = {
        let mut st = sh.state.lock();
        st.refresh = s.refresh;
        let (cols, rows) = sh.vt.size();
        (st.cell, st.scale, cols, rows)
    };
    let (cell_w, cell_h) = (f64::from(cell[0]).max(1.0), f64::from(cell[1]).max(1.0));
    let d = atlas_term::wheel::mac_delta(s.dy, s.precise, scale);
    let index =
        |at: f64, cell: f64, n: u16| ((at * scale / cell).max(0.0) as u16).min(n.saturating_sub(1));
    let across = atlas_term::wheel::mac_delta(s.dx, s.precise, scale);
    apply(
        sh.clone(),
        &WheelArgs {
            rows: if d.precise { d.px / cell_h } else { d.px },
            cols: if across.precise {
                across.px / cell_w
            } else {
                across.px
            },
            precise: d.precise,
            col: index(s.at.0, cell_w, cols),
            row: index(s.at.1, cell_h, rows),
            shift: s.shift,
            alt: s.alt,
            ctrl: s.ctrl,
            readonly: sh.ended.load(Ordering::Relaxed),
        },
        s.touching,
    );
    true
}

/// After `SETTLE` of silence, snap. Every event re-arms by replacing the stamp: only the task whose stamp is
/// still the latest acts, so a continuing gesture never snaps mid-way.
fn schedule_settle(sh: Arc<Shared>, stamp: Instant) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        if *sh.last_wheel.lock() == Some(stamp) {
            sh.wheel_settle();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_scrollback(sh: &Shared) {
        let mut b = Vec::new();
        for i in 0..60 {
            b.extend_from_slice(format!("line {i}\r\n").as_bytes());
        }
        sh.vt.feed(&b);
    }

    fn args(rows: f64) -> WheelArgs {
        WheelArgs {
            rows,
            cols: 0.0,
            precise: true,
            col: 0,
            row: 0,
            shift: false,
            alt: false,
            ctrl: false,
            readonly: false,
        }
    }

    fn rig() -> Arc<Shared> {
        let sh = Shared::for_test(20, 4);
        sh.state.lock().cell = [16.0, 32.0];
        feed_scrollback(&sh);
        sh
    }

    // Incident: a trackpad's small deltas never reached the scrollback (each was rounded to zero), and the
    // renderer had no way to show anything between two rows.
    #[test]
    fn small_trackpad_deltas_scroll_the_scrollback_and_leave_a_sub_row_offset() {
        let sh = rig();
        assert!(
            sh.wheel_event(&args(0.3)),
            "up from the live bottom: an offset (older lines come in from above) and a settle"
        );
        assert_eq!(sh.vt.scrollbar().0, 0);
        sh.vt.scroll(10);
        sh.wheel.lock().reset();
        let mut moved = 0;
        for _ in 0..7 {
            sh.wheel_event(&args(0.3));
            moved = sh.vt.scrollbar().0 - 10;
        }
        assert_eq!(moved, 2, "7 × 0.3 = 2.1 rows");
        let f = sh.state.lock().scroll_frac;
        assert!((f - 0.1).abs() < 1e-3, "{f}");
    }

    #[test]
    fn settling_snaps_to_the_nearest_row_and_clears_the_offset() {
        let sh = rig();
        sh.vt.scroll(10);
        sh.wheel_event(&args(0.7));
        assert!(sh.state.lock().scroll_frac > 0.0);
        sh.wheel_settle();
        assert_eq!(sh.state.lock().scroll_frac, 0.0);
        assert_eq!(sh.vt.scrollbar().0, 10 + 1, "0.7 of a row rounds to one");
    }

    #[test]
    fn a_program_that_owns_the_mouse_gets_one_write_and_never_an_offset() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sh = Arc::new(Shared::with_writer(20, 4, tx));
        sh.state.lock().cell = [16.0, 32.0];
        feed_scrollback(&sh);
        sh.vt.feed(b"\x1b[?1000h\x1b[?1006h");
        let mut a = args(3.0);
        a.col = 4;
        a.row = 2;
        assert!(!sh.wheel_event(&a));
        let sent: Vec<Vec<u8>> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(
            sent,
            [b"\x1b[<64;5;3M".repeat(3)],
            "one write, three reports"
        );
        assert_eq!(sh.state.lock().scroll_frac, 0.0);
        assert_eq!(sh.vt.scrollbar().0, 0, "the viewport did not move");
    }

    // Incident (2026-10-26, "o scroll não funciona no omp"): an agent TUI on the primary screen keeps redrawing its
    // status rows at the bottom (cursor moves, erase-line, rewrite) while the user scrolls up. The viewport must stay
    // where the wheel left it through that redraw, and a trackpad gesture must actually move it.
    #[test]
    fn a_gesture_scrolls_back_and_stays_there_while_the_program_redraws_its_bottom_rows() {
        let sh = rig();
        for _ in 0..20 {
            sh.wheel_event(&args(0.5));
        }
        let (off, _) = sh.vt.scrollbar();
        assert!(off >= 9, "a 10-row gesture moved the viewport {off} rows");
        // omp-style redraw of the last rows, no newline: the history does not grow.
        for i in 0..50 {
            sh.vt
                .feed(format!("\x1b[4;1H\x1b[2Kstatus {i}\x1b[3;1H\x1b[2Kspinner {i}").as_bytes());
        }
        assert_eq!(sh.vt.scrollbar().0, off, "the redraw moved the viewport");
        // New lines while scrolled back: the view stays on the same text (the offset grows with the history).
        sh.vt.feed(b"\x1b[4;1Hnew line\r\nanother\r\n");
        assert!(
            sh.vt.scrollbar().0 >= off,
            "new output pulled the viewport down"
        );
    }

    // Selecting with the button down and scrolling without moving the pointer: the selection has to take the lines
    // that come in, or what ⌘C copies is not what was swept over.
    #[test]
    fn a_scroll_while_selecting_extends_the_selection_to_the_pointer() {
        let sh = rig();
        sh.vt
            .start_selection(0, 0, atlas_term::SelectionType::Lines, Side::Left);
        sh.selecting.store(true, Ordering::Relaxed);
        sh.wheel_event(&args(5.0));
        let lines = sh.vt.end_selection().unwrap().lines().count();
        assert_eq!(
            lines, 6,
            "the five rows that scrolled in, and the one it started on"
        );
    }

    #[test]
    fn a_scroll_after_the_button_is_up_leaves_the_selection_alone() {
        let sh = rig();
        sh.vt
            .start_selection(0, 0, atlas_term::SelectionType::Lines, Side::Left);
        sh.wheel_event(&args(5.0));
        assert_eq!(sh.vt.end_selection().unwrap().lines().count(), 1);
    }

    // An input method composes where the cursor is: scrolled back, the preedit was drawn nowhere.
    #[test]
    fn composing_goes_back_to_the_cursor() {
        let sh = rig();
        sh.wheel_event(&args(10.0));
        sh.set_preedit("にほ".into());
        assert_eq!(sh.vt.scrollbar().0, 0);
        sh.wheel_event(&args(10.0));
        sh.set_preedit(String::new());
        assert_eq!(
            sh.vt.scrollbar().0,
            10,
            "the end of a composition moves nothing"
        );
    }

    #[test]
    fn a_reset_drops_the_offset_and_the_remainder() {
        let sh = rig();
        sh.vt.scroll(10);
        sh.wheel_event(&args(0.4));
        sh.wheel_reset();
        assert_eq!(sh.state.lock().scroll_frac, 0.0);
        sh.wheel_event(&args(0.4));
        assert!(
            (sh.state.lock().scroll_frac - 0.4).abs() < 1e-3,
            "no leftover from before the reset"
        );
    }

    // Contract: `apps/desktop/src/lib/__fixtures__/term-wheel-args.json` is what `wheelArgs` (page side) really
    // produces; `wheel.test.ts` pins the producer to it and this deserializes it with the real consumer.
    #[test]
    fn wheel_args_fixture_is_what_the_page_sends() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/term-wheel-args.json");
        let a: WheelArgs = serde_json::from_str(&std::fs::read_to_string(path).unwrap())
            .expect("the page's payload must deserialize");
        assert_eq!((a.rows, a.precise, a.col, a.row), (1.5, true, 4, 2));
        assert!(a.shift && !a.alt && !a.ctrl && !a.readonly);
    }
}
