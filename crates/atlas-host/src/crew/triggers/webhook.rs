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

use crate::crew::attachments;
use crate::crew::github::app::webhook::{DeliveryLog, WEBHOOK_DELIVERIES_FILE, valid_delivery_id};
use crate::crew::spawn::layout;
use crate::crew::store::{CrewStore, Trigger, TriggerKind, constant_time_eq};
use crate::server::Hub;

/// Ids remembered per crewmate, and the size past which the file is cut back (as for GitHub's).
const KEEP_IDS: usize = 1000;
const IDS_MAX_BYTES: u64 = 128 * 1024;
/// Folder of a crewmate's whole bodies, one file per task.
const BODIES_DIR: &str = "webhook-bodies";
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

/// `<crewmate dir>/webhook-bodies/<task id>`: hostd's copy of the whole body of the task a webhook started.
fn body_path(store: &CrewStore, crewmate_id: &str, task_id: &str) -> std::path::PathBuf {
    store
        .crewmate_dir(crewmate_id)
        .join(BODIES_DIR)
        // tree-access: task_id is the id hostd just gave the task (`paths::new_id`), never the sender's
        .join(task_id)
}

/// Where the agent finds the body, relative to its work dir (under the folder of the task's attachments, which is
/// kept out of git): the path the prompt names and [`stage_body`] writes.
pub(crate) fn body_rel(task_id: &str) -> String {
    format!("{}/{task_id}/webhook-body.txt", attachments::WORK_SUBDIR)
}

/// Keep the whole `body` of task `task_id` (0600), and drop the oldest copies past [`KEEP_BODIES`]. The agent may run
/// as another user and cannot enter the crew home: [`stage_body`] copies it where the agent works.
pub(crate) fn save_body(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    body: &str,
) -> Result<(), String> {
    let path = body_path(store, crewmate_id, task_id);
    crate::paths::write_private(&path, body.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let Some(dir) = path.parent() else {
        return Ok(());
    };
    // tree-access: hostd's own folder of the crewmate, never its working tree
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        // tree-access: hostd's own folder of the crewmate, never its working tree
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(KEEP_BODIES);
    for (_, old) in files.into_iter().take(extra) {
        if old != path {
            // tree-access: hostd's own folder of the crewmate, never its working tree
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(())
}

/// Forget the body of a task that was never stored.
pub(crate) fn discard_body(store: &CrewStore, crewmate_id: &str, task_id: &str) {
    // tree-access: hostd's own folder of the crewmate, never its working tree
    let _ = std::fs::remove_file(body_path(store, crewmate_id, task_id));
}

/// Copy the task's body (if it has one) into `work_dir` for the agent, never following a link in its tree, and keep it
/// out of git like the task's images. Rewritten at every start, so a task resumed after a restart still has it. A copy
/// that is gone is named in hostd's log: the task still runs.
pub(crate) fn stage_body(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    work_dir: &std::path::Path,
) {
    let src = body_path(store, crewmate_id, task_id);
    // tree-access: hostd-owned (the crew store), never a crewmate's tree
    let Ok(mut f) = std::fs::File::open(&src) else {
        return;
    };
    match layout::write_beneath(work_dir, &body_rel(task_id), &mut f) {
        Ok(()) => attachments::keep_out_of_git(work_dir),
        // i18n-ignore: log
        Err(e) => eprintln!("atlas crew: webhook body of task {task_id} not staged: {e}"),
    }
}

/// Handle a webhook POST for `crewmate_id` / `token`; `delivery` is `X-Atlas-Delivery` or `Idempotency-Key`.
/// Returns the status line and the reply body.
///
/// The first 200 characters of the body are the `{{event}}` summary, handed over as untrusted text (quoted, behind a
/// fixed preamble); a longer body is also written whole to a file in the agent's work dir that the prompt names. The task runs as `ask` unless the
/// trigger has `allow_auto`. Order: unknown crewmate `404`, wrong token `403`, bad delivery id `400`, held (crew,
/// group or crewmate paused, crewmate archived) `503` (before the id is claimed, so the retry is not taken for a replay), id unwritable `500`, replay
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
    // Held (the server, a paused or an archived crewmate): the caller is told nothing started, before the id is
    // claimed, so the sender's retry is not taken for a replay.
    if hub.crew.may_start(crewmate_id).is_err() {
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
    let (prompt_template, trigger_id) = (trigger.prompt.clone(), trigger.id.clone());
    super::fire(
        hub,
        crewmate_id,
        &trigger_id,
        &prompt_template,
        super::Event::Stranger {
            source: "a webhook request body",
            text: &event,
            whole: long.then_some(body),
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
