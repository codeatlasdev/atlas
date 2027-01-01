//! `atlas chat models`: what each engine says it has, and what the person set up for it.

use std::path::PathBuf;
use std::time::Duration;

use atlas_i18n::t;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

use super::fail::Fail;
use super::{Host, absolute, out, print, str_of};

/// hostd answers from its cache at once and pushes each engine's own answer: wait for the ones still to come.
pub(super) async fn models(
    host: &Host,
    refresh: bool,
    cwd: Option<PathBuf>,
    wait: u64,
    json: bool,
) -> Result<(), Fail> {
    // Listening before asking, so no answer is missed.
    let mut pushed = host.client.events();
    let asked = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let cwd = cwd.map(|c| if host.there { c } else { absolute(&c) });
    let mut v = host
        .call("chat_models", json!({"refresh": refresh, "cwd": cwd}))
        .await?;
    let mut pending: Vec<String> = v["engines"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, e)| {
            e["status"] == "loading"
                || cwd.is_some() && e["refreshing"] == true
                // Asked again: what was answered before this call is the old list.
                || refresh
                    && e["status"] != "missing"
                    && e["fetched_ms"].as_u64().is_some_and(|at| at < asked)
        })
        .map(|(agent, _)| agent.clone())
        .collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
    while !pending.is_empty() {
        match tokio::time::timeout_at(deadline, pushed.recv()).await {
            // An answer for no folder is not the one waited for; a folder that is not trusted has no other.
            Ok(Ok(line))
                if line["ev"] == "chat_models"
                    && (cwd.is_none()
                        || line["cwd"] == json!(cwd)
                        || v["engines"][str_of(&line, "agent")]["untrusted"] == true) =>
            {
                let agent = str_of(&line, "agent");
                if let Some(at) = pending.iter().position(|p| p == agent) {
                    pending.remove(at);
                    let mut engine = line["engine"].clone();
                    if engine["capabilities"].is_null() {
                        engine["capabilities"] = v["engines"][agent]["capabilities"].take();
                    }
                    v["engines"][agent] = engine;
                }
            }
            Ok(Ok(line)) if line["ev"] == "disconnected" => break,
            Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
            Ok(Err(RecvError::Closed)) | Err(_) => break,
        }
    }
    v["unanswered"] = json!(pending);
    print(json, &v, |v| {
        for (agent, e) in v["engines"].as_object().into_iter().flatten() {
            out(&format!("{agent}  {}", str_of(e, "status")));
            let runs = e["default"]["model"].as_str();
            for m in e["models"].as_array().into_iter().flatten() {
                let own =
                    [m["id"].as_str(), m["resolved"].as_str()].contains(&runs) && runs.is_some();
                let mark = if own { "*" } else { " " };
                out(&format!(
                    "{mark} {}  {}",
                    str_of(m, "id"),
                    str_of(m, "label")
                ));
            }
        }
        for agent in v["unanswered"].as_array().into_iter().flatten() {
            out(&t!(
                "cmd_chat_unanswered",
                agent = agent.as_str().unwrap_or_default(),
                seconds = wait.to_string()
            ));
        }
    });
    Ok(())
}
