//! Testing a custom model gateway from the desktop.

use super::*;

// ─── provider probe ──────────────────────────────────────────────────────────

/// Call `<base_url>/models` from the desktop to test a custom gateway.
///
/// Uses `curl` so no new Rust dep is needed and the request goes from the
/// desktop process, bypassing the webview CSP.  The API key is passed in the
/// Authorization header and never written to stdout, stderr, or argv (we build
/// the header value as a Rust `String` and pass it directly as an arg; it
/// briefly appears in the process arg list on the local Mac, which is
/// acceptable for a desktop-only connection-test command).
///
/// Returns the list of model IDs on success, or an error string describing the
/// HTTP status / connection failure.
#[tauri::command]
pub async fn provider_probe(base_url: String, api_key: String) -> Result<Vec<String>, String> {
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let auth = format!("Authorization: Bearer {api_key}");

    let out = tokio::process::Command::new("curl")
        .no_window()
        .args(["-sf", "-m", "15", "-H", &auth, "-w", "\n%{http_code}", &url])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| {
            t!(
                "native_remote_spawn_failed",
                program = "curl",
                error = e.to_string()
            )
        })?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);

    // curl appends `\n<status_code>` via `-w "\n%{http_code}"`.
    let (body, status_str) = stdout.rsplit_once('\n').unwrap_or(("", stdout.as_ref()));
    let status: u16 = status_str.trim().parse().unwrap_or(0);

    if status == 0 {
        // curl itself failed (DNS, TLS, timeout …).
        let detail = stderr.trim();
        return Err(probe_failure(if detail.is_empty() {
            ProbeFailure::Unreachable(&url)
        } else {
            ProbeFailure::Connection(detail)
        }));
    }
    if status == 401 || status == 403 {
        return Err(probe_failure(ProbeFailure::KeyRefused(status)));
    }
    if status != 200 {
        return Err(probe_failure(ProbeFailure::Status(status)));
    }

    // Parse model list.  Supports the OpenAI { data: [{id}] } shape and the
    // Anthropic { models: [{id}] } shape.
    let val: serde_json::Value =
        serde_json::from_str(body.trim()).map_err(|_| probe_failure(ProbeFailure::NotJson))?;

    let ids: Vec<String> = if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|m| m.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    } else if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|m| m.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    } else {
        vec![]
    };

    Ok(ids)
}

/// Why a gateway test failed, before it is worded.
pub(super) enum ProbeFailure<'a> {
    /// curl failed without a message.
    Unreachable(&'a str),
    /// curl failed with one (DNS, TLS, timeout), kept as it is.
    Connection(&'a str),
    /// 401 or 403.
    KeyRefused(u16),
    /// Any other status than 200.
    Status(u16),
    NotJson,
}

fn probe_failure(f: ProbeFailure<'_>) -> String {
    probe_failure_in(atlas_i18n::lang(), f)
}

pub(super) fn probe_failure_in(lang: &str, f: ProbeFailure<'_>) -> String {
    match f {
        ProbeFailure::Unreachable(url) => t_in!(lang, "native_crew_probe_unreachable", url = url),
        ProbeFailure::Connection(detail) => {
            t_in!(lang, "native_crew_probe_connection", detail = detail)
        }
        ProbeFailure::KeyRefused(status) => {
            t_in!(
                lang,
                "native_crew_probe_key_refused",
                status = u32::from(status)
            )
        }
        ProbeFailure::Status(status) => {
            t_in!(lang, "native_crew_probe_status", status = u32::from(status))
        }
        ProbeFailure::NotJson => t_in!(lang, "native_crew_probe_not_json"),
    }
}
