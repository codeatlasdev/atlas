//! GitHub event polling for `Github` triggers.
//!
//! Polls the repo's events every 2 minutes through the crew's [`GithubApi`] (`gh api`). Deduplicates
//! seen event ids via `<crewmate_dir>/<trigger_id>_seen.jsonl`. What an event means (and whether
//! its author may start a task) is decided in `github_events`; this file only walks the feed.
//! If `gh` is missing or errors, it logs to stderr and tries again next time.
//!
//! Dedupe is durable before it fires: an event is written to the seen file first, and only then
//! becomes a task, so a crash or an unwritable file can lose a fire but never repeat one. A trigger
//! whose seen file cannot be written is left alone for [`BACKOFF`] instead of polled every 2 minutes.
//! A trigger with no seen file yet is new: the feed as it stands is marked seen and fires nothing, so
//! enabling one never answers the ~30 old events the feed still lists.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use super::github_events::{Cfg, ci_passed_open_prs, decide};
use crate::crew::claims::Claims;
use crate::crew::github::GithubApi;
use crate::crew::store::{Crewmate, Trigger, TriggerKind};
use crate::server::Hub;

const POLL_EVERY: Duration = Duration::from_secs(120);

/// How long a trigger whose seen file cannot be written is left alone.
const BACKOFF: Duration = Duration::from_secs(15 * 60);

/// Triggers (`<crewmate>:<trigger>`) not polled until the instant, because their seen file is unwritable.
static HELD: parking_lot::Mutex<Option<HashMap<String, Instant>>> = parking_lot::Mutex::new(None);

fn held(key: &str) -> bool {
    HELD.lock()
        .as_ref()
        .and_then(|m| m.get(key))
        .is_some_and(|until| Instant::now() < *until)
}

fn hold(key: String) {
    HELD.lock()
        .get_or_insert_with(HashMap::new)
        .insert(key, Instant::now() + BACKOFF);
}

/// Test-only: how often the poller runs instead of every 2 minutes.
#[cfg(test)]
pub(crate) static TEST_GITHUB_POLL: parking_lot::Mutex<Option<Duration>> =
    parking_lot::Mutex::new(None);

fn poll_every() -> Duration {
    #[cfg(test)]
    if let Some(d) = *TEST_GITHUB_POLL.lock() {
        return d;
    }
    POLL_EVERY
}

pub(super) async fn run(hub_weak: Weak<Hub>) {
    loop {
        tokio::time::sleep(poll_every()).await;
        let Some(hub) = hub_weak.upgrade() else { break };
        poll_all(&hub).await;
    }
}

async fn poll_all(hub: &Arc<Hub>) {
    let api = hub.crew.github();
    for crewmate in hub.crew.store.list_crewmates() {
        // Held (the server, or this crewmate): not even polled, so nothing is fired and nothing is marked seen
        // behind the user's back.
        if hub.crew.may_start(&crewmate.id).is_err() {
            continue;
        }
        for trigger in crewmate.triggers.iter().filter(|t| t.enabled) {
            if matches!(trigger.kind, TriggerKind::Github { .. }) {
                poll_trigger(hub, api.as_ref(), &crewmate, trigger).await;
            }
        }
    }
}

async fn poll_trigger(hub: &Arc<Hub>, api: &dyn GithubApi, crewmate: &Crewmate, trigger: &Trigger) {
    let TriggerKind::Github { repo, .. } = &trigger.kind else {
        return;
    };
    let key = format!("{}:{}", crewmate.id, trigger.id);
    if held(&key) {
        return;
    }
    let dir = hub.crew.store.crewmate_dir(&crewmate.id);
    let seen = Claims::of_trigger(&hub.crew.store, &crewmate.id, &trigger.id);
    // Marks a trigger whose repo the webhook covers: the poll is off for it, and when it comes back it must not
    // answer what the webhook already did (see `hook_cutoff`).
    let hooked = dir.join(format!("{}_seen.hooked", trigger.id));
    if hub.crew.store.load_crew_settings().public_url.is_some()
        && hub.crew.github_app.webhook_covers(repo).await
    {
        if !hooked.exists()
            && let Err(e) = std::fs::write(&hooked, b"")
        {
            // i18n-ignore: log
            eprintln!(
                "triggers/github: {repo}: cannot mark trigger {} as covered by the webhook: {e}",
                trigger.id
            );
        }
        return;
    }
    let resuming = hooked.exists();
    let is_new = !seen.exists() && !resuming;

    let feed = match api.events(repo).await {
        Ok(f) => f,
        Err(e) => {
            // i18n-ignore: log
            eprintln!("triggers/github: {repo}: {e}");
            return;
        }
    };
    // Who the crew writes as: its own comments never start a task. Unknown = nothing is polled
    // (an event could be our own comment), and it is asked again next time.
    let own_login = match api.login().await {
        Ok(l) => l,
        Err(e) => {
            // i18n-ignore: log
            eprintln!("triggers/github: cannot tell the crew's own GitHub login: {e}");
            return;
        }
    };
    let Some((_, cfg)) = Cfg::for_trigger(crewmate, trigger, own_login) else {
        return;
    };

    // A new trigger starts at the head of the feed: what is already there is history.
    if is_new {
        let ids: Vec<&str> = feed
            .iter()
            .filter_map(|ev| ev["id"].as_str().filter(|s| !s.is_empty()))
            .collect();
        if let Err(e) = seen.take_all(&ids) {
            // i18n-ignore: log
            eprintln!(
                "triggers/github: {repo}: cannot baseline trigger {} of crewmate {}: {e}; not polled for {} min",
                trigger.id,
                crewmate.id,
                BACKOFF.as_secs() / 60
            );
            hold(key);
        }
        // What is already green is history too: claimed now, so only the commits whose checks pass from here on fire.
        if wants_ci_passed(&cfg) {
            poll_ci(hub, api, crewmate, trigger, &cfg, &seen, true).await;
        }
        return;
    }

    // The poll takes over from a webhook that stopped covering the repo: what happened up to the webhook's last
    // good delivery it already handled.
    let cutoff = if resuming {
        hub.crew.github_app.hook_state().last_ok
    } else {
        0
    };
    let mut undecided = false;
    let seen_keys = seen.keys();
    // Oldest first, so tasks start in the order things happened.
    for ev in feed.iter().rev() {
        let Some(id) = ev["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if seen_keys.contains(id) {
            continue;
        }
        let fired = if created_at(ev).is_some_and(|t| t <= cutoff) {
            None
        } else {
            match decide(api, repo, ev, &cfg).await {
                Ok(f) => f,
                // Could not tell who wrote it (or what it says): not decided, so not seen. Asked again.
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!(
                        "triggers/github: {} {id} in {repo} for crewmate {}: {e}; will retry",
                        ev["type"].as_str().unwrap_or("?"),
                        crewmate.id
                    );
                    undecided = true;
                    continue;
                }
            }
        };
        // Seen first, whether it matched or not: a task is only made for an event that cannot come
        // back. A match is claimed by the gate (the event id is its key); an event nothing wanted is recorded here. If
        // the record cannot be written nothing fires, and the trigger rests for a while.
        let recorded = match fired {
            None => seen.take_all(&[id]).map_err(|e| e.to_string()),
            Some(mut fired) => {
                if let Some(origin) = &mut fired.origin {
                    origin.requester = actor_of(ev);
                }
                match super::gate::gate(
                    hub,
                    &crewmate.id,
                    &trigger.id,
                    crate::crew::now_s(),
                    super::gate::Event::github(&fired.event, repo, fired.origin).keyed(id),
                ) {
                    super::gate::Verdict::Failed(e) => Err(e),
                    _ => Ok(()),
                }
            }
        };
        if let Err(e) = recorded {
            // i18n-ignore: log
            eprintln!(
                "triggers/github: {repo}: cannot record event {id} for crewmate {}: {e}; not fired, not polled for {} min",
                crewmate.id,
                BACKOFF.as_secs() / 60
            );
            hold(key);
            return;
        }
    }
    // `ci_passed` is not in the feed: the open PRs' head commits are asked about, a bounded number per poll.
    if wants_ci_passed(&cfg) {
        poll_ci(hub, api, crewmate, trigger, &cfg, &seen, false).await;
    }
    // Back to normal polling once the whole feed was dealt with.
    if resuming && !undecided {
        let _ = std::fs::remove_file(&hooked);
    }
}

/// Whether the trigger asked for `ci_passed`.
fn wants_ci_passed(cfg: &Cfg) -> bool {
    cfg.events.iter().any(|e| e == "ci_passed")
}

/// The poll's `ci_passed` (no GitHub App, so no `check_run` delivery): the head commits of the repo's open PRs whose
/// checks all passed, each claimed in the seen file before it fires, so it fires once however often it is asked. With
/// `baseline` (a trigger's first poll) they are claimed and not fired: a commit that was already green is history.
async fn poll_ci(
    hub: &Arc<Hub>,
    api: &dyn GithubApi,
    crewmate: &Crewmate,
    trigger: &Trigger,
    cfg: &Cfg,
    seen: &Claims,
    baseline: bool,
) {
    let TriggerKind::Github { repo, .. } = &trigger.kind else {
        return;
    };
    let claimed = seen.keys();
    let fired = match ci_passed_open_prs(api, repo, cfg, &|k| claimed.contains(k)).await {
        Ok(f) => f,
        Err(e) => {
            // i18n-ignore: log
            eprintln!("triggers/github: {repo}: open PRs: {e}");
            return;
        }
    };
    for f in fired {
        let Some(claim_key) = f.claim.as_deref() else {
            continue;
        };
        // A baseline claims what is green already and fires nothing; otherwise the gate claims the key.
        let recorded = if baseline {
            seen.claim(claim_key).map(|_| ()).map_err(|e| e.to_string())
        } else {
            match super::gate::gate(
                hub,
                &crewmate.id,
                &trigger.id,
                crate::crew::now_s(),
                super::gate::Event::github(&f.event, repo, f.origin).keyed(claim_key),
            ) {
                super::gate::Verdict::Failed(e) => Err(e),
                _ => Ok(()),
            }
        };
        if let Err(e) = recorded {
            // i18n-ignore: log
            eprintln!(
                "triggers/github: {repo}: cannot record {claim_key} for crewmate {}: {e}; not fired, not polled for {} min",
                crewmate.id,
                BACKOFF.as_secs() / 60
            );
            hold(format!("{}:{}", crewmate.id, trigger.id));
            return;
        }
    }
}

/// Mark a trigger whose repo a webhook delivery covers: the poll must not take its seen file for a new trigger's
/// baseline (it would answer the feed's old events).
pub(super) fn mark_hooked(dir: &std::path::Path, trigger_id: &str) -> std::io::Result<()> {
    let hooked = dir.join(format!("{trigger_id}_seen.hooked"));
    if !hooked.exists() {
        std::fs::write(&hooked, b"")?;
    }
    Ok(())
}

/// When a feed event happened, in unix seconds.
pub(super) fn created_at(ev: &serde_json::Value) -> Option<i64> {
    Some(
        ev["created_at"]
            .as_str()?
            .parse::<jiff::Timestamp>()
            .ok()?
            .as_second(),
    )
}

/// The account that set an event off: the feed's `actor`.
pub(super) fn actor_of(ev: &serde_json::Value) -> Option<crate::crew::store::GithubUser> {
    Some(crate::crew::store::GithubUser {
        login: ev["actor"]["login"]
            .as_str()
            .filter(|l| !l.is_empty())?
            .to_string(),
        id: ev["actor"]["id"].as_u64()?,
    })
}
