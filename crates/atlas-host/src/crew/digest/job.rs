//! The digest job: a ticker that, for each enabled digest of `digests/config.json`, makes the report of the period that
//! ended and hands its text to `notify` as `Report{category: digest}`. No agent turn, no model, no slot.
//!
//! For each digest, every [`EVERY`]:
//!
//! 1. its clock (`state.json`, the end of its last period) and its cron say whether a period ended
//!    (`schedule::due_cron`): after downtime that is one period, the newest, and its window starts where the last one
//!    ended, cut to [`MAX_WINDOW_S`] (`capped`);
//! 2. the period is claimed (`digest:<id>:<until>`, `claims.jsonl`): a restart or a second tick never makes it twice;
//! 3. the report is made ([`super::report`]), written to `history.jsonl` and, unless nothing happened in the window and
//!    nothing needs a person, told through `notify` (quiet hours, channels and dedupe are the notification policy's).
//!
//! A crash between the claim and the message loses the message and never repeats it; the report is in the history.

use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::json;

use super::config::{Entry, Files, Read};
use super::value::Window;
use crate::crew::claims::Claims;
use crate::crew::notify;
use crate::crew::schedule;
use crate::server::Hub;

/// How often the ticker looks.
const EVERY: Duration = Duration::from_secs(30);
/// The longest window a digest covers: downtime longer than this loses the oldest part of the window, and the digest says so.
pub(crate) const MAX_WINDOW_S: u64 = 7 * 24 * 3600;

/// Run [`tick`] until hostd stops.
pub(crate) fn start(hub: Weak<Hub>) {
    tokio::spawn(async move {
        let mut tick_at = tokio::time::interval(EVERY);
        tick_at.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick_at.tick().await;
            let Some(h) = hub.upgrade() else { return };
            tick(&h, notify::now());
        }
    });
}

/// Start the work of every digest whose period ended by `now`. Returns at once; each digest is made on its own task.
pub(crate) fn tick(hub: &Arc<Hub>, now: u64) {
    let files = Files::at(&hub.dir);
    let Read::Ok(config) = files.read() else {
        return;
    };
    let mut state = files.state();
    let before = state.clone();
    for e in config.digests.iter().filter(|e| e.enabled) {
        let Some(&last) = state.get(&e.id) else {
            // Enabled by a hand edit, not by `crew_digest_set`: it begins now.
            state.insert(e.id.clone(), now);
            continue;
        };
        let Ok(cron) = schedule::parse_cron(&e.cron) else {
            continue;
        };
        let Some(&until) = schedule::due_cron(&cron, Some(last), e.tz.as_deref(), now).first()
        else {
            continue;
        };
        state.insert(e.id.clone(), until);
        match Claims::at(files.claims()).claim(&format!("digest:{}:{until}", e.id)) {
            Ok(true) => {}
            // Made before: the clock was behind the claim.
            Ok(false) => continue,
            Err(err) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: digest {}: cannot claim its period: {err}",
                    e.id
                );
                state.insert(e.id.clone(), last);
                continue;
            }
        }
        let capped = until - last > MAX_WINDOW_S;
        let window = Window {
            from: if capped { until - MAX_WINDOW_S } else { last },
            until,
            tz: e.tz.clone(),
            capped,
        };
        let (hub, e, lookup) = (hub.clone(), e.clone(), config.lookup);
        tokio::spawn(async move { make(&hub, &e, window, lookup).await });
    }
    if state != before
        && let Err(err) = files.write_state(&state)
    {
        // i18n-ignore: log
        eprintln!("atlas crew: digests: cannot write state.json: {err}");
    }
}

/// Make, record and tell the digest `e` for `window`.
async fn make(hub: &Hub, e: &Entry, window: Window, lookup: bool) {
    let until = window.until;
    let report = match super::report(hub, &e.scope, window, lookup).await {
        Ok(r) => r,
        Err(refused) => {
            // The group or crewmate it was about is gone: nothing to say, and the history says why.
            let files = Files::at(&hub.dir);
            let _ = files.record(&json!({
                "id": e.id, "until": until, "sent": false,
                "reason": match refused { super::scope::Refused::Unsupported => "unsupported_scope", super::scope::Refused::NotFound => "scope_not_found" },
            }));
            return;
        }
    };
    let nothing = report.tasks.counts.total() == 0
        && report.needs_you.now.as_ref().is_none_or(|n| n.count == 0);
    let line = if nothing {
        json!({"id": e.id, "until": until, "sent": false, "reason": "nothing", "report": report})
    } else {
        json!({"id": e.id, "until": until, "sent": true, "report": report})
    };
    if let Err(err) = Files::at(&hub.dir).record(&line) {
        // i18n-ignore: log
        eprintln!("atlas crew: digest {}: cannot record it: {err}", e.id);
    }
    if nothing {
        return;
    }
    let name = e.name.as_deref().unwrap_or(&e.id);
    let title = super::text::render(hub.crew.telegram.lang(), name, &report);
    notify::notify(hub, notify::Report::digest(&e.id, until, title));
}
