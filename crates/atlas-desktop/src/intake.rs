//! The private report and the usage signal, for the page. The work is `atlas_core::{report, usage}`, the same code
//! `atlas report` and `atlas telemetry` run, so the app and the CLI cannot send different things.

use std::time::Duration;

use atlas_core::outbound::{Outbound, Refusal, now};
use atlas_core::report::{self, Draft, Outcome, Report};
use atlas_core::usage;
use serde_json::{Value, json};

/// Send the week's signal at startup and keep checking while the app stays open. Does nothing while the signal is off.
pub fn start() {
    std::thread::spawn(|| {
        loop {
            usage::send_if_due(&atlas_host::paths::base(), &Outbound::current(), now());
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

/// Whether this build can send: the page offers nothing otherwise.
#[tauri::command]
pub fn report_available() -> bool {
    Outbound::current().available()
}

/// Exactly what [`report_send`] would send for this draft.
#[tauri::command]
pub async fn report_preview(draft: Draft) -> Result<Report, String> {
    blocking(move || report::build(&draft)).await
}

#[tauri::command]
pub async fn report_send(draft: Draft) -> Result<Value, String> {
    blocking(move || {
        let report = report::build(&draft)?;
        let outcome = report::send(
            &atlas_host::paths::base(),
            &Outbound::current(),
            &report,
            now(),
        )
        .map_err(|e| e.to_string())?;
        Ok(match outcome {
            Outcome::Sent { number } => json!({ "status": "sent", "number": number }),
            Outcome::Already { number } => json!({ "status": "already_sent", "number": number }),
            Outcome::NotSent { why, saved } => json!({
                "status": "not_sent",
                "reason": why.code(),
                "httpStatus": match why { Refusal::Refused(s) => Some(s), _ => None },
                "file": saved,
            }),
        })
    })
    .await
}

/// Whether to offer the usage signal now; true at most once ever.
#[tauri::command]
pub async fn usage_ask() -> Result<bool, String> {
    blocking(|| {
        Ok(usage::take_ask(
            &atlas_host::paths::base(),
            &Outbound::current(),
            now(),
        ))
    })
    .await
}

/// The switch, whether this build can send, and exactly what would be sent.
#[tauri::command]
pub async fn usage_status() -> Result<Value, String> {
    blocking(|| {
        let home = atlas_host::paths::base();
        let state = usage::load(&home);
        Ok(json!({
            "enabled": state.enabled,
            "available": Outbound::current().available(),
            "deletionPending": state.pending_delete.is_some(),
            // Text, not a value: the page shows the fields in the order they are sent in.
            "message": serde_json::to_string_pretty(&usage::signal(&home, &state))
                .map_err(|e| e.to_string())?,
        }))
    })
    .await
}

#[tauri::command]
pub async fn usage_set(on: bool) -> Result<Value, String> {
    blocking(move || {
        let home = atlas_host::paths::base();
        let out = Outbound::current();
        let pending = usage::set(&home, &out, on)
            .map_err(|e| e.to_string())?
            .is_err();
        if on {
            usage::send_if_due(&home, &out, now());
        }
        Ok(json!({ "deletionPending": pending }))
    })
    .await
}
