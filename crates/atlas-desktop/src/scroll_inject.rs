//! `term_scroll_inject`: the input side of `scripts/scroll-bench.ts`. Builds real scroll `NSEvent`s (phases,
//! momentum, precise or line deltas) and hands each to the app the way AppKit would: first the window's scroll
//! monitor, then, when nothing took it, the webview's `scrollWheel:`. Never OS input, never the user's app: agent
//! instances only.

use crate::term::probe::Samples;

/// One event of a trace (`lib/shell/trace.ts` `ScrollSample`): `x`,`y` in window points from the top left.
#[derive(serde::Deserialize, Clone, Copy, Debug)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct Event {
    t: f64,
    phase: crate::swipe_engine::Phase,
    momentum: crate::swipe_engine::Momentum,
    dx: f64,
    dy: f64,
    precise: bool,
    x: f64,
    y: f64,
}

#[derive(serde::Serialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct Recorded {
    /// When each event was delivered, in the order given, ms since the start.
    pub injected: Vec<f64>,
    #[serde(flatten)]
    pub samples: Samples,
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn term_scroll_inject(
    app: tauri::AppHandle,
    events: Vec<Event>,
) -> Result<Recorded, String> {
    if crate::agent_mode::Mode::current() != crate::agent_mode::Mode::Agent {
        return Err("term_scroll_inject works only in an agent instance".into());
    }
    let t0 = crate::term::probe::arm();
    let injected = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    for e in events {
        let at = t0 + std::time::Duration::from_secs_f64(e.t.max(0.0) / 1000.0);
        tokio::time::sleep_until(at.into()).await;
        mac::deliver(&app, e, t0, injected.clone())?;
    }
    // Let the last events reach the terminal and be drawn.
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let injected = injected.lock().clone();
    Ok(Recorded {
        injected,
        samples: crate::term::probe::take(),
    })
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub async fn term_scroll_inject(events: Vec<Event>) -> Result<Recorded, String> {
    let _ = events;
    Err("term_scroll_inject is macOS only".into())
}

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::Arc;
    use std::time::Instant;

    use objc2::{MainThreadMarker, msg_send, runtime::AnyObject};
    use objc2_app_kit::{NSEvent, NSScreen};
    use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
    use objc2_foundation::NSPoint;
    use parking_lot::Mutex;
    use tauri::Manager;

    use super::Event;
    use crate::swipe_engine::{Momentum, Phase};

    fn event_of(e: Event, content_h: f64, screen_h: f64) -> Option<objc2::rc::Retained<NSEvent>> {
        let unit = if e.precise {
            CGScrollEventUnit::Pixel
        } else {
            CGScrollEventUnit::Line
        };
        let cg = CGEvent::new_scroll_wheel_event2(None, unit, 2, 0, 0, 0)?;
        let cg = Some(&*cg);
        let int = |f: CGEventField, v: i64| CGEvent::set_integer_value_field(cg, f, v);
        let double = |f: CGEventField, v: f64| CGEvent::set_double_value_field(cg, f, v);
        int(
            CGEventField::ScrollWheelEventIsContinuous,
            i64::from(e.precise),
        );
        int(
            CGEventField::ScrollWheelEventScrollPhase,
            match e.phase {
                Phase::None => 0,
                Phase::Began => 1,
                Phase::Changed => 2,
                Phase::Ended => 4,
                Phase::Cancelled => 8,
                Phase::MayBegin => 128,
            },
        );
        int(
            CGEventField::ScrollWheelEventMomentumPhase,
            match e.momentum {
                Momentum::None => 0,
                Momentum::Began => 1,
                Momentum::Changed => 2,
                Momentum::Ended => 3,
            },
        );
        // `scrollingDelta*` reads the point delta of a continuous event and the fixed-point lines of a wheel.
        for (value, line, point, fixed) in [
            (
                e.dy,
                CGEventField::ScrollWheelEventDeltaAxis1,
                CGEventField::ScrollWheelEventPointDeltaAxis1,
                CGEventField::ScrollWheelEventFixedPtDeltaAxis1,
            ),
            (
                e.dx,
                CGEventField::ScrollWheelEventDeltaAxis2,
                CGEventField::ScrollWheelEventPointDeltaAxis2,
                CGEventField::ScrollWheelEventFixedPtDeltaAxis2,
            ),
        ] {
            if e.precise {
                int(line, (value / 10.0).round() as i64);
                double(fixed, value / 10.0);
                int(point, value.round() as i64);
            } else {
                let whole = if value == 0.0 {
                    0.0
                } else {
                    value.signum() * value.abs().ceil()
                };
                int(line, whole as i64);
                double(fixed, value);
                int(point, (value * 10.0).round() as i64);
            }
        }
        // A windowless event's `locationInWindow` is its screen position, bottom-left origin: put the window point
        // there, so the webview (which converts from window coordinates) sees it where the trace says.
        CGEvent::set_location(cg, NSPoint::new(e.x, screen_h - (content_h - e.y)));
        NSEvent::eventWithCGEvent(cg?)
    }

    pub(super) fn deliver(
        app: &tauri::AppHandle,
        e: Event,
        t0: Instant,
        injected: Arc<Mutex<Vec<f64>>>,
    ) -> Result<(), String> {
        let web = app.get_webview("main").ok_or("no main webview")?;
        let app = app.clone();
        web.with_webview(move |pw| {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let Some(win) = app.get_window("main").and_then(|w| w.ns_window().ok()) else {
                return;
            };
            // SAFETY: Tauri's live main NSWindow, on the main thread.
            let win = unsafe { &*(win as *const objc2_app_kit::NSWindow) };
            let Some(content) = win.contentView() else {
                return;
            };
            let screens = NSScreen::screens(mtm);
            let Some(screen) = screens.iter().next() else {
                return;
            };
            let Some(ev) = event_of(e, content.bounds().size.height, screen.frame().size.height)
            else {
                return;
            };
            injected.lock().push(t0.elapsed().as_secs_f64() * 1000.0);
            let sample = crate::swipe_mac::sample_of(&ev, (e.x, e.y));
            if !crate::swipe_mac::on_sample(&app, &sample) {
                let view = pw.inner().cast::<AnyObject>();
                // SAFETY: `inner()` is the live WKWebView*; `scrollWheel:` takes the event, on the main thread.
                unsafe {
                    let _: () = msg_send![view, scrollWheel: &*ev];
                }
            }
        })
        .map_err(|e| e.to_string())
    }
}
