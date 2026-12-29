//! Opening, moving and closing a terminal: the AppKit view, the render thread and the
//! reader task that feeds the `Vt` from hostd.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use atlas_term::colors::{Palette, Rgb as TermRgb, parse_hex};
use atlas_term::{Renderer, Replay, Stats, Vt, VtEvent};
use parking_lot::{Condvar, Mutex};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncReadExt;

use super::native;
use super::release;
use super::render_loop::{Hooks, render_loop};
use super::shared::{BELL, Placement, Shared, State};
use super::watchdog::Why;
use super::{APP, TERMS, Term, TermPrefs, on_main, pty_writer, with_term, write_clipboard};
use crate::host::HostHub;

/// Where a hidden terminal's view is parked.
const OFFSCREEN: f64 = -20_000.0;

/// Optional `#rrggbb` theme colors beyond fg/bg (Ghostty `cursor-color`, `cursor-text`,
/// `selection-background`, `selection-foreground`). Empty strings count as unset.
#[derive(Default)]
pub(super) struct ExtraColors {
    pub(super) cursor: Option<String>,
    pub(super) cursor_text: Option<String>,
    pub(super) selection_bg: Option<String>,
    pub(super) selection_fg: Option<String>,
}

fn opt_hex(name: &str, v: Option<&str>) -> Result<Option<TermRgb>, String> {
    match v.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => parse_hex(s)
            .map(Some)
            .ok_or_else(|| format!("{name}: expected #rrggbb")),
    }
}

/// `#rrggbb` fg/bg + optional 16 ANSI overrides (`null` slots keep the default) and the
/// optional cursor/selection colors.
pub(super) fn build_palette(
    fg: &str,
    bg: &str,
    ansi16: Option<&[Option<String>]>,
    min_contrast: Option<f32>,
    extra: &ExtraColors,
) -> Result<Palette, String> {
    let ansi: Option<[Option<TermRgb>; 16]> = ansi16.filter(|v| v.len() >= 16).map(|v| {
        let mut a = [None; 16];
        for (slot, s) in a.iter_mut().zip(v) {
            *slot = s.as_deref().and_then(parse_hex);
        }
        a
    });
    let mut pal = Palette::new(
        parse_hex(fg).ok_or("fg: expected #rrggbb")?,
        parse_hex(bg).ok_or("bg: expected #rrggbb")?,
        ansi.as_ref(),
    )
    .with_cursor(opt_hex("cursor", extra.cursor.as_deref())?);
    pal.cursor_text = opt_hex("cursor_text", extra.cursor_text.as_deref())?;
    pal.selection_bg = opt_hex("selection_bg", extra.selection_bg.as_deref())?;
    pal.selection_fg = opt_hex("selection_fg", extra.selection_fg.as_deref())?;
    pal.min_contrast = min_contrast.unwrap_or(0.0);
    Ok(pal)
}

/// `term://font` `{tab, requested, resolved}`: only when a requested family could not be
/// used as asked (none installed, or a later candidate won), once per font change.
pub(super) fn emit_font_event(
    app: &AppHandle,
    tab: &str,
    spec: &atlas_term::FontSpec,
    res: &atlas_term::FontResolution,
) {
    if spec.families.is_empty() || res.matched == Some(0) {
        return;
    }
    let _ = app.emit(
        "term://font",
        json!({"tab": tab, "requested": spec.families, "resolved": res.family}),
    );
}

/// Open (or move) the GPU terminal for `tab` over the pane rect; `fg`/`bg` are `#rrggbb`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn term_open(
    app: AppHandle,
    tab: String,
    pty: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fg: String,
    bg: String,
    ansi16: Option<Vec<Option<String>>>,
    min_contrast: Option<f32>,
    prefs: Option<TermPrefs>,
    cursor: Option<String>,
    cursor_text: Option<String>,
    selection_bg: Option<String>,
    selection_fg: Option<String>,
) -> Result<(), String> {
    // A terminal whose render thread died (a panic in wgpu, say) keeps its registry entry but
    // never draws again: drop it and open a fresh one (the pty and its output live in hostd).
    // So does one of the tab's previous pty (a restarted terminal): the view shows the old program.
    let stale = TERMS.lock().get(&tab).is_some_and(|t| t.pty != pty);
    if stale || dropped(&tab) {
        let _ = term_close(app.clone(), tab.clone()).await;
    }
    if TERMS.lock().contains_key(&tab) {
        // Taken over by another pane (a split, a moved tab): its theme and prefs may have changed meanwhile.
        super::settings::term_recolor(
            Some(tab.clone()),
            fg,
            bg,
            ansi16,
            min_contrast,
            cursor,
            cursor_text,
            selection_bg,
            selection_fg,
        )?;
        if let Some(prefs) = prefs {
            super::settings::term_set_prefs(Some(tab.clone()), prefs)?;
        }
        return term_bounds(app, tab, x, y, w, h, true, None).await;
    }
    let _ = APP.set(app.clone());
    let raw = atlas_host::client::attach_raw(&atlas_host::paths::base(), &pty, true)
        .await
        .map_err(|e| format!("GPU terminal (local terminals only): {e:#}"))?;
    let scale = native::scale(&app)?;
    let ns_win = native::window(&app)?;
    let extra = ExtraColors {
        cursor,
        cursor_text,
        selection_bg,
        selection_fg,
    };
    let pal = build_palette(&fg, &bg, ansi16.as_deref(), min_contrast, &extra)?;
    let (cols, rows) = (
        raw.info["cols"].as_u64().unwrap_or(80) as u16,
        raw.info["rows"].as_u64().unwrap_or(24) as u16,
    );
    let prefs = prefs.unwrap_or_default();
    let font_pt = prefs.font_size.clamp(6.0, 48.0);
    let spec = prefs.font_spec();
    let (a, t) = (app.clone(), tab.clone());
    let (writer_tx, writer) = pty_writer(&app, &pty);
    let reply = writer_tx.clone();
    let shared = Arc::new_cyclic(|weak: &std::sync::Weak<Shared>| {
        let weak = weak.clone();
        Shared {
            busy: Default::default(),
            on_stuck: Default::default(),
            vt: Vt::new(cols, rows, move |e| match e {
                VtEvent::Write(s) => {
                    let _ = reply.send(s.into_bytes());
                }
                VtEvent::ClipboardWrite(text) => {
                    let policy = weak.upgrade().map(|s| s.osc52.lock().clone());
                    match policy.as_deref().unwrap_or("ask") {
                        "deny" => {}
                        "ask" => {
                            let _ = a.emit("term://osc52", json!({"tab": t, "text": text}));
                        }
                        _ => write_clipboard(&text),
                    }
                }
                VtEvent::Bell => {
                    if let Some(sh) = weak.upgrade() {
                        sh.update(|s| s.bell_until = Some(Instant::now() + BELL));
                    }
                    // Off the VT lock: AppKit calls must not run under `feed`.
                    let a = a.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Some(win) = a.get_window("main")
                            && crate::agent_mode::Mode::current().focus_allowed()
                            && !win.is_focused().unwrap_or(true)
                        {
                            let _ = win.request_user_attention(Some(
                                tauri::UserAttentionType::Informational,
                            ));
                        }
                    });
                }
                VtEvent::Cwd(cwd) => {
                    let _ = a.emit("term://cwd", json!({"tab": t, "cwd": cwd}));
                }
                VtEvent::CommandFinished(exit) => {
                    let _ = a.emit("term://command", json!({"tab": t, "exit": exit}));
                }
                VtEvent::Notify { title, body } => {
                    let _ = a.emit(
                        "term://notify",
                        json!({"tab": t, "title": title, "body": body}),
                    );
                }
                // OSC 0/2 titles come from hostd (`pty_title`).
                VtEvent::Title(_) => {}
            }),
            state: Mutex::new(State {
                size: Some(native::pixel_size(x, y, w, h, scale)),
                pal: pal.clone(),
                pal_new: false,
                font_pt: None,
                ligatures: Some(prefs.ligatures),
                font_cur: font_pt,
                font_new: None,
                font_spec: spec.clone(),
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
                scroll_frac: 0.0,
                fast_until: None,
                refresh: super::render_loop::FRAME_INTERVAL,
                scale,
                rebuild_failures: 0,
                preedit: String::new(),
            }),
            osc52: Mutex::new(prefs.osc52.clone()),
            wake: Condvar::new(),
            placement: Mutex::new(Placement::default()),
            view: std::sync::atomic::AtomicUsize::new(0),
            retired: std::sync::atomic::AtomicUsize::new(0),
            writer: writer_tx,
            wheel: Mutex::default(),
            ended: Default::default(),
            selecting: Default::default(),
            last_wheel: Mutex::new(None),
        }
    });
    record_stuck(&app, &tab, &shared);
    shared
        .vt
        .set_options(prefs.scrollback, &prefs.cursor_shape, prefs.cursor_blink);
    shared.vt.set_scrollback_bytes(prefs.scrollback_bytes);
    shared.vt.set_palette(&pal);

    // Surface creation touches the NSView/CAMetalLayer: main thread only.
    let spec_open = spec.clone();
    let (view, renderer, resolution) = on_main(&app, move || {
        // Parked: it is moved over the pane when the first frame is drawn (`Placement`).
        new_surface(
            ns_win,
            (w, h),
            native::pixel_size(x, y, w, h, scale),
            font_pt,
            scale as f32,
            spec_open,
        )
    })?;
    shared.set_view(view);
    // Its input is DOM events on the slot, so the router leaves it to the page (`natives`).
    crate::natives::register("terminal", &tab, view, false);
    emit_font_event(&app, &tab, &spec, &resolution);
    shared.placement.lock().request((x, y, w, h), true);
    let render = spawn_render(&app, &tab, &pty, &shared, renderer, ns_win)?;
    let reader = spawn_reader(shared.clone(), atlas_host::paths::base(), pty.clone(), raw);
    TERMS.lock().insert(
        tab,
        Term {
            pty,
            shared,
            render: Some(render),
            reader,
            writer,
        },
    );
    Ok(())
}

/// Why nothing shows: for the incident record, and for the page to say so.
fn record_stuck(app: &AppHandle, tab: &str, shared: &Shared) {
    let (app, tab) = (app.clone(), tab.to_string());
    let _ = shared.on_stuck.set(Box::new(move |reason| {
        // The stream was cut and is open again: for the record, the person sees it go on.
        if reason == "cut" {
            let line = format!("tab {tab}: cut while the program ran, attached again");
            crate::diag::incident("terminal-stream", &line);
            return;
        }
        if !reason.is_empty() {
            crate::diag::incident("terminal-stuck", &format!("tab {tab}: {reason}"));
        }
        let _ = app.emit("term://stuck", json!({"tab": tab, "reason": reason}));
    }));
}

/// A parked native view and a `Renderer` drawing into it. Main thread only. `logical` is the
/// view's size in points, `pixels` the surface's physical size.
fn new_surface(
    ns_win: usize,
    logical: (f64, f64),
    pixels: (u32, u32),
    font_pt: f32,
    scale: f32,
    spec: atlas_term::FontSpec,
) -> Result<(usize, Renderer, atlas_term::FontResolution), String> {
    let view = native::create(ns_win, OFFSCREEN, OFFSCREEN, logical.0, logical.1)?;
    // SAFETY: the view stays retained until its renderer is dropped (`term_close` joins the
    // render thread first; a rebuild drops the old renderer before destroying the old view).
    match unsafe { native::renderer(view, pixels, font_pt, scale, spec) } {
        Ok((r, res)) => Ok((view, r, res)),
        Err(e) => {
            native::destroy(view);
            Err(e)
        }
    }
}

/// The render thread of `tab`: draws `renderer` and, when asked or stalled, replaces its surface.
fn spawn_render(
    app: &AppHandle,
    tab: &str,
    pty: &str,
    shared: &Arc<Shared>,
    renderer: Renderer,
    ns_win: usize,
) -> Result<thread::JoinHandle<()>, String> {
    let (sh, a, p, tab) = (
        shared.clone(),
        app.clone(),
        pty.to_string(),
        tab.to_string(),
    );
    thread::Builder::new()
        .name("atlas-term-render".into())
        .spawn(move || {
            let a_for_acquire = a.clone();
            let (resize_app, font_app, first_app, rebuild_app) =
                (a.clone(), a.clone(), a.clone(), a);
            let visible_app = resize_app.clone();
            let acquire_app = a_for_acquire;
            let (scrolled_app, scrolled_tab) = (first_app.clone(), tab.clone());
            #[cfg(target_os = "macos")]
            let first_tab = tab.clone();
            let (font_tab, incident_tab, rebuild_tab, acquire_tab) =
                (tab.clone(), tab.clone(), tab.clone(), tab);
            let (first_sh, rebuild_sh, acquire_sh) = (sh.clone(), sh.clone(), sh.clone());
            render_loop(
                renderer,
                sh,
                Hooks {
                    window_visible: {
                        let app = visible_app.clone();
                        Box::new(move || native::window_visible(&app))
                    },
                    on_resize: Box::new(move |cols, rows| {
                        let hub = resize_app.state::<Arc<HostHub>>().inner().clone();
                        let args = json!({"pty": p, "cols": cols, "rows": rows});
                        tauri::async_runtime::spawn(async move {
                            let _ = hub.call("pty_resize", args).await;
                        });
                    }),
                    on_font: Box::new(move |spec, res| {
                        emit_font_event(&font_app, &font_tab, spec, res)
                    }),
                    on_scrolled: Box::new(move |offset, max| {
                        let _ = scrolled_app.emit(
                            "term://scrolled",
                            json!({"tab": scrolled_tab, "offset": offset, "max": max}),
                        );
                    }),
                    on_first_frame: Box::new(move || {
                        let view = first_sh.view();
                        #[cfg(target_os = "macos")]
                        let ride_tab = first_tab.clone();
                        let frame = first_sh.placement.lock().drawn();
                        let retired = first_sh.retired.swap(0, Ordering::AcqRel);
                        if frame.is_some() || retired != 0 {
                            // In one main-thread turn: the old view goes as the new one arrives.
                            let _ = on_main(&first_app, move || {
                                if let Some((x, y, w, h)) = frame {
                                    native::set_frame(view, x, y, w, h);
                                    #[cfg(target_os = "macos")]
                                    native::raise(view);
                                    #[cfg(target_os = "macos")]
                                    super::ride_mac::apply(&ride_tab, view);
                                }
                                if retired != 0 {
                                    native::destroy(retired);
                                }
                                Ok(())
                            });
                        }
                        first_sh.placement.lock().landed();
                    }),
                    rebuild: Box::new(move |old: Renderer, pixels, _why| {
                        rebuild_surface(
                            &rebuild_app,
                            &rebuild_sh,
                            &rebuild_tab,
                            ns_win,
                            old,
                            pixels,
                        )
                    }),
                    acquire: Box::new(move |pixels| {
                        acquire_surface(&acquire_app, &acquire_sh, &acquire_tab, pixels)
                    }),
                    release_after: release::ENABLED.then_some(release::RELEASE_AFTER),
                    incident: Box::new(move |kind, detail| {
                        crate::diag::incident(kind, &format!("tab {incident_tab}: {detail}"))
                    }),
                },
            )
        })
        .map_err(|e| e.to_string())
}

/// This many failed rebuilds in a row on Linux and the terminal is declared unusable (`term://unusable`).
const REBUILD_GIVE_UP: u32 = 3;

/// A surface could not be made again (a rebuild, or the renderer of a view shown after its release): record it, and
/// on Linux tell the page after `REBUILD_GIVE_UP` in a row, since a blank pane is the alternative.
fn surface_failed(app: &AppHandle, sh: &Arc<Shared>, tab: &str, kind: &str, e: &str) {
    crate::diag::incident(kind, e);
    let failures = {
        let mut s = sh.state.lock();
        s.rebuild_failures += 1;
        s.rebuild_failures
    };
    // Linux: a surface that cannot be made again leaves a blank pane; tell the page once, so every terminal
    // goes back to xterm.js (macOS keeps retrying on the watchdog's schedule, as it always did).
    if cfg!(target_os = "linux") && failures == REBUILD_GIVE_UP {
        let _ = app.emit("term://unusable", json!({"tab": tab, "error": e}));
    }
}

/// A renderer on `tab`'s existing view, after the render thread released the old one while the view was hidden (#254).
/// The font, scale and ligatures are the terminal's current ones. Runs on the render thread; the surface is made on the
/// main thread like every other.
fn acquire_surface(
    app: &AppHandle,
    sh: &Arc<Shared>,
    tab: &str,
    pixels: (u32, u32),
) -> Result<Renderer, String> {
    let (font_pt, spec, scale) = {
        let s = sh.state.lock();
        (s.font_cur, s.font_spec.clone(), s.scale)
    };
    let view = sh.view();
    let started = Instant::now();
    // SAFETY: the view outlives the renderer: `term_close` joins this thread before destroying it, and a rebuild drops
    // the renderer before the view it replaces.
    let made = on_main(app, move || unsafe {
        native::renderer(view, pixels, font_pt, scale as f32, spec)
    });
    match made {
        Ok((renderer, _)) => {
            sh.state.lock().rebuild_failures = 0;
            // The measurement of #254 ("rebuild on show"): debug-assertions builds (the agent instances) say it.
            if cfg!(debug_assertions) {
                // i18n-ignore: log
                eprintln!(
                    "atlas-term: renderer rebuilt on show in {:.1} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            Ok(renderer)
        }
        Err(e) => {
            surface_failed(app, sh, tab, "terminal-reacquire-failed", &e);
            Err(e)
        }
    }
}

/// Replace `old`'s view and surface with new ones at `pixels` (the screen and scrollback live in
/// the `Vt` and are untouched). Runs on the render thread; the AppKit work hops to the main thread.
/// The new view is parked until its first frame, like a new terminal's (`Placement`). `Err(old)`:
/// the new surface could not be made, the old one stays.
fn rebuild_surface(
    app: &AppHandle,
    sh: &Arc<Shared>,
    tab: &str,
    ns_win: usize,
    old: Renderer,
    pixels: (u32, u32),
) -> Result<Renderer, Box<Renderer>> {
    let (font_pt, spec, scale) = {
        let s = sh.state.lock();
        (s.font_cur, s.font_spec.clone(), s.scale)
    };
    let ligatures = old.ligatures();
    let logical = (pixels.0 as f64 / scale, pixels.1 as f64 / scale);
    let made = on_main(app, move || {
        new_surface(ns_win, logical, pixels, font_pt, scale as f32, spec)
    });
    let (view, mut renderer, _) = match made {
        Ok(v) => v,
        Err(e) => {
            surface_failed(app, sh, tab, "terminal-rebuild-failed", &e);
            return Err(Box::new(old));
        }
    };
    sh.state.lock().rebuild_failures = 0;
    renderer.set_ligatures(ligatures);
    // Parked again: `on_first_frame` shows the new view over the pane once it has drawn.
    sh.placement.lock().parked();
    let old_view = sh.set_view(view);
    // The registry follows the tab to the new view.
    crate::natives::register("terminal", tab, view, false);
    // The old surface goes now; its view keeps the last picture on screen until the new one has drawn
    // (`on_first_frame`). A view replaced before it ever drew has no picture to keep.
    drop(old);
    if sh
        .retired
        .compare_exchange(0, old_view, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        let _ = on_main(app, move || {
            native::destroy(old_view);
            Ok(())
        });
    }
    Ok(renderer)
}

/// What `term_bounds` answers for a terminal whose view is gone (its render thread ended without
/// `term_close`); the frontend re-runs `term_open` on it (`nativeView.ts`).
pub const VIEW_DROPPED: &str = "terminal view dropped";

/// Has `tab`'s render thread ended while the tab is still open?
fn dropped(tab: &str) -> bool {
    TERMS
        .lock()
        .get(tab)
        .is_some_and(|t| t.render.as_ref().is_some_and(|r| r.is_finished()))
}

/// The most `term_bounds` waits for a view to be drawn and moved over its pane: a renderer that cannot present (a
/// covered window, a wedged layer) must not hold the page's sync chain.
const LANDING_WAIT: Duration = Duration::from_secs(1);

/// The amount of a two-finger swipe the page painted, while a terminal rides it (`ride.rs`).
#[tauri::command]
pub fn term_ride_drawn(
    app: AppHandle,
    zone: String,
    id: Option<String>,
    seq: u64,
    amount: f64,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    app.run_on_main_thread(move || super::ride_mac::drawn(&zone, id.as_deref(), seq, amount))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = (app, zone, id, seq, amount);
    Ok(())
}

/// Move/resize over the pane, answering once the view is there; `visible: false` parks it offscreen. Errors with [`VIEW_DROPPED`]
/// when the view is gone, so the frontend opens it again.
// A tauri command takes its arguments by name.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn term_bounds(
    app: AppHandle,
    tab: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    visible: bool,
    ride: Option<super::ride::Ride>,
) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    let _ = ride;
    if dropped(&tab) {
        crate::diag::incident(
            "terminal-dropped",
            &format!("tab {tab}: render thread ended"),
        );
        return Err(VIEW_DROPPED.into());
    }
    // None any more (its view was abandoned by a reload): the page opens one again.
    let shared = with_term(&tab).map_err(|_| VIEW_DROPPED.to_string())?;
    // Before the first frame is drawn the view stays parked; the rect is applied when it is (`Placement`).
    let (vx, vy) = match shared.placement.lock().request((x, y, w, h), visible) {
        Some((x, y, _, _)) => (x, y),
        None => (OFFSCREEN, OFFSCREEN),
    };
    // Read after the placement is recorded: a rebuild swaps the view, and one that lands between
    // here and the move still shows at the right place (`Placement` is what its first frame uses).
    let view = shared.view();
    // A view still waiting to be replaced moves, or is parked, with the pane too.
    let retired = shared.retired.load(Ordering::Acquire);
    on_main(&app, move || {
        native::set_frame(view, vx, vy, w, h);
        // With the move, in the same turn: a view put to rest is never shown posed, nor a riding one unposed.
        #[cfg(target_os = "macos")]
        {
            super::ride_mac::placed(&tab, ride);
            super::ride_mac::apply(&tab, view);
        }
        // Over the view it takes over from, if any: the page parks that one once this has landed.
        #[cfg(target_os = "macos")]
        if vx != OFFSCREEN {
            native::raise(view);
        }
        if retired != 0 {
            let (x, y) = if visible {
                (x, y)
            } else {
                (OFFSCREEN, OFFSCREEN)
            };
            native::set_frame(retired, x, y, w, h);
        }
        Ok(())
    })?;
    if !visible {
        // The render thread times how long the view stays hidden (`release`): it must see the hide.
        shared.wake_for_placement();
    }
    if visible {
        let scale = native::scale(&app).unwrap_or(2.0);
        let size = native::pixel_size(x, y, w, h, scale);
        shared.update(|s| {
            // A new scale (Linux: the window moved to another output) remakes the surface and its font at it.
            if native::scale_changed(s.scale, scale) {
                s.scale = scale;
                s.rebuild.get_or_insert(Why::Screens);
            }
            s.size = Some(size);
        });
        let landing = shared.placement.lock().landing();
        if let Some(landing) = landing {
            let _ = tokio::time::timeout(LANDING_WAIT, landing).await;
        }
    }
    Ok(())
}

/// "Reload the view" of a terminal whose render thread does not come back: the thread and its view are left where
/// they are (the surface cannot be taken from under it) and the page opens a new view on the same pty.
fn abandon(app: &AppHandle, tab: &str) -> Result<(), String> {
    let Some(t) = TERMS.lock().remove(tab) else {
        return Ok(());
    };
    t.reader.abort();
    t.writer.abort();
    t.shared.state.lock().closed = true;
    t.shared.wake.notify_one();
    crate::natives::unregister("terminal", tab);
    let view = t.shared.view();
    app.run_on_main_thread(move || native::set_frame(view, OFFSCREEN, OFFSCREEN, 1.0, 1.0))
        .map_err(|e| e.to_string())
}

/// "Reload terminal": replace `tab`'s surface and renderer by hand, as the watchdog does when a tab
/// stalls. The pty, its screen and its scrollback are untouched (nothing is reattached or
/// replayed). Rebuilds on the tab's render thread, so a stuck renderer does not block this call.
#[tauri::command]
pub fn term_reload(app: AppHandle, tab: String) -> Result<bool, String> {
    let sh = with_term(&tab)?;
    if sh.stuck() {
        abandon(&app, &tab)?;
        return Ok(true);
    }
    sh.rebuild(Why::Manual);
    Ok(false)
}

/// Tab ids of every open native terminal view. The page closes the ones no mounted terminal owns
/// (`lib/nativeViews.ts`): a view whose owner went away can never be parked again by anyone else.
#[tauri::command]
pub fn term_list() -> Vec<String> {
    let mut v: Vec<String> = TERMS.lock().keys().cloned().collect();
    v.sort();
    v
}

#[tauri::command]
pub async fn term_close(app: AppHandle, tab: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    super::ride_mac::placed(&tab, None);
    let Some(mut t) = TERMS.lock().remove(&tab) else {
        return Ok(());
    };
    t.reader.abort();
    t.writer.abort();
    t.shared.update(|s| s.closed = true);
    // The surface must be gone before its view is released.
    if let Some(r) = t.render.take() {
        let _ = r.join();
    }
    let view = t.shared.view();
    let retired = t.shared.retired.swap(0, Ordering::AcqRel);
    crate::natives::unregister("terminal", &tab);
    on_main(&app, move || {
        if retired != 0 {
            native::destroy(retired);
        }
        native::destroy(view);
        Ok(())
    })?;
    Ok(())
}

/// Feed `pty`'s raw stream into the terminal until the program has left or hostd cannot be asked.
///
/// A stream that ends while the program runs is opened again, with the replay: hostd cuts a view that takes nothing
/// for 2 s (so the program never waits behind it), and nothing asked again, so the screen stayed as it was while the
/// program worked and took keys (#1573). `super::reattach_all` resumes after a hostd restart.
pub(super) fn spawn_reader(
    sh: Arc<Shared>,
    dir: std::path::PathBuf,
    pty: String,
    mut raw: atlas_host::client::RawPty,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        sh.ended.store(false, Ordering::Relaxed);
        let mut wait = REATTACH_MIN;
        loop {
            // The program had already left when this stream was opened: it holds all there is.
            let last = !raw.info["exited"].is_null();
            let since = Instant::now();
            feed(&sh, raw).await;
            if last {
                break;
            }
            // A stream that keeps ending at once is not asked for in a loop.
            wait = if since.elapsed() > REATTACH_MAX {
                REATTACH_MIN
            } else {
                (wait * 2).min(REATTACH_MAX)
            };
            tokio::time::sleep(wait).await;
            match atlas_host::client::attach_raw(&dir, &pty, true).await {
                Ok(next) => {
                    sh.tell("cut");
                    raw = next;
                }
                // Closed by the person, or hostd is gone: the last screen stays.
                Err(_) => break,
            }
        }
        sh.ended.store(true, Ordering::Relaxed);
    })
}

/// The shortest and longest wait before a stream that ended is opened again.
const REATTACH_MIN: Duration = Duration::from_millis(50);
const REATTACH_MAX: Duration = Duration::from_secs(5);

/// One stream into the `Vt`, until EOF. A synchronized update (mode 2026) that never ends is flushed at its
/// deadline, also while output keeps arriving.
async fn feed(sh: &Shared, raw: atlas_host::client::RawPty) {
    // Bind the whole `RawPty`: precise capture would move only `reader` and drop
    // the write half here, which hostd reads as a hang-up.
    let mut raw = raw;
    let mut buf = vec![0u8; 64 * 1024];
    let mut replay = Replay::new(raw.info["replay"].as_u64().map(|n| n as usize));
    loop {
        let deadline = sh.vt.sync_deadline();
        if deadline.is_some_and(|d| d <= Instant::now()) {
            sh.vt.flush_sync();
            sh.redraw();
            continue;
        }
        let read = raw.reader.read(&mut buf);
        let read = match deadline {
            Some(d) => match tokio::time::timeout_at(d.into(), read).await {
                Ok(r) => r,
                Err(_) => continue,
            },
            None => read.await,
        };
        let Ok(n @ 1..) = read else { return };
        if replay.feed(&sh.vt, &buf[..n]) {
            sh.redraw();
        }
    }
}

/// Linux: the compositor's scale for the window changed (it moved to another output), or GDK gave the window a new
/// toplevel surface (hidden and shown again) that the terminals' child surfaces no longer belong to. Every terminal
/// takes the new scale, re-fits its swapchain to its last slot and rebuilds its surface and font at it. Main thread
/// (`wl`'s connection watch); the rebuilds run on the render threads.
#[cfg(target_os = "linux")]
pub(super) fn rescale_all() {
    let Some(app) = APP.get() else { return };
    let Ok(scale) = native::scale(app) else {
        return;
    };
    for (_, sh) in super::open_terms() {
        let rect = sh.placement.lock().rect();
        sh.update(|s| {
            s.scale = scale;
            if let Some((x, y, w, h)) = rect {
                s.size = Some(native::pixel_size(x, y, w, h, scale));
            }
            s.rebuild.get_or_insert(Why::Screens);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(c: Option<&str>, ct: Option<&str>, sb: Option<&str>, sf: Option<&str>) -> ExtraColors {
        let o = |s: Option<&str>| s.map(String::from);
        ExtraColors {
            cursor: o(c),
            cursor_text: o(ct),
            selection_bg: o(sb),
            selection_fg: o(sf),
        }
    }

    #[test]
    fn unset_extra_colors_keep_todays_palette() {
        let p = build_palette("#c8c8c8", "#0a0a0a", None, None, &ExtraColors::default()).unwrap();
        assert_eq!(p.cursor(&Default::default()), parse_hex("#c8c8c8").unwrap());
        assert_eq!(
            (p.cursor_text, p.selection_bg, p.selection_fg),
            (None, None, None)
        );
        // Empty strings (a frontend sending "" for unset) count as unset.
        let p = build_palette(
            "#c8c8c8",
            "#0a0a0a",
            None,
            None,
            &extra(Some(""), Some(" "), Some(""), None),
        )
        .unwrap();
        assert_eq!((p.cursor_text, p.selection_bg), (None, None));
    }

    #[test]
    fn extra_colors_are_applied() {
        let p = build_palette(
            "#c8c8c8",
            "#0a0a0a",
            None,
            Some(4.5),
            &extra(
                Some("#ff0000"),
                Some("#00ff00"),
                Some("#0000ff"),
                Some("#ffffff"),
            ),
        )
        .unwrap();
        assert_eq!(p.cursor(&Default::default()), parse_hex("#ff0000").unwrap());
        assert_eq!(p.cursor_text, parse_hex("#00ff00"));
        assert_eq!(p.selection_bg, parse_hex("#0000ff"));
        assert_eq!(p.selection_fg, parse_hex("#ffffff"));
        assert_eq!(p.min_contrast, 4.5);
    }

    #[test]
    fn invalid_extra_color_names_its_argument() {
        let err = |e: ExtraColors| {
            build_palette("#fff000", "#000000", None, None, &e)
                .err()
                .unwrap()
        };
        assert!(err(extra(Some("red"), None, None, None)).starts_with("cursor:"));
        assert!(err(extra(None, Some("#12"), None, None)).starts_with("cursor_text:"));
        assert!(err(extra(None, None, Some("nope"), None)).starts_with("selection_bg:"));
        assert!(err(extra(None, None, None, Some("#12345g"))).starts_with("selection_fg:"));
        assert!(
            build_palette("zzz", "#000000", None, None, &ExtraColors::default())
                .err()
                .unwrap()
                .starts_with("fg:")
        );
    }

    #[test]
    fn prefs_font_request_comes_from_json() {
        let prefs: TermPrefs = serde_json::from_str(
            r#"{"font_family":[" Fira Code ","","Menlo"],"font_thicken":true,"font_size":14}"#,
        )
        .unwrap();
        let spec = prefs.font_spec();
        assert_eq!(spec.families, ["Fira Code", "Menlo"]);
        assert!(spec.thicken);
        // Absent = the bundled font, no thickening.
        let d = TermPrefs::default().font_spec();
        assert!(d.families.is_empty() && !d.thicken);
    }

    // `termPrefs()` (nativeView.ts) sends `scrollback_bytes` next to `scrollback`; a key renamed on one side
    // would leave every terminal on the default budget with no error. Absent = the 64 MiB default.
    #[test]
    fn prefs_scrollback_budget_comes_from_json() {
        let prefs: TermPrefs =
            serde_json::from_str(r#"{"scrollback":500,"scrollback_bytes":8388608}"#).unwrap();
        assert_eq!((prefs.scrollback, prefs.scrollback_bytes), (500, 8 << 20));
        let d: TermPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(d.scrollback_bytes, 64 << 20);
    }
}

#[cfg(all(test, unix))]
mod stream_tests {
    use super::*;
    use crate::test_hostd::real_hostd;

    // #1573, a terminal that froze while its agent worked: hostd closes a view that took nothing for
    // 2 s, and the terminal never asked again, so no later output or echo reached the screen.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_view_hostd_cut_for_not_reading_is_attached_again_and_shows_what_came_since() {
        let (tmp, c) = real_hostd().await;
        let dir = tmp.path().join("hostd");
        let printed = tmp.path().join("printed");
        let script = format!(
            "sleep 0.3; yes 0123456789012345678901234567890123456789 | head -c 6000000; touch {}; sleep 3; echo still-$((40+2)); sleep 30",
            printed.display()
        );
        let pty = c
            .call(
                "pty_create",
                json!({"cwd": tmp.path(), "argv": ["sh", "-c", script], "cols": 60, "rows": 10}),
            )
            .await
            .unwrap()["pty"]
            .as_str()
            .unwrap()
            .to_string();
        let raw = atlas_host::client::attach_raw(&dir, &pty, true)
            .await
            .unwrap();
        // Nothing reads the stream until the program has printed past it: hostd gave the view up.
        tokio::time::timeout(Duration::from_secs(60), async {
            while !printed.exists() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the program never finished printing: hostd held it for the stuck view");
        let sh = Shared::for_test(60, 10);
        let reader = spawn_reader(sh.clone(), dir, pty.clone(), raw);
        let seen = tokio::time::timeout(Duration::from_secs(20), async {
            while !sh.vt.text().contains("still-42") {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        reader.abort();
        c.call("pty_kill", json!({"pty": pty})).await.unwrap();
        assert!(seen.is_ok(), "the screen stayed where the stream was cut");
    }
}
