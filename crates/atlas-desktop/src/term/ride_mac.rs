//! Draws the poses of [`super::ride`] on the terminals' layers. Main thread.

use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;
use tauri::AppHandle;

use super::ride::{RELEASE_MS, Ride, Rides};
use super::{TERMS, mac};

static RIDES: LazyLock<Mutex<Rides>> = LazyLock::new(Default::default);

/// Put `tab`'s view where its ride says: on its slot when it has none.
pub(super) fn apply(tab: &str, view: usize) {
    mac::set_pose(view, RIDES.lock().pose(tab, mac::frame_x(view)));
}

pub(super) fn placed(tab: &str, ride: Option<Ride>) {
    RIDES.lock().placed(tab, ride);
}

fn move_all(tabs: &[String]) {
    for tab in tabs {
        let view = TERMS.lock().get(tab).map(|t| t.shared.view());
        if let Some(view) = view {
            apply(tab, view);
        }
    }
}

/// The amount the page painted (`term_ride_drawn`). Main thread.
pub(super) fn drawn(zone: &str, id: Option<&str>, seq: u64, amount: f64) {
    let tabs = RIDES.lock().drawn(zone, id, seq, amount);
    move_all(&tabs);
}

/// A frame of the swipe engine (`swipe_mac.rs`), before the page hears of it.
pub(crate) fn frame(app: &AppHandle, zone: &str, id: Option<&str>, seq: u64, rest: bool) {
    RIDES.lock().frame(zone, id, seq, rest);
    if !rest {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(RELEASE_MS)).await;
        let _ = app.run_on_main_thread(move || {
            let tabs = RIDES.lock().expire(seq);
            move_all(&tabs);
        });
    });
}
