//! The scroll probe of `scripts/scroll-bench.ts`: while armed (agent instances only) it notes when each wheel event
//! reached the terminal and, for every presented frame, when and where the viewport was. Off, it is one atomic load.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use parking_lot::Mutex;

/// Times are ms since the probe was armed.
#[derive(serde::Serialize, Default, Debug)]
pub struct Samples {
    /// Wheel events that reached the terminal.
    pub wheel: Vec<f64>,
    /// Presented frames: (time, top line of the viewport in rows from the start of history, fractional).
    pub frames: Vec<(f64, f64)>,
}

static ARMED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<(Instant, Samples)>> = Mutex::new(None);

/// Start a new recording; returns the instant its times count from.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn arm() -> Instant {
    let t0 = Instant::now();
    *STATE.lock() = Some((t0, Samples::default()));
    ARMED.store(true, Ordering::Release);
    t0
}

/// Stop and take what was recorded.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn take() -> Samples {
    ARMED.store(false, Ordering::Release);
    STATE.lock().take().map(|(_, s)| s).unwrap_or_default()
}

fn record(f: impl FnOnce(f64, &mut Samples)) {
    if ARMED.load(Ordering::Acquire)
        && let Some((t0, s)) = STATE.lock().as_mut()
    {
        f(t0.elapsed().as_secs_f64() * 1000.0, s);
    }
}

pub(super) fn wheel() {
    record(|t, s| s.wheel.push(t));
}

pub(super) fn frame(top: f64) {
    record(|t, s| s.frames.push((t, top)));
}
