//! The one way the app ends: `AppHandle::exit` is disallowed everywhere else (`clippy.toml`).

use tauri::AppHandle;

/// Say that the app ends on purpose, then exit with `code`.
#[allow(
    clippy::disallowed_methods,
    reason = "the one place that may end the app: it says so in the run marker first"
)]
pub fn exit(app: &AppHandle, code: i32) {
    crate::run_marker::finish();
    app.exit(code);
}
