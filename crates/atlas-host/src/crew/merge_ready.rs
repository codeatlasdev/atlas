//! Pull requests that are ready for the owner (#1236) and the pull requests the crew watches (#1247).
//!
//! A candidate is a settled task whose review names a pull request. hostd asks GitHub what became of it and keeps the answer,
//! so `crew_attention` lists a `merge_ready` entry per repository without a call of its own. **Nothing here merges on its
//! own**: a merge is [`merge`], reached only from `crew_prs_merge`, which is the owner's (a `crewmate:<id>` connection is
//! refused before it gets here) and carries the head commit the owner was shown. It reads the pull request again, refuses a
//! head that moved, and sends that sha to GitHub, which refuses too.
//!
//! The trigger poll ends the watches (`Trigger` of kind `github` with `pr`) of the pull requests that were merged or closed.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::actor::Actor;
use super::events;
use super::github::GithubApi;
use super::github::checks::{self, RequiredCache};
use super::store::{Crewmate, SessionMode, Status, TaskState, Trigger, TriggerKind};
use crate::protocol::PrAt;
use crate::server::Hub;

/// How many of a crewmate's newest tasks are looked at.
const SCAN: usize = 50;
/// The most pull requests one round asks GitHub about (each costs up to five calls).
const MAX_PRS: usize = 20;
/// How often the round runs on its own.
const EVERY: Duration = Duration::from_secs(120);
/// How old the answers may be before a `crew_attention` read asks again.
const STALE: Duration = Duration::from_secs(60);

/// What a watched pull request's tasks are told (`{{event}}` is what happened, already quoted as untrusted).
pub(crate) const WATCH_PROMPT: &str = "A pull request you opened is being watched until it merges.\n{{event}}\n\
Fix what is clearly wrong, push to the pull request's branch and explain the change in a comment on the pull request. \
When a review comment is ambiguous or asks for a decision, do not guess: ask with ask_user. When a comment repeats one you \
already handled, say so in a short reply and change nothing.";

/// Whether an entry of the attention list asks the owner to do something now: every one but a `merge_ready` whose pull
/// requests are all blocked. What counts entries counts these.
pub(crate) fn asks(entry: &Value) -> bool {
    entry["ready"] != 0
}

/// A task whose review names a pull request.
#[derive(Debug, Clone)]
struct Candidate {
    url: String,
    repo: String,
    number: u64,
    crewmate_id: String,
    crewmate_name: String,
    task_id: String,
    ts: u64,
    /// `passed`, `failed` or `none` (the profile names no gate).
    gate: &'static str,
    dismissed: bool,
}

/// What GitHub said about one candidate.
#[derive(Debug, Clone, Default)]
struct View {
    title: String,
    head: String,
    head_ref: String,
    base: String,
    /// `(ran, skipped)` when every check passed.
    checks: Option<(usize, usize)>,
    /// Why it cannot be merged now: a code and its detail, English for machines, worded by the clients.
    blocker: Option<(&'static str, String)>,
    /// The GitHub App covers the repository, so hostd can merge it.
    can_merge: bool,
    node_id: String,
    default_branch: String,
    method: Option<&'static str>,
}

#[derive(Debug, Clone)]
struct Pr {
    c: Candidate,
    v: View,
}

#[derive(Default)]
pub(crate) struct MergeReady {
    /// The answers of the last round, oldest task first.
    prs: Mutex<Vec<Pr>>,
    /// Pull requests seen merged or closed: never asked about again by this process.
    gone: Mutex<HashSet<String>>,
    asked: Mutex<Option<Instant>>,
    refreshing: AtomicBool,
    /// Rounds started by [`MergeReady::kick`].
    pub(crate) rounds: AtomicUsize,
    /// One merge at a time: the second press of the same button waits, then finds it merged.
    merging: tokio::sync::Mutex<()>,
}

/// `https://github.com/<owner>/<repo>/pull/<n>` as `("<owner>/<repo>", n)`.
pub(crate) fn pr_parts(url: &str) -> Option<(String, u64)> {
    let mut it = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, repo, kind, n) = (it.next()?, it.next()?, it.next()?, it.next()?);
    (kind == "pull" && it.next().is_none() && !owner.is_empty() && !repo.is_empty())
        .then(|| Some((format!("{owner}/{repo}"), n.parse().ok()?)))
        .flatten()
}

fn candidates(hub: &Hub) -> Vec<Candidate> {
    let store = &hub.crew.store;
    let mut by_url: HashMap<String, Candidate> = HashMap::new();
    for c in store.list_crewmates() {
        if store.crewmate_status(&c.id) == Status::Archived {
            continue;
        }
        for t in store.read_tasks(&c.id, SCAN) {
            let Some(review) = t.review.as_ref().filter(|_| t.state == TaskState::Done) else {
                continue;
            };
            let Some(url) = review.pr_url.as_deref() else {
                continue;
            };
            let Some((repo, number)) = pr_parts(url) else {
                continue;
            };
            // The newest task about a pull request speaks for it.
            if by_url.get(url).is_some_and(|have| have.ts >= t.ts) {
                continue;
            }
            by_url.insert(
                url.to_string(),
                Candidate {
                    url: url.to_string(),
                    repo,
                    number,
                    crewmate_id: c.id.clone(),
                    crewmate_name: c.name.clone(),
                    task_id: t.id.clone(),
                    ts: t.ts,
                    gate: match &review.gate {
                        None => "none",
                        Some(g) if g.passed() => "passed",
                        Some(_) => "failed",
                    },
                    dismissed: t.acknowledged,
                },
            );
        }
    }
    let mut out: Vec<Candidate> = by_url.into_values().collect();
    out.sort_by(|a, b| (a.ts, &a.url).cmp(&(b.ts, &b.url)));
    out
}

/// The method the repository allows, squash first; `None` leaves the choice to GitHub (the token was not shown the flags).
fn method_of(repo: &Value) -> Option<&'static str> {
    [
        ("allow_squash_merge", "squash"),
        ("allow_merge_commit", "merge"),
        ("allow_rebase_merge", "rebase"),
    ]
    .into_iter()
    .find(|(flag, _)| repo[*flag] == true)
    .map(|(_, m)| m)
}

/// Ask GitHub about one pull request. `None`: it was merged or closed.
async fn inspect(api: &dyn GithubApi, c: &Candidate, required: &mut RequiredCache) -> Option<View> {
    let path = format!("pulls/{}", c.number);
    let (read, can_merge) = match api.app_get(&c.repo, &path).await {
        Ok(v) => (Ok(v), true),
        Err(_) => (api.rest_get(&c.repo, &path).await, false),
    };
    let pr = match read {
        Ok(v) => v,
        Err(e) => {
            return Some(View {
                blocker: Some(("unreachable", e)),
                ..View::default()
            });
        }
    };
    if pr["state"] != "open" || pr["merged"] == true {
        return None;
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let mut view = View {
        title: text(&pr["title"]),
        head: text(&pr["head"]["sha"]),
        head_ref: text(&pr["head"]["ref"]),
        base: text(&pr["base"]["ref"]),
        can_merge,
        node_id: text(&pr["node_id"]),
        default_branch: text(&pr["base"]["repo"]["default_branch"]),
        method: method_of(&pr["base"]["repo"]),
        ..View::default()
    };
    view.blocker = blocker(api, c, &pr, &mut view, required).await;
    Some(view)
}

async fn blocker(
    api: &dyn GithubApi,
    c: &Candidate,
    pr: &Value,
    view: &mut View,
    required: &mut RequiredCache,
) -> Option<(&'static str, String)> {
    let none = String::new;
    let state = pr["mergeable_state"].as_str().unwrap_or("unknown");
    if pr["draft"] == true {
        return Some(("draft", none()));
    }
    if pr["mergeable"] == false || state == "dirty" {
        return Some(("conflicts", view.base.clone()));
    }
    if c.gate == "failed" {
        return Some(("gate_failed", none()));
    }
    let runs = match checks::check_runs(api, &c.repo, &view.head).await {
        Ok(r) => r,
        Err(e) => return Some(("unreachable", e)),
    };
    let failed: Vec<&str> = checks::failed(&runs)
        .iter()
        .filter_map(|r| r["name"].as_str())
        .collect();
    if !failed.is_empty() {
        return Some(("checks_failed", failed.join(", ")));
    }
    match checks::passed(api, &c.repo, &view.base, &view.head, &runs, required).await {
        Ok(Some(p)) => view.checks = Some((p.ran, p.skipped)),
        // A repository with no checks at all: GitHub's own word that nothing blocks the merge.
        Ok(None) if runs.is_empty() && state == "clean" => view.checks = Some((0, 0)),
        Ok(None) => return Some(("checks_pending", none())),
        Err(e) => return Some(("unreachable", e)),
    }
    match state {
        "blocked" => Some(("review_required", none())),
        "behind" => Some(("behind", view.base.clone())),
        _ if pr["mergeable"] != true => Some(("computing", none())),
        _ => None,
    }
}

/// Ask GitHub about every candidate again. Returns the open ones, oldest first with a stacked pull request after its base.
async fn refresh(hub: &Arc<Hub>) -> Vec<Pr> {
    let me = &hub.crew.merge_ready;
    let api = hub.crew.github();
    let mut required = RequiredCache::new();
    let mut out: Vec<Pr> = vec![];
    for c in candidates(hub) {
        if out.len() == MAX_PRS {
            break;
        }
        if me.gone.lock().contains(&c.url) {
            continue;
        }
        match inspect(api.as_ref(), &c, &mut required).await {
            Some(v) => out.push(Pr { c, v }),
            None => {
                me.gone.lock().insert(c.url);
            }
        }
    }
    stack_order(&mut out);
    let changed = key(&me.prs.lock()) != key(&out);
    me.prs.lock().clone_from(&out);
    *me.asked.lock() = Some(Instant::now());
    if changed {
        hub.crew.attention.poke(hub.clone());
    }
    out
}

/// A pull request whose base is another's branch goes after it.
fn stack_order(prs: &mut Vec<Pr>) {
    let mut i = 0;
    let mut moved = 0;
    while i < prs.len() {
        let on = prs[i + 1..]
            .iter()
            .position(|p| p.c.repo == prs[i].c.repo && p.v.head_ref == prs[i].v.base);
        match on {
            // `moved` bounds a cycle of branches that name each other.
            Some(j) if moved < prs.len() => {
                let p = prs.remove(i);
                prs.insert(i + j + 1, p);
                moved += 1;
            }
            _ => {
                i += 1;
                moved = 0;
            }
        }
    }
}

fn key(prs: &[Pr]) -> String {
    prs.iter()
        .map(|p| {
            format!(
                "{}@{}:{}:{};",
                p.c.url,
                p.v.head,
                p.v.blocker.as_ref().map_or("", |b| b.0),
                p.c.dismissed
            )
        })
        .collect()
}

fn pr_value(p: &Pr) -> Value {
    let mut v = json!({
        "url": p.c.url, "repo": p.c.repo, "number": p.c.number, "title": p.v.title, "head": p.v.head, "base": p.v.base,
        "crewmate_id": p.c.crewmate_id, "crewmate_name": p.c.crewmate_name, "task_id": p.c.task_id,
        "gate": p.c.gate, "ready": p.v.blocker.is_none(), "can_merge": p.v.can_merge,
    });
    if let Some((ran, skipped)) = p.v.checks {
        v["checks"] = json!({"ran": ran, "skipped": skipped});
    }
    if let Some((code, detail)) = &p.v.blocker {
        v["blocker"] = json!({"code": code, "detail": detail});
    }
    v
}

impl MergeReady {
    /// Ask for another round when the answers are old: a client is reading the list. Never from a report or a push, which
    /// build the list too and must not spend GitHub calls.
    pub(crate) fn kick_if_stale(&self, hub: &Hub) {
        if self.asked.lock().is_none_or(|at| at.elapsed() >= STALE) {
            self.kick(hub);
        }
    }

    /// One `merge_ready` entry per repository with a pull request not yet merged, closed or dismissed, as
    /// `(id, oldest ts, body)`, from the last round. One whose `ready` is 0 shows the blockers and [asks] for nothing.
    pub(crate) fn entries(&self) -> Vec<(String, u64, serde_json::Map<String, Value>)> {
        let prs = self.prs.lock();
        let mut out: Vec<(String, u64, serde_json::Map<String, Value>)> = vec![];
        let mut seen: HashSet<&str> = HashSet::new();
        for p in prs.iter() {
            if !seen.insert(&p.c.repo) {
                continue;
            }
            let group: Vec<&Pr> = prs
                .iter()
                .filter(|q| q.c.repo == p.c.repo && !q.c.dismissed)
                .collect();
            let Some(first) = group
                .iter()
                .find(|q| q.v.blocker.is_none())
                .or(group.first())
            else {
                continue;
            };
            let Value::Object(body) = json!({
                "kind": "merge_ready",
                "repo": first.c.repo,
                "crewmate_id": first.c.crewmate_id,
                "crewmate_name": first.c.crewmate_name,
                "task_id": first.c.task_id,
                "ready": group.iter().filter(|q| q.v.blocker.is_none()).count(),
                "prs": group.iter().map(|q| pr_value(q)).collect::<Vec<_>>(),
                "answer": {"via": "crew_prs_merge"},
            }) else {
                continue;
            };
            out.push((format!("merge_ready:{}", first.c.repo), first.c.ts, body));
        }
        out
    }

    /// The owner put away the pull request of `task`.
    pub(crate) fn dismiss(&self, task: &str) {
        for p in self.prs.lock().iter_mut() {
            if p.c.task_id == task {
                p.c.dismissed = true;
            }
        }
    }

    /// What changes of the entries without changing their ids: what a push is compared by.
    pub(crate) fn revision(&self) -> String {
        key(&self.prs.lock())
    }

    /// Run a round in the background, unless one is running.
    pub(crate) fn kick(&self, hub: &Hub) {
        let (Some(hub), Ok(rt)) = (hub.crew.hub_arc(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        if self.refreshing.swap(true, Ordering::SeqCst) {
            return;
        }
        self.rounds.fetch_add(1, Ordering::SeqCst);
        let hub = hub.clone();
        rt.spawn(async move {
            refresh(&hub).await;
            hub.crew
                .merge_ready
                .refreshing
                .store(false, Ordering::SeqCst);
        });
    }
}

/// The round on its own clock. Nothing is asked of GitHub while there is no candidate.
pub(crate) async fn run(hub: Weak<Hub>) {
    loop {
        tokio::time::sleep(EVERY).await;
        let Some(hub) = hub.upgrade() else {
            return;
        };
        hub.crew.merge_ready.kick(&hub);
    }
}

/// `crew_prs_ready`: the open pull requests of the crew's finished tasks, read from GitHub now.
pub(crate) async fn ready(hub: &Arc<Hub>) -> Value {
    let prs = refresh(hub).await;
    json!({"prs": prs.iter().map(pr_value).collect::<Vec<_>>()})
}

fn blocked(url: &str, code: &str, detail: impl Into<String>) -> Value {
    json!({"url": url, "outcome": "blocked", "code": code, "detail": detail.into()})
}

/// `crew_prs_merge`: the owner's press. Each pull request in the order given, one that cannot be merged does not stop the
/// next; `dry_run` reads everything and writes nothing.
pub(crate) async fn merge(hub: &Arc<Hub>, prs: &[PrAt], dry_run: bool, by: &Actor) -> Value {
    let me = &hub.crew.merge_ready;
    let _one = me.merging.lock().await;
    let api = hub.crew.github();
    let mut results = vec![];
    for want in prs {
        let found = candidates(hub).into_iter().find(|c| c.url == want.url);
        let result = match found {
            None => blocked(&want.url, "not_a_crew_pr", ""),
            Some(c) => merge_one(hub, api.as_ref(), &c, &want.head, dry_run, by).await,
        };
        if matches!(result["outcome"].as_str(), Some("merged" | "queued")) {
            me.prs.lock().retain(|p| p.c.url != want.url);
            me.gone.lock().insert(want.url.clone());
            hub.crew.attention.poke(hub.clone());
        }
        results.push(result);
    }
    json!({"results": results, "dry_run": dry_run})
}

async fn merge_one(
    hub: &Arc<Hub>,
    api: &dyn GithubApi,
    c: &Candidate,
    head: &str,
    dry_run: bool,
    by: &Actor,
) -> Value {
    let url = c.url.as_str();
    let mut required = RequiredCache::new();
    let Some(mut view) = inspect(api, c, &mut required).await else {
        return blocked(url, "closed", "");
    };
    if let Some((code @ "unreachable", detail)) = &view.blocker {
        return blocked(url, code, detail.clone());
    }
    if view.head != head {
        return blocked(url, "moved", view.head);
    }
    // Stacked on another pull request: that one first, then this one is pointed at where it landed.
    let mut retarget = None;
    if !view.default_branch.is_empty() && view.base != view.default_branch {
        let owner = c.repo.split('/').next().unwrap_or_default();
        let path = format!(
            "pulls?head={owner}:{}&state=all&per_page=1",
            url::form_urlencoded::byte_serialize(view.base.as_bytes()).collect::<String>()
        );
        let under = match api.rest_get(&c.repo, &path).await {
            Ok(v) => v,
            Err(e) => return blocked(url, "unreachable", e),
        };
        if let Some(u) = under.as_array().and_then(|a| a.first()) {
            let number = u["number"].as_u64().unwrap_or_default();
            if u["state"] == "open" {
                return blocked(url, "stacked", format!("#{number}"));
            }
            if u["merged_at"].is_string() {
                retarget = u["base"]["ref"].as_str().map(str::to_string);
            }
        }
    }
    if let Some((code, detail)) = view.blocker.take() {
        return blocked(url, code, detail);
    }
    if !view.can_merge {
        return blocked(url, "no_app", "");
    }
    let queue = match api
        .rest_get(&c.repo, &format!("rules/branches/{}", view.base))
        .await
    {
        Ok(rules) => rules
            .as_array()
            .is_some_and(|r| r.iter().any(|r| r["type"] == "merge_queue")),
        // Not readable (a private repository without a plan has no rulesets, so no queue).
        Err(e) if e.contains("403") || e.contains("404") => false,
        Err(e) => return blocked(url, "unreachable", e),
    };
    let method = if queue { Some("queue") } else { view.method };
    if dry_run {
        return json!({"url": url, "outcome": "would_merge", "head": view.head, "method": method, "retarget": retarget});
    }
    let repo = c.repo.as_str();
    if let Some(base) = retarget {
        let path = format!("repos/{repo}/pulls/{}", c.number);
        return match api
            .app_write(repo, "PATCH", &path, json!({"base": base}))
            .await
        {
            // GitHub works out whether it merges there before it can be merged: the owner presses again.
            Ok(_) => blocked(url, "retargeted", base),
            Err(e) => blocked(url, "refused", e),
        };
    }
    let sent = if queue {
        let query = "mutation($id: ID!, $head: GitObjectID!) { enqueuePullRequest(input: {pullRequestId: $id, \
                     expectedHeadOid: $head}) { mergeQueueEntry { position } } }";
        api.app_write(
            repo,
            "POST",
            "graphql",
            json!({"query": query, "variables": {"id": view.node_id, "head": view.head}}),
        )
        .await
        .and_then(|v| match v["errors"][0]["message"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(v),
        })
    } else {
        let mut body = json!({"sha": view.head});
        if let Some(m) = view.method {
            body["merge_method"] = json!(m);
        }
        let path = format!("repos/{repo}/pulls/{}/merge", c.number);
        api.app_write(repo, "PUT", &path, body).await
    };
    match sent {
        Err(e) if e.contains("409") => blocked(url, "moved", ""),
        Err(e) => blocked(url, "refused", e),
        Ok(_) => {
            hub.crew.audit.record(
                Some(&c.crewmate_id),
                if queue { "pr_queued" } else { "pr_merged" },
                json!({"actor": by, "pr": url, "repo": repo, "number": c.number, "method": method,
                       "head": view.head, "task_id": c.task_id}),
            );
            json!({"url": url, "outcome": if queue { "queued" } else { "merged" }, "head": view.head, "method": method})
        }
    }
}

/// The watch of `repo#number`, if the crewmate has one.
fn watch_of<'a>(c: &'a Crewmate, repo: &str, number: u64) -> Option<&'a Trigger> {
    c.triggers.iter().find(|t| {
        matches!(&t.kind, TriggerKind::Github { repo: r, pr: Some(n), .. } if *n == number && r.eq_ignore_ascii_case(repo))
    })
}

/// The trigger a watch is: that pull request's failed checks and review comments, the usual authors, never on bypass, a few
/// at a time, each carrying on the conversation about the pull request.
pub(crate) fn watch_trigger(repo: &str, number: u64) -> Value {
    json!({
        // A new watch of the same pull request starts with nothing claimed.
        "id": crate::paths::new_id(),
        "kind": {"type": "github", "repo": repo, "pr": number, "events": ["ci_failed", "pr_review_comment"]},
        "enabled": true,
        "prompt": WATCH_PROMPT,
        "session": "per_subject",
        "max_queued": 2,
        "max_per_hour": 6,
    })
}

/// `crewmate_pr_watch`: add or remove the watch.
pub(crate) async fn watch(
    hub: &Hub,
    id: &str,
    repo: &str,
    number: u64,
    enabled: bool,
) -> Result<Value, atlas_core::progress::Failure> {
    if enabled {
        // Without a sign-in nothing would ever wake the crewmate.
        hub.crew.github().login().await.map_err(|e| {
            atlas_core::progress::Failure::from(atlas_core::progress::Coded::new(
                "crew.pr_watch.no_github",
                json!({"reason": e}),
                format!("sign the crew server in to GitHub first (crew_github_login_start): {e}"),
            ))
        })?;
    }
    let c = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let have = watch_of(&c, repo, number).map(|t| t.id.clone());
    if have.is_some() != enabled {
        let mut list: Vec<Value> = c
            .triggers
            .iter()
            .filter(|t| have.as_ref() != Some(&t.id))
            .filter_map(|t| serde_json::to_value(t).ok())
            .collect();
        if enabled {
            let mut new = watch_trigger(repo, number);
            // An engine that keeps no conversation refuses the word: the watch's tasks then start one each.
            if session_for(&c).is_none()
                && let Some(o) = new.as_object_mut()
            {
                o.remove("session");
            }
            list.push(new);
        }
        super::handlers::settings::set_triggers(hub, id.to_string(), list)?;
        if enabled {
            adopt_subject(hub, id, repo, number);
        }
    }
    Ok(json!({"watching": enabled}))
}

/// The task that opened `repo#number` takes the pull request as its subject, so the watch's tasks carry its conversation on.
pub(crate) fn adopt_subject(hub: &Hub, crewmate_id: &str, repo: &str, number: u64) {
    let store = &hub.crew.store;
    let opened = store.read_tasks(crewmate_id, SCAN).into_iter().find(|t| {
        t.subject().is_none()
            && t.review
                .as_ref()
                .and_then(|r| r.pr_url.as_deref())
                .and_then(pr_parts)
                .is_some_and(|(r, n)| n == number && r.eq_ignore_ascii_case(repo))
    });
    if let Some(t) = opened {
        let subject = format!("github:{repo}#{number}");
        if let Err(e) = store.update_task(crewmate_id, &t.id, |t| {
            t.subject = Some(subject);
            Ok(())
        }) {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {crewmate_id}: cannot keep the subject of task {}: {e}",
                t.id
            );
        }
    }
}

/// End the watch `t` of `c` when its pull request was merged or closed; `true` when it did. The trigger poll asks before each
/// round, so a watch ends within one of them.
pub(crate) async fn end_watch(hub: &Hub, api: &dyn GithubApi, c: &Crewmate, t: &Trigger) -> bool {
    let TriggerKind::Github {
        repo, pr: Some(n), ..
    } = &t.kind
    else {
        return false;
    };
    let Ok(pr) = api.rest_get(repo, &format!("pulls/{n}")).await else {
        return false;
    };
    if pr["state"] != "closed" {
        return false;
    }
    let reason = if pr["merged"] == true || pr["merged_at"].is_string() {
        "merged"
    } else {
        "closed"
    };
    let store = &hub.crew.store;
    let _update = store.lock_crewmate_update();
    let Ok(mut fresh) = store.load_crewmate(&c.id) else {
        return false;
    };
    fresh.triggers.retain(|x| x.id != t.id);
    if let Err(e) = store.save_crewmate(&fresh) {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {}: cannot end the watch of {repo}#{n}: {e}",
            c.id
        );
        return false;
    }
    hub.crew.audit.record(
        Some(&c.id),
        "pr_watch_ended",
        json!({"pr": format!("https://github.com/{repo}/pull/{n}"), "reason": reason}),
    );
    hub.broadcast(events::crewmate_updated(&c.id));
    true
}

/// `per_subject`, when the crewmate's engine keeps a conversation to carry on.
pub(crate) fn session_for(c: &Crewmate) -> Option<SessionMode> {
    super::runner::session_check(
        c.engine.as_ref().map(|e| e.kind.as_str()),
        SessionMode::PerSubject,
    )
    .ok()
    .map(|()| SessionMode::PerSubject)
}
