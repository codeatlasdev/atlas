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

use super::github_events::{
    Cfg, Fired, MAX_CI_PRS, ci_open_prs, decide, deployed, deployment_claim_key, run_claim_key,
    wanted_deployment, wanted_run, workflow_run,
};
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
    if crate::crew::merge_ready::end_watch(hub, api, crewmate, trigger).await {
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
        // A delivery of a workflow run or a deployment is not certain to come (an app made before `deployment_status`
        // was asked for is not subscribed to it): those two events are read from the REST API anyway, and what the
        // webhook already told is claimed.
        if wants_runs(trigger) {
            poll_runs_covered(hub, api, crewmate, trigger, &seen).await;
        }
        // A watch turned on after its pull request's checks failed: no delivery will say so again.
        if let Ok(login) = api.login().await
            && let Some((_, cfg)) = Cfg::for_trigger(crewmate, trigger, login, &hub.crew.store)
            && cfg.pr.is_some()
            && wants_ci(&cfg)
        {
            poll_ci(hub, api, crewmate, trigger, &cfg, &seen, false).await;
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
    let Some((_, cfg)) = Cfg::for_trigger(crewmate, trigger, own_login, &hub.crew.store) else {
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
        // What is already green or red is history too: claimed now, so only the commits whose checks end from here on
        // fire.
        // A watch is the exception: it was turned on to have the failure that is there fixed.
        if wants_ci(&cfg) {
            poll_ci(hub, api, crewmate, trigger, &cfg, &seen, cfg.pr.is_none()).await;
        }
        poll_runs(hub, api, crewmate, trigger, &cfg, &seen).await;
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
                fired.stamp_actor(ev, &cfg.own_login);
                match super::gate::gate(
                    hub,
                    &crewmate.id,
                    &trigger.id,
                    crate::crew::now_s(),
                    super::gate::Event::github(&fired.event, repo, fired.origin)
                        .by_crew(fired.by_crew)
                        .keyed(id),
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
    // `ci_passed` and `ci_failed` are not in the feed: the open PRs' head commits are asked about, a bounded number per
    // poll.
    if wants_ci(&cfg) {
        poll_ci(hub, api, crewmate, trigger, &cfg, &seen, false).await;
    }
    poll_runs(hub, api, crewmate, trigger, &cfg, &seen).await;
    // Back to normal polling once the whole feed was dealt with.
    if resuming && !undecided {
        let _ = std::fs::remove_file(&hooked);
    }
}

/// Whether the trigger asked for `ci_passed` or `ci_failed`.
fn wants_ci(cfg: &Cfg) -> bool {
    cfg.events
        .iter()
        .any(|e| e == "ci_passed" || e == "ci_failed")
}

/// What the poll cannot do for CI events, said once per automation in the audit (`trigger_notice`): GitHub's events
/// feed carries no check runs, so without a GitHub App the poll asks about the head commit of the open PRs instead.
const CI_SCOPE_KEY: &str = "notice:poll_ci_scope";

/// The poll's `ci_passed` and `ci_failed` (no GitHub App, so no `check_run` delivery): the head commits of the repo's
/// open PRs whose checks all passed, or one of which failed, each claimed in the seen file before it fires, so it fires
/// once however often it is asked. With `baseline` (a trigger's first poll) they are claimed and not fired: a commit
/// whose checks had ended already is history.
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
    // The audit says once that a poll sees open PRs only, so a failing branch nobody opened a PR for is not a mystery.
    notice(
        hub,
        crewmate,
        trigger,
        seen,
        CI_SCOPE_KEY.into(),
        "poll_ci_open_prs_only",
        serde_json::json!({
            "events": cfg.events.iter().filter(|e| *e == "ci_passed" || *e == "ci_failed").collect::<Vec<_>>(),
            "detail": format!("without a GitHub App the poll reads the checks of the head commit of the {MAX_CI_PRS} most recently updated open pull requests, every 2 minutes; a branch with no open pull request starts nothing"),
        }),
    );
    let claimed = seen.keys();
    let round = match ci_open_prs(api, repo, cfg, &|k| claimed.contains(k)).await {
        Ok(r) => r,
        Err(e) => {
            // i18n-ignore: log
            eprintln!("triggers/github: {repo}: open PRs: {e}");
            return;
        }
    };
    for (base, answer) in &round.rules_unreadable {
        notice(
            hub,
            crewmate,
            trigger,
            seen,
            format!(
                "notice:rules_unreadable:{}:{base}",
                repo.to_ascii_lowercase()
            ),
            "rules_unreadable",
            serde_json::json!({
                "repo": repo,
                "base": base,
                "answer": answer,
                "detail": "GitHub refused to show the branch rules (a private repository without a paid plan has no rulesets); none are counted as required, so ci_passed waits for the checks that exist",
            }),
        );
    }
    fire_claimed(hub, crewmate, trigger, seen, round.fired, baseline);
}

/// Start the task of each of `fired`, claiming its key in the seen file first (the gate does: a key claimed already
/// starts nothing), or only claim it with `baseline`: what had happened before the trigger was watching is history. A
/// seen file that cannot be written stops the round and rests the trigger.
fn fire_claimed(
    hub: &Arc<Hub>,
    crewmate: &Crewmate,
    trigger: &Trigger,
    seen: &Claims,
    fired: Vec<Fired>,
    baseline: bool,
) {
    let TriggerKind::Github { repo, .. } = &trigger.kind else {
        return;
    };
    for f in fired {
        let Some(claim_key) = f.claim.as_deref() else {
            continue;
        };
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

fn wants_runs(trigger: &Trigger) -> bool {
    matches!(&trigger.kind, TriggerKind::Github { events, .. }
        if events.iter().any(|e| e == "workflow_run" || e == "deployment_status"))
}

/// The newest completed runs one poll looks at, and the newest deployments: GitHub's events feed lists neither, so the
/// REST API is asked, a bounded number per round.
const MAX_RUNS: usize = 30;
const MAX_DEPLOYMENTS: usize = 10;

/// The markers a trigger's seen file holds once the runs, and the deployments, that existed when it started wanting them
/// were claimed as history. One each: they are read apart, and an automation may start wanting one of them later.
const RUNS_BASELINE: &str = "baseline:runs";
const DEPLOYMENTS_BASELINE: &str = "baseline:deployments";

/// [`poll_runs`] for a trigger the webhook covers: the cfg is built here, since the main path has not.
async fn poll_runs_covered(
    hub: &Arc<Hub>,
    api: &dyn GithubApi,
    crewmate: &Crewmate,
    trigger: &Trigger,
    seen: &Claims,
) {
    let own_login = match api.login().await {
        Ok(l) => l,
        Err(e) => {
            // i18n-ignore: log
            eprintln!("triggers/github: cannot tell the crew's own GitHub login: {e}");
            return;
        }
    };
    if let Some((_, cfg)) = Cfg::for_trigger(crewmate, trigger, own_login, &hub.crew.store) {
        poll_runs(hub, api, crewmate, trigger, &cfg, seen).await;
    }
}

/// The poll's `workflow_run` and `deployment_status`: the repository's newest completed runs and deployments, each decided
/// by the function a delivery goes through, each claimed in the seen file before it fires (once per run id, once per
/// deployment and state), so a webhook and the poll make one task between them. The first read of each that succeeds only
/// claims what exists ([`record_history`]): a deploy that finished last week is history, however long GitHub took to
/// answer. A run or deployment whose lookups fail is left for the next poll.
async fn poll_runs(
    hub: &Arc<Hub>,
    api: &dyn GithubApi,
    crewmate: &Crewmate,
    trigger: &Trigger,
    cfg: &Cfg,
    seen: &Claims,
) {
    let TriggerKind::Github { repo, .. } = &trigger.kind else {
        return;
    };
    let wants = |name: &str| cfg.events.iter().any(|e| e == name);
    if !(wants("workflow_run") || wants("deployment_status")) {
        return;
    }
    let claimed = seen.keys();
    let mut out = Vec::new();
    if wants("workflow_run") {
        match api
            .rest_get(
                repo,
                &format!("actions/runs?status=completed&per_page={MAX_RUNS}"),
            )
            .await
        {
            // Newest first in the list; the tasks start oldest first, as things happened.
            Ok(list) => {
                let runs = list["workflow_runs"].as_array().into_iter().flatten().rev();
                if !claimed.contains(RUNS_BASELINE) {
                    let history = runs
                        .filter_map(|run| wanted_run(repo, run, cfg).ok().flatten())
                        .map(|run| run_claim_key(repo, run.id))
                        .collect();
                    if !record_history(crewmate, trigger, repo, seen, history, RUNS_BASELINE) {
                        return;
                    }
                } else {
                    for run in runs {
                        let Some(id) = run["id"].as_u64() else {
                            continue;
                        };
                        if claimed.contains(&run_claim_key(repo, id)) {
                            continue;
                        }
                        match workflow_run(api, repo, run, cfg).await {
                            Ok(f) => out.extend(f),
                            Err(e) => {
                                // i18n-ignore: log
                                eprintln!(
                                    "triggers/github: {repo}: workflow run {id}: {e}; will retry"
                                );
                            }
                        }
                    }
                }
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("triggers/github: {repo}: workflow runs: {e}");
            }
        }
    }
    if wants("deployment_status") {
        match api
            .rest_get(repo, &format!("deployments?per_page={MAX_DEPLOYMENTS}"))
            .await
        {
            Ok(list) => {
                let baseline = !claimed.contains(DEPLOYMENTS_BASELINE);
                let (mut history, mut unread) = (Vec::new(), false);
                for d in list.as_array().into_iter().flatten().rev() {
                    let Some(id) = d["id"].as_u64() else {
                        continue;
                    };
                    let status = match api
                        .rest_get(repo, &format!("deployments/{id}/statuses?per_page=1"))
                        .await
                    {
                        Ok(s) => s[0].clone(),
                        Err(e) => {
                            // i18n-ignore: log
                            eprintln!(
                                "triggers/github: {repo}: statuses of deployment {id}: {e}; will retry"
                            );
                            unread = true;
                            continue;
                        }
                    };
                    let Some(state) = status["state"].as_str() else {
                        continue;
                    };
                    if claimed.contains(&deployment_claim_key(repo, id, state)) {
                        continue;
                    }
                    if baseline {
                        if let Ok(Some(d)) = wanted_deployment(d, &status, cfg) {
                            history.push(deployment_claim_key(repo, d.id, d.state));
                        }
                        continue;
                    }
                    match deployed(api, repo, d, &status, cfg).await {
                        Ok(f) => out.extend(f),
                        Err(e) => {
                            // i18n-ignore: log
                            eprintln!("triggers/github: {repo}: deployment {id}: {e}; will retry");
                        }
                    }
                }
                // A status that could not be read may be history: the whole baseline is asked again.
                if baseline
                    && !unread
                    && !record_history(crewmate, trigger, repo, seen, history, DEPLOYMENTS_BASELINE)
                {
                    return;
                }
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("triggers/github: {repo}: deployments: {e}");
            }
        }
    }
    fire_claimed(hub, crewmate, trigger, seen, out, false);
}

/// Claim `history` as already told and mark the source read, in one write with the marker last: whoever sees the marker
/// sees the history claimed, and a hostd that dies in between asks again. `false`: the seen file cannot be written, the
/// trigger rests and nothing may fire.
fn record_history(
    crewmate: &Crewmate,
    trigger: &Trigger,
    repo: &str,
    seen: &Claims,
    history: Vec<String>,
    marker: &str,
) -> bool {
    let keys: Vec<&str> = history.iter().map(String::as_str).chain([marker]).collect();
    let Err(e) = seen.take_all(&keys) else {
        return true;
    };
    // i18n-ignore: log
    eprintln!(
        "triggers/github: {repo}: cannot record what existed before trigger {}: {e}; not polled for {} min",
        trigger.id,
        BACKOFF.as_secs() / 60
    );
    hold(format!("{}:{}", crewmate.id, trigger.id));
    false
}

/// `trigger_notice {trigger_id, code, ..}`: something about how this automation can work that the owner should be able
/// to read, written once per `key` (a claim in the trigger's seen file, so a restart does not repeat it).
fn notice(
    hub: &Hub,
    crewmate: &Crewmate,
    trigger: &Trigger,
    seen: &Claims,
    key: String,
    code: &str,
    mut fields: serde_json::Value,
) {
    if !matches!(seen.claim(&key), Ok(true)) {
        return;
    }
    fields["trigger_id"] = trigger.id.clone().into();
    fields["code"] = code.into();
    hub.crew
        .audit
        .record(Some(&crewmate.id), "trigger_notice", fields);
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
