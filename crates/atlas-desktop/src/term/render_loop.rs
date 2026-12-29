//! The per-terminal render thread: sleeps until new bytes, a resize, a blink/bell deadline or
//! the watchdog's next check, then snapshots the VT and draws it.
//!
//! Locking invariant (#108): nothing in here takes `TERMS`. The thread owns its renderer and
//! reaches the rest of the world only through its own `Shared` (a per-terminal mutex held for a
//! few field reads, never across a draw) and the callbacks it is given. A renderer that blocks
//! (`get_current_texture` waits for vsync, a wedged Metal layer waits forever) therefore blocks
//! this tab's thread and nothing else: not the main thread, not the registry, not other tabs.
//! Recovery is driven from here too (see `watchdog`): a frame that is owed but not presented is
//! drawn again, and after ~2 s the surface is rebuilt by `rebuild`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_term::{Drawn, FontResolution, FontSpec, Frame, Renderer};

use super::blink::Blink;
use super::release::Release;
use super::shared::Shared;
use super::watchdog::{Action, Watchdog, Why};

/// The shortest time between two draws of one terminal: one display refresh (60 Hz floor; a faster panel only
/// loses the ability to draw twice in the time it can show one). Output marks the screen dirty; the frame that
/// follows is the latest state (Ghostty draws on the display link, not per read).
pub(super) const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_micros(16_667);

/// While scrolling the interval is the display's own (`State::refresh`).
///
/// When the next frame may be drawn after the last one at `last`: `None` = now (an idle terminal draws at once, so
/// typing never waits a refresh); otherwise one refresh interval after the last frame.
pub(super) fn pace_until(last: Instant, now: Instant, interval: Duration) -> Option<Instant> {
    let ready = last + interval;
    (now < ready).then_some(ready)
}

/// Selection highlight: #264F78 at ~67% opacity.
const SELECTION: [u8; 4] = [38, 79, 120, 170];
/// Search matches (dim amber) and the current match (strong orange), alpha-blended.
const SEARCH: [u8; 4] = [255, 200, 0, 90];
const SEARCH_CURRENT: [u8; 4] = [255, 140, 0, 200];

/// What the loop needs from a renderer; `Renderer` is the real one, tests supply a fake.
pub(super) trait Present {
    fn set_ligatures(&mut self, on: bool);
    fn font_spec(&self) -> &FontSpec;
    fn set_font(&mut self, pt: f32, spec: &FontSpec) -> ((u16, u16), FontResolution);
    fn resize(&mut self, w: u32, h: u32) -> (u16, u16);
    fn pixel_size(&self) -> (u32, u32);
    fn cell_px(&self) -> [f32; 2];
    fn stats(&self) -> atlas_term::Stats;
    fn reset_stats(&mut self);
    fn render(&mut self, f: &Frame) -> Result<Drawn, String>;
}

impl Present for Renderer {
    fn set_ligatures(&mut self, on: bool) {
        Renderer::set_ligatures(self, on)
    }
    fn font_spec(&self) -> &FontSpec {
        Renderer::font_spec(self)
    }
    fn set_font(&mut self, pt: f32, spec: &FontSpec) -> ((u16, u16), FontResolution) {
        Renderer::set_font(self, pt, spec)
    }
    fn resize(&mut self, w: u32, h: u32) -> (u16, u16) {
        Renderer::resize(self, w, h)
    }
    fn pixel_size(&self) -> (u32, u32) {
        Renderer::pixel_size(self)
    }
    fn cell_px(&self) -> [f32; 2] {
        Renderer::cell_px(self)
    }
    fn stats(&self) -> atlas_term::Stats {
        Renderer::stats(self)
    }
    fn reset_stats(&mut self) {
        Renderer::reset_stats(self)
    }
    fn render(&mut self, f: &Frame) -> Result<Drawn, String> {
        Renderer::render(self, f)
    }
}

/// Told when the font request resolved to a family other than the one asked for.
pub(super) type FontHook = Box<dyn Fn(&FontSpec, &FontResolution) + Send>;
/// Replaces a renderer by one at `(physical w, h)`; `Err` gives the old one back, boxed so the
/// failure path stays small (a `Renderer` is kilobytes).
pub(super) type RebuildHook<R> = Box<dyn FnMut(R, (u32, u32), Why) -> Result<R, Box<R>> + Send>;
/// Records an incident: `(kind, detail)`.
pub(super) type IncidentHook = Box<dyn Fn(&str, &str) + Send>;

/// The side effects of a terminal's render thread, so the loop itself is plain logic.
pub(super) struct Hooks<R> {
    pub(super) on_resize: Box<dyn Fn(u16, u16) + Send>,
    pub(super) on_font: FontHook,
    /// A frame is on the layer: the native view may be shown (see `Placement`).
    pub(super) on_first_frame: Box<dyn FnMut() + Send>,
    /// Where the presented viewport is, `(lines up from the live bottom, scrollback lines)`: the page's scrollbar
    /// and jump-down button. Told when it changes while scrolled back, when it returns to the bottom (`(0, _)`), and
    /// again whenever the view is shown anew (the page's component may be a fresh one).
    pub(super) on_scrolled: Box<dyn FnMut(u32, u32) + Send>,
    /// Build a replacement surface and renderer at `(physical w, h)` (a new native view, so it
    /// runs on the main thread) and retire the old one, which it drops before releasing the old
    /// view (a surface must be gone before its view). `Err` gives the old renderer back (boxed):
    /// the replacement could not be made.
    pub(super) rebuild: RebuildHook<R>,
    /// Build a renderer on the terminal's CURRENT view at `(physical w, h)`, after the loop released the old one
    /// (#254). The font, scale and ligatures come from the terminal's state. `Err` is why not: the loop retries.
    pub(super) acquire: AcquireHook<R>,
    /// Ask the window itself whether it can be seen, when frames have been held as occluded for a while.
    pub(super) window_visible: Box<dyn Fn() -> bool + Send>,
    /// How long a hidden view keeps its renderer; `None` never releases it (`release::ENABLED`).
    pub(super) release_after: Option<std::time::Duration>,
    /// An incident for the diagnostics report: `(kind detail)`.
    pub(super) incident: IncidentHook,
}

/// Builds a renderer on the terminal's own view at `(physical w, h)`.
pub(super) type AcquireHook<R> = Box<dyn FnMut((u32, u32)) -> Result<R, String> + Send>;

pub(super) fn render_loop<R: Present>(first: R, sh: Arc<Shared>, mut hooks: Hooks<R>) {
    // `None` while the renderer is released (a view hidden for `release_after`): the GPU holds nothing for this
    // terminal and geometry, font and ligature requests wait in `State` until the view is shown and one is built.
    let mut r: Option<R> = Some(first);
    // The surface size of the renderer that was released, for the one that replaces it.
    let mut last_px = (1, 1);
    // The ligature setting last applied, re-applied to a renderer built after a release.
    let mut ligatures_cur: Option<bool> = None;
    let mut release = Release::new(hooks.release_after);
    let mut first_frame_pending = true;
    let mut pal = sh.state.lock().pal.clone();
    let mut frame = Frame::default();
    let mut blink = Blink::new(Instant::now());
    let mut dog = Watchdog::default();
    // A rebuild was recorded and no frame has been presented since: say so when one is.
    let mut stall_logged = false;
    // Why the last try presented nothing, for the record of a rebuild.
    let mut missed = "";
    // Output arrived while the view was parked: draw once when it is shown again.
    let mut stale = false;
    // What `on_scrolled` was last told; `None`: nothing since the view was (re)shown.
    let mut told: Option<(u32, u32)> = None;
    // When this terminal last started a draw: the next one waits for a refresh interval after it.
    let mut last_draw: Option<Instant> = None;
    loop {
        let (size, font_pt, font_new, ligatures, focused, bell, forced, demand) = {
            let mut s = sh.state.lock();
            loop {
                // A parked view has no blink or bell to show; waking for them is pure waste.
                let hidden = !first_frame_pending && !sh.placement.lock().is_shown();
                // Hidden with no renderer: output, geometry and fonts wait for the show; only `closed` and a
                // rebuild request (which is dropped below) end the wait.
                let idle = hidden && r.is_none();
                if s.closed || s.rebuild.is_some() || (!idle && (s.size.is_some() || s.dirty)) {
                    // New output or input: restart the blink cycle visible.
                    blink.restart(Instant::now());
                    break;
                }
                let now = Instant::now();
                release.observe(hidden, now);
                let release_at = r.as_ref().and_then(|_| release.deadline());
                let blink_at = blink.deadline(frame.cursor_blinks, hidden);
                let bell = s.bell_until.filter(|_| !hidden);
                let thumb = s.thumb_until.filter(|_| !hidden);
                let next = [blink_at, bell, thumb, release_at, dog.next_check(now)]
                    .into_iter()
                    .flatten()
                    .min();
                let Some(next) = next else {
                    sh.wake.wait(&mut s);
                    continue;
                };
                if !sh.wake.wait_until(&mut s, next).timed_out() {
                    continue;
                }
                let now = Instant::now();
                let mut owed = false;
                if s.bell_until.is_some_and(|b| b <= now) {
                    s.bell_until = None;
                    owed = true;
                }
                if s.thumb_until.is_some_and(|t| t <= now) {
                    s.thumb_until = None;
                    owed = true;
                }
                if frame.cursor_blinks {
                    owed |= blink.tick(now);
                }
                owed |= r.is_some() && release.due(now);
                // A timer that changed nothing (the blink came due while resting, a watchdog check with no frame
                // owed) draws nothing: the watchdog's own `poll` below decides whether a redraw is due.
                if owed || dog.next_check(now).is_some_and(|c| c <= now) {
                    break;
                }
                continue;
            }
            if s.closed {
                return;
            }
            let hidden = !first_frame_pending && !sh.placement.lock().is_shown();
            if r.is_none() && hidden {
                // Nothing to draw with and nothing to show: take only the rebuild request (there is no surface to
                // rebuild; the one built on show is fresh) and leave the rest for then.
                s.rebuild = None;
                (None, None, None, None, s.focused, false, None, false)
            } else {
                // One frame per display refresh, always of the latest state: output that arrives while we wait just
                // marks the screen dirty again (it is drawn by the frame that ends the wait). Geometry, a rebuild and
                // `closed` are not paced.
                if let Some(t) = last_draw
                    && s.rebuild.is_none()
                    && s.size.is_none()
                    && s.font_pt.is_none()
                    && s.font_new.is_none()
                {
                    let now = Instant::now();
                    let interval = if s.fast_until.is_some_and(|u| now < u) {
                        s.refresh
                    } else {
                        FRAME_INTERVAL
                    };
                    let ready = pace_until(t, now, interval).unwrap_or(now);
                    while Instant::now() < ready
                        && !s.closed
                        && s.rebuild.is_none()
                        && s.size.is_none()
                    {
                        sh.wake.wait_until(&mut s, ready);
                    }
                    if s.closed {
                        return;
                    }
                }
                if let Some(r) = r.as_mut()
                    && std::mem::take(&mut s.reset)
                {
                    r.reset_stats();
                }
                let demand = std::mem::take(&mut s.dirty);
                if std::mem::take(&mut s.pal_new) {
                    pal = s.pal.clone();
                }
                (
                    s.size.take(),
                    s.font_pt.take(),
                    s.font_new.take(),
                    s.ligatures.take(),
                    s.focused,
                    ringing(s.bell_until, Instant::now()),
                    s.rebuild.take(),
                    demand,
                )
            }
        };
        let now = Instant::now();
        // A view parked by the page (background tab or worktree, dialog open, space moving) is
        // invisible: drawing it only queues vsync-blocked work on the one shared GPU queue, once
        // per byte burst per tab (many streaming agents made that the freeze). Its first frame
        // still draws (the view is shown by it), and the watchdog stands down: nothing is owed.
        // Shown again after being parked: the view waits off screen for a fresh frame (`Placement::request`), so
        // one is drawn now and the hook puts the view over its pane, like a first frame.
        if sh.placement.lock().awaiting() {
            told = None;
            first_frame_pending = true;
            stale = true;
        }
        let parked = !first_frame_pending && !sh.placement.lock().is_shown();
        release.observe(parked, now);
        if parked
            && release.due(now)
            && let Some(old) = r.take()
        {
            // Hidden for the whole delay: give the GPU back (swapchain, atlases, buffers). The view stays; the
            // screen and scrollback are in the `Vt`.
            last_px = old.pixel_size();
            drop(old);
        }
        if let Some(on) = ligatures {
            ligatures_cur = Some(on);
        }
        if parked {
            stale |= demand;
            if forced.is_none() {
                dog.settle();
            }
        } else if demand
            || stale
            || forced.is_some()
            || size.is_some()
            || font_pt.is_some()
            || font_new.is_some()
            || ligatures.is_some()
        {
            // Anything that got us here but a bare timer tick owes a frame; a tick itself is judged
            // by `poll` below (it must not count as new demand, or an idle tab would redraw forever).
            dog.owe(now);
        }
        // Shown again after a release: build the renderer on the same view at the size asked for, then carry on as
        // for any frame (the pending font, size and ligatures apply to it below).
        let mut acquired = false;
        if r.is_none() {
            if parked {
                continue;
            }
            match (hooks.acquire)(size.unwrap_or(last_px)) {
                Ok(mut new) => {
                    if let Some(on) = ligatures_cur {
                        new.set_ligatures(on);
                    }
                    r = Some(new);
                    acquired = true;
                    first_frame_pending = true;
                }
                Err(e) => {
                    (hooks.incident)("terminal-reacquire-failed", &e);
                    // Try again on the watchdog's schedule; the requests already taken go back.
                    sh.update(|s| {
                        s.size = size.or(s.size);
                        s.font_pt = font_pt.or(s.font_pt);
                        s.font_new = font_new.or_else(|| s.font_new.take());
                        s.ligatures = ligatures.or(s.ligatures);
                    });
                    dog.rebuilt(Instant::now());
                    continue;
                }
            }
        }
        let Some(mut cur) = r.take() else { continue };
        let mut why = forced.filter(|_| !acquired);
        if why.is_none() && !parked && !acquired {
            match dog.poll(now) {
                Action::Rebuild => why = Some(Why::Stalled),
                // One stale answer is not the window: a surface that says "occluded" for a visible window is gone.
                Action::Confirm if (hooks.window_visible)() => why = Some(Why::Occluded),
                _ => {}
            }
        }
        if let Some(why) = why {
            let (w, h) = size.unwrap_or_else(|| cur.pixel_size());
            let age = dog.frame_age(now);
            let missed = std::mem::take(&mut missed);
            stall_logged = true;
            (hooks.incident)(
                "terminal-rebuild",
                &format!(
                    "{}{missed}: last frame {} ago",
                    why.as_str(),
                    age.map_or("never".into(), |a| format!("{} ms", a.as_millis()))
                ),
            );
            cur = match sh.busy(|| (hooks.rebuild)(cur, (w, h), why)) {
                Ok(new) => {
                    // The new surface is blank: its first frame is the one that shows the view.
                    first_frame_pending = true;
                    new
                }
                // Could not (no main thread, no GPU): keep the old one and try again on the
                // watchdog's schedule.
                Err(old) => *old,
            };
            dog.rebuilt(Instant::now());
        }
        if let Some(on) = ligatures {
            cur.set_ligatures(on);
        }
        // A new font size or family changes the cell size, so the grid is re-fitted (and
        // the pty told) exactly like a resize.
        let font_change = match (font_new, font_pt) {
            (None, None) => None,
            (spec, pt) => {
                let spec = spec.unwrap_or_else(|| cur.font_spec().clone());
                let pt = pt.unwrap_or_else(|| sh.state.lock().font_cur);
                let (grid, res) = cur.set_font(pt, &spec);
                (hooks.on_font)(&spec, &res);
                Some(grid)
            }
        };
        // The page sends the size with every placement: only another one clears the drawable.
        let resized = size.is_some_and(|s| s != cur.pixel_size());
        let fitted = match (font_change, size) {
            (Some(grid), size) => Some(size.map_or(grid, |(w, h)| cur.resize(w, h))),
            (None, Some((w, h))) => Some(cur.resize(w, h)),
            (None, None) => None,
        };
        if let Some((cols, rows)) = fitted {
            let [cw, ch] = cur.cell_px();
            sh.vt.set_cell_px(cw, ch);
            if sh.vt.size() != (cols, rows) {
                sh.vt.resize(cols, rows);
                (hooks.on_resize)(cols, rows);
            }
        }
        if parked && forced.is_none() {
            // Geometry and fonts above stay current so showing it again is one draw; the content
            // is drawn then (`stale`).
            r = Some(cur);
            continue;
        }
        frame.selection_color = SELECTION;
        frame.search_color = SEARCH;
        frame.search_current_color = SEARCH_CURRENT;
        frame.focused = focused;
        frame.blink_on = blink.on();
        // Smooth scrolling: the offset the wheel left, drawn with the row above and below the viewport.
        let (frac, preedit, thumb) = {
            let s = sh.state.lock();
            let scrolling = s.thumb_until.is_some_and(|t| Instant::now() < t);
            (s.scroll_frac, s.preedit.clone(), s.thumb_held || scrolling)
        };
        frame.thumb = thumb;
        frame.over = u32::from(frac != 0.0);
        frame.scroll_frac = frac;
        // Half a synchronized update is on the grid: the layer keeps the last frame, the update's end asks again. A
        // resize or a new surface has nothing to keep and draws what there is.
        if !sh.vt.snapshot(&pal, &mut frame) && !resized && why.is_none() && !acquired {
            dog.held(Instant::now());
            r = Some(cur);
            continue;
        }
        stale = false;
        if !preedit.is_empty() {
            frame.overlay_preedit(&preedit);
        }
        last_draw = Some(Instant::now());
        if bell {
            let tint = |c: [u8; 4]| {
                [
                    c[0].saturating_add(40),
                    c[1].saturating_add(40),
                    c[2].saturating_add(40),
                    c[3],
                ]
            };
            frame.bg.iter_mut().for_each(|c| *c = tint(*c));
            frame.clear = tint(frame.clear);
        }
        match sh.busy(|| cur.render(&frame)) {
            Ok(Drawn::Presented) => {
                dog.presented(Instant::now());
                super::probe::frame(
                    f64::from(frame.total_lines.saturating_sub(frame.rows))
                        - f64::from(frame.display_offset)
                        - f64::from(frame.scroll_frac),
                );
                let max = frame.total_lines.saturating_sub(frame.rows);
                // At the bottom only the offset matters: output there grows `max` with every frame.
                let at = if frame.display_offset == 0 {
                    (0, 0)
                } else {
                    (frame.display_offset, max)
                };
                if told != Some(at) {
                    told = Some(at);
                    (hooks.on_scrolled)(at.0, at.1);
                }
                if stall_logged {
                    (hooks.incident)("terminal-recovered", "frames are being presented again");
                    stall_logged = false;
                }
                // The first presented frame: the native view may be shown now (see `Placement`).
                if std::mem::take(&mut first_frame_pending) {
                    (hooks.on_first_frame)();
                }
            }
            // No texture to draw into: still owed, the watchdog draws again without new bytes.
            Ok(Drawn::NoTexture) => missed = " (no texture)",
            Ok(Drawn::Occluded) => dog.occluded(Instant::now()),
            // i18n-ignore: log
            Err(e) => eprintln!("atlas-term render: {e}"),
        }
        {
            let mut s = sh.state.lock();
            s.stats = cur.stats();
            s.cell = cur.cell_px();
        }
        r = Some(cur);
    }
}

/// The visual bell still tints: one that rang while the pane was hidden is over by the time it shows again.
fn ringing(until: Option<Instant>, now: Instant) -> bool {
    until.is_some_and(|until| until > now)
}

#[cfg(test)]
#[path = "render_loop_tests.rs"]
mod tests;
