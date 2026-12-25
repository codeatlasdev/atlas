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

/// A frame of the swipe engine (`swipe_mac.rs`), before the page hears of it.
pub(crate) fn frame(
    app: &AppHandle,
    zone: &str,
    id: Option<&str>,
    seq: u64,
    amount: f64,
    rest: bool,
) {
    let tabs = RIDES.lock().frame(zone, id, seq, amount, rest);
    move_all(&tabs);
    if !rest {
        return;
    }
    let (app, zone, id) = (app.clone(), zone.to_string(), id.map(String::from));
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(RELEASE_MS)).await;
        let _ = app.run_on_main_thread(move || {
            let tabs = RIDES.lock().expire(&zone, id.as_deref(), seq);
            move_all(&tabs);
        });
    });
}
