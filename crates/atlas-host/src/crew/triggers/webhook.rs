//! Webhook trigger: route matching and token-validated task enqueue.
//!
//! The hook server calls `parse_webhook_path` to identify `(crewmate_id, token)`,
//! then `handle` to validate the token against the crewmate's triggers and fire.
//!
//! Route: `POST /crew/<crewmate_id>/hook/<token>`, and `POST /bots/<crewmate_id>/hook/<token>`: the
//! URL webhooks were configured with before the Bot -> Crew rename. Those URLs live in other
//! services (GitHub, CI), so the old one keeps working; only webhooks use it.
//! Body (≤ 1 MiB, text or JSON): the first 200 characters are the `{{event}}` summary; a longer body is also
//! written whole to a file in the crewmate's folder, which the prompt names.
//! `X-Atlas-Delivery` (or `Idempotency-Key`) makes a retry harmless: the id is claimed on disk, a replay is
//! answered `200 {"duplicate":true}` and fires nothing.

use std::sync::Arc;

use crate::crew::github::app::webhook::{DeliveryLog, WEBHOOK_DELIVERIES_FILE, valid_delivery_id};
use crate::crew::store::{Trigger, TriggerKind, constant_time_eq};
use crate::server::Hub;

/// Ids remembered per crewmate, and the size past which the file is cut back (as for GitHub's).
const KEEP_IDS: usize = 1000;
const IDS_MAX_BYTES: u64 = 128 * 1024;
/// Whole bodies kept per crewmate (the newest); older files are removed as new ones are written.
const KEEP_BODIES: usize = 50;
/// Characters of the body that sit in the prompt.
const SUMMARY_CHARS: usize = 200;

/// The prefix of webhook URLs issued before the rename (see the module docs).
pub(crate) const LEGACY_PREFIX: &str = "/bots/";

/// Extract `(crewmate_id, token)` from `/crew/<crewmate_id>/hook/<token>` (or the legacy
/// `/bots/…`). Returns `None` for any malformed path.
pub(crate) fn parse_webhook_path(path: &str) -> Option<(String, String)> {
    let rest = path
        .strip_prefix("/crew/")
        .or_else(|| path.strip_prefix(LEGACY_PREFIX))?;
    let slash = rest.find('/').filter(|&i| i > 0)?;
    let (crewmate_id, after) = rest.split_at(slash);
    let token = after.strip_prefix("/hook/")?;
    if token.is_empty() || token.contains('/') {
        return None;
    }
    Some((crewmate_id.to_string(), token.to_string()))
}

/// The enabled webhook trigger whose token is `token`. Every trigger's token is compared (constant time, no early
/// exit), so the time does not tell a caller how much of a token, or which trigger, it hit.
fn matching_trigger<'a>(triggers: &'a [Trigger], token: &str) -> Option<&'a Trigger> {
    let mut found = None;
    for t in triggers {
        if let TriggerKind::Webhook { token: tk, .. } = &t.kind {
            let same = constant_time_eq(tk.as_bytes(), token.as_bytes());
            if same && t.enabled && found.is_none() {
                found = Some(t);
            }
        }
    }
    found
}

/// The crewmate's delivery log, opened on first use and shared by every request after (one lock around the claim).
fn delivery_log(hub: &Hub, crewmate_id: &str) -> std::sync::Arc<DeliveryLog> {
    hub.crew
        .webhook_deliveries
        .lock()
        .entry(crewmate_id.to_string())
        .or_insert_with(|| {
            std::sync::Arc::new(DeliveryLog::open_file(
                hub.crew
                    .store
                    .crewmate_dir(crewmate_id)
                    .join(WEBHOOK_DELIVERIES_FILE),
                KEEP_IDS,
                IDS_MAX_BYTES,
            ))
        })
        .clone()
}

/// Write the whole `body` to a new file in the crewmate's folder and drop the oldest past [`KEEP_BODIES`].
fn write_body(hub: &Hub, crewmate_id: &str, body: &str) -> Result<std::path::PathBuf, String> {
    let dir = hub
        .crew
        .store
        .crewmate_dir(crewmate_id)
        .join("webhook-bodies");
    // tree-access: hostd's own folder of the crewmate, never its working tree
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Seconds, zero-padded: names sort oldest first (the random tail keeps two in one second apart).
    let name = format!(
        "{:012}-{}.txt",
        crate::crew::now_s(),
        crate::paths::random_hex(4).map_err(|e| e.to_string())?
    );
    let path = dir.join(name);
    crate::paths::write_private(&path, body.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // tree-access: hostd's own folder of the crewmate, never its working tree
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        let extra = files.len().saturating_sub(KEEP_BODIES);
        for old in files.into_iter().take(extra) {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(path)
}

/// Handle a webhook POST for `crewmate_id` / `token`; `delivery` is `X-Atlas-Delivery` or `Idempotency-Key`.
/// Returns the status line and the reply body.
///
/// The first 200 characters of the body are the `{{event}}` summary, handed over as untrusted text (quoted, behind a
/// fixed preamble); a longer body is also written whole to a file the prompt names. The task runs as `ask` unless the
/// trigger has `allow_auto`. Order: unknown crewmate `404`, wrong token `403`, bad delivery id `400`, paused crew
/// `503` (before the id is claimed, so the retry is not taken for a replay), id unwritable `500`, replay
/// `200 {"duplicate":true}` (audited, crew-wide, as `webhook_duplicate`), otherwise `204`.
pub(crate) fn handle(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    token: &str,
    delivery: Option<&str>,
    body: &str,
) -> (&'static str, String) {
    let Ok(crewmate) = hub.crew.store.load_crewmate(crewmate_id) else {
        return ("404 Not Found", String::new());
    };
    let Some(trigger) = matching_trigger(&crewmate.triggers, token) else {
        return ("403 Forbidden", String::new());
    };
    if delivery.is_some_and(|d| !valid_delivery_id(d)) {
        return ("400 Bad Request", String::new());
    }
    if hub.crew.is_paused() {
        return ("503 Service Unavailable", String::new());
    }
    if let Some(id) = delivery {
        match delivery_log(hub, crewmate_id).claim(id) {
            Ok(true) => {}
            Ok(false) => {
                hub.crew.audit.record(
                    None,
                    "webhook_duplicate",
                    serde_json::json!({"crewmate": crewmate_id, "trigger": trigger.id, "delivery": id}),
                );
                return ("200 OK", r#"{"duplicate":true}"#.to_string());
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: crewmate {crewmate_id}: webhook delivery {id}: {e}");
                return ("500 Internal Server Error", String::new());
            }
        }
    }
    // Trim body to a reasonable summary length (by characters: a byte cut can split a letter).
    let trimmed = body.trim();
    let long = trimmed.chars().count() > SUMMARY_CHARS;
    let event: String = if long {
        format!(
            "{}…",
            trimmed
                .chars()
                .take(SUMMARY_CHARS)
                .collect::<String>()
                .trim_end()
        )
    } else {
        trimmed.to_string()
    };
    let body_file = if long {
        match write_body(hub, crewmate_id, body) {
            Ok(p) => Some(p),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: crewmate {crewmate_id}: webhook body not kept: {e}");
                None
            }
        }
    } else {
        None
    };
    let (prompt_template, trigger_id) = (trigger.prompt.clone(), trigger.id.clone());
    super::fire(
        hub,
        crewmate_id,
        &trigger_id,
        &prompt_template,
        super::Event::Stranger {
            source: "a webhook request body",
            text: &event,
            body_file: body_file.as_deref(),
        },
    );
    ("204 No Content", String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webhook(id: &str, token: &str, enabled: bool) -> Trigger {
        Trigger {
            id: id.into(),
            kind: TriggerKind::Webhook {
                token: token.into(),
                allow_auto: false,
            },
            enabled,
            prompt: String::new(),
            last_fired: None,
            tz: None,
            next_fire: None,
        }
    }

    // The token is matched across every trigger: the one that equals it, not the first one.
    #[test]
    fn the_matching_enabled_trigger_is_found_among_several() {
        let ts = [
            webhook("a", "token-aaaa", true),
            webhook("b", "token-bbbb", true),
            webhook("c", "token-bbbb", false),
        ];
        assert_eq!(
            matching_trigger(&ts, "token-bbbb").map(|t| &*t.id),
            Some("b")
        );
        assert_eq!(
            matching_trigger(&ts, "token-aaaa").map(|t| &*t.id),
            Some("a")
        );
    }

    #[test]
    fn a_different_a_shorter_a_longer_or_a_disabled_token_matches_nothing() {
        let ts = [
            webhook("a", "token-aaaa", true),
            webhook("d", "token-dddd", false),
        ];
        for t in ["token-aaab", "token-aaa", "token-aaaaa", "", "token-dddd"] {
            assert!(matching_trigger(&ts, t).is_none(), "{t:?}");
        }
    }
}
