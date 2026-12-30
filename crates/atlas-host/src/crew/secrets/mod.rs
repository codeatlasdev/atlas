//! The secrets broker (R8, #705): a secret reaches a crewmate's agent as a **lease**, not as an environment variable.
//!
//! An agent that needs a secret runs `atlas crew secret exec -- <command>` (or `get`, when the owner allowed printing
//! that secret), which asks hostd over the crewmate's own hook channel (`POST /crew/<id>/secret`, [`route`]). hostd
//! answers for **one operation**: the policy decides first (the pseudo tool call [`TOOL`], so rules, scopes, lineage and
//! a held card are A1's, [`authorize`]), the read is written to the audit with the task id **before** the value leaves
//! (a write that fails refuses the read), and the lease lives until its time to live, the end of its task, a revoke,
//! a pause or the crewmate's deletion ([`Broker`]). Environment delivery stays for the secrets the owner marked `env`.
//!
//! The GitHub App is a provider of leases ([`issue_github`]): its installation tokens are minted per repository as
//! before, and now every request is audited with the task, decided by the same rules and scrubbed in every output.
//!
//! | file     | what it owns                                                                              |
//! |----------|-------------------------------------------------------------------------------------------|
//! | `mod`    | the lease book, [`issue`], [`issue_github`], the codes                                    |
//! | `route`  | `POST /crew/<id>/secret` of the hook server                                               |
//! | `agent`  | `atlas crew secret get` and `exec`: what runs as the agent                                |
//!
//! Values live in `store::secrets`; the scrub of what a lease or a token put on screen is `audit` (`note_minted`).

use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::approval::{self, Auto};
use super::pane;
use super::policy::Effect;
use super::store::TaskState;
use super::store::secrets::{Delivery, Lookup};
use crate::crew::refusals::NeedKind;
use crate::server::Hub;
use atlas_core::progress::Coded;

pub mod agent;
pub(crate) mod route;

/// The pseudo tool call a read is judged as: a policy rule matches it with `tool: ["secret.read"]` and the secret's
/// name as a `paths` pattern (`github:<owner>/<repo>` for a GitHub token).
pub(crate) const TOOL: &str = "secret.read";

/// How long after a lease ends its value is still scrubbed from the crewmate's outputs.
pub(crate) const MARGIN_S: u64 = 3600;

pub const UNKNOWN: &str = "crew.secret.unknown";
pub const REVOKED: &str = "crew.secret.revoked";
pub const DENIED: &str = "crew.secret.denied";
pub const NO_TASK: &str = "crew.secret.no_task";
pub const PRINT_NOT_ALLOWED: &str = "crew.secret.print_not_allowed";
pub const AUDIT: &str = "crew.secret.audit";
pub const PAUSED: &str = "crew.secret.paused";
/// GitHub could not be asked for a token.
pub const UNAVAILABLE: &str = "crew.secret.unavailable";

pub(crate) fn unknown(name: &str) -> Coded {
    Coded::new(
        UNKNOWN,
        json!({"name": name}),
        format!("no secret named {name} for this crewmate"),
    )
}

pub(crate) fn revoked(name: &str) -> Coded {
    Coded::new(
        REVOKED,
        json!({"name": name}),
        format!("the secret {name} was revoked by the owner"),
    )
}

fn denied(name: &str, rule: Option<&str>, why: String) -> Coded {
    Coded::new(
        DENIED,
        json!({"name": name, "rule": rule}),
        format!("reading {name} was refused: {why}"),
    )
}

fn print_not_allowed(name: &str) -> Coded {
    Coded::new(
        PRINT_NOT_ALLOWED,
        json!({"name": name}),
        format!(
            "{name} cannot be printed: use `atlas crew secret exec --env VAR={name} -- <command>` so the value goes to the process, not into the conversation"
        ),
    )
}

fn no_task() -> Coded {
    Coded::new(
        NO_TASK,
        json!({}),
        "only a crewmate's task can read a secret (no task pane)",
    )
}

fn audit_failed(name: &str) -> Coded {
    Coded::new(
        AUDIT,
        json!({"name": name}),
        "the read could not be recorded in the audit, so it was refused",
    )
}

fn paused() -> Coded {
    Coded::new(
        PAUSED,
        json!({}),
        "this crewmate is paused: no secret is handed out",
    )
}

/// How a read was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    /// `atlas crew secret get`: the value is printed.
    Get,
    /// `atlas crew secret exec`: the value goes to one child's environment.
    Exec,
    /// The git credential helper or the `gh` shim.
    Helper,
    /// The engine's own sign-in, for a question hostd asks it beside a crewmate's work (`runner::side`).
    SignIn,
}

impl Via {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Via::Get => "get",
            Via::Exec => "exec",
            Via::Helper => "helper",
            Via::SignIn => "sign_in",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "get" => Some(Via::Get),
            "exec" => Some(Via::Exec),
            _ => None,
        }
    }
}

/// One lease, as the book keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Lease {
    pub id: String,
    pub crewmate: String,
    pub task: String,
    pub name: String,
    /// `crewmate`, `group` or `github`, and the id of whoever holds the secret (empty for `github`).
    pub scope: &'static str,
    pub holder: String,
    pub issued_at: u64,
    pub expires_at: u64,
}

/// A secret handed out.
pub(crate) struct Issued {
    pub value: String,
    pub lease: String,
    pub expires_at: u64,
}

/// The live leases. Memory only: a restart of hostd drops every lease (the task that resumes asks again).
#[derive(Default)]
pub(crate) struct Broker {
    leases: Mutex<Vec<Lease>>,
    seq: std::sync::atomic::AtomicU64,
    /// Refusals audited per task: an agent that asks again and again does not push its own history out of the audit.
    denied: Mutex<std::collections::HashMap<String, (usize, u64)>>,
}

/// How many `secret_denied` lines for a name that is not there (or a task that is not running) one task gets in a window;
/// the next one says the rest are not written. Any other refusal (a rule, a revoke, a pause) is written when it is first made
/// for a (task, name, reason) and again at its 10th, 100th, ... repeat in the window, with the count.
const MAX_DENIED_LINES: usize = 50;
/// How long the count of one task (or, with no task, one crewmate) lasts, in seconds.
const DENIED_WINDOW_S: u64 = 600;

impl Broker {
    fn add(&self, now: u64, mut lease: Lease) -> Lease {
        let n = self.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        lease.id = format!("l{n}");
        let mut all = self.leases.lock();
        all.retain(|l| l.expires_at > now);
        all.push(lease.clone());
        lease
    }

    /// Whether the next refusal of `key` (a task, or `-:<crewmate>` with none) still gets a line of its own: `Some(true)` it
    /// does, `Some(false)` it is the one that says the rest are not written, `None` it is not written at all.
    fn denied_line(&self, key: &str, now: u64) -> Option<bool> {
        let mut m = self.denied.lock();
        m.retain(|_, (_, since)| now.saturating_sub(*since) < DENIED_WINDOW_S);
        let (n, _) = m.entry(key.to_string()).or_insert((0, now));
        *n += 1;
        match *n {
            n if n <= MAX_DENIED_LINES => Some(true),
            n if n == MAX_DENIED_LINES + 1 => Some(false),
            _ => None,
        }
    }

    /// How many times `key` (a task, a name and the reason or rule) was refused in the window, this one included.
    fn denied_repeats(&self, key: &str, now: u64) -> usize {
        let mut m = self.denied.lock();
        m.retain(|_, (_, since)| now.saturating_sub(*since) < DENIED_WINDOW_S);
        let (n, _) = m.entry(format!("~{key}")).or_insert((0, now));
        *n += 1;
        *n
    }

    fn drop_lease(&self, id: &str) {
        self.leases.lock().retain(|l| l.id != id);
    }

    /// How many leases of `scope`'s `holder` on `name` are live: what the secrets list shows.
    pub(crate) fn count(&self, now: u64, scope: &str, holder: &str, name: &str) -> usize {
        self.leases
            .lock()
            .iter()
            .filter(|l| {
                l.expires_at > now && l.scope == scope && l.holder == holder && l.name == name
            })
            .count()
    }

    /// The task ended (any way): its leases end with it. Returns how many.
    pub(crate) fn end_task(&self, task_id: &str) -> usize {
        self.denied.lock().remove(task_id);
        self.drop_where(|l| l.task == task_id)
    }

    /// The crewmate was deleted: nothing it leased is live.
    pub(crate) fn end_crewmate(&self, crewmate: &str) -> usize {
        self.drop_where(|l| l.crewmate == crewmate)
    }

    /// The secret `name` of `holder` was revoked or deleted: the leases made from it end. Returns how many.
    pub(crate) fn end_secret(&self, scope: &str, holder: &str, name: &str) -> usize {
        self.drop_where(|l| l.scope == scope && l.holder == holder && l.name == name)
    }

    fn drop_where(&self, f: impl Fn(&Lease) -> bool) -> usize {
        let mut all = self.leases.lock();
        let before = all.len();
        all.retain(|l| !f(l));
        before - all.len()
    }
}

/// Whether the policy lets this task read `name` (held for the owner when a rule or a taint says so): the rule that
/// allowed it, when one did, or the refusal. Not a card per read: a read no rule has a say in is allowed, except
/// for a task that read untrusted content (`Task::untrusted`), which waits for the owner unless a rule allows it.
async fn authorize(
    hub: &Arc<Hub>,
    agent: &str,
    pane_key: &str,
    name: &str,
    via: Via,
) -> Result<Option<String>, Coded> {
    let payload = json!({
        "tool_name": TOOL,
        "tool_input": {"path": name, "name": name, "via": via.as_str()},
    });
    match approval::classify_pane(hub, pane_key, &payload) {
        Auto::Allow(_) => Ok(None),
        Auto::Rule(hit) if hit.effect == Effect::Allow => Ok(Some(hit.id)),
        Auto::Rule(hit) if hit.effect == Effect::Deny => {
            Err(denied(name, Some(&hit.id), hit.feedback()))
        }
        _ => {
            // The agent's own command (`atlas crew secret exec`) does not hold the turn's secret (only its engine and MCP
            // server do): the read is already bound to a live task of this crewmate (`live_task`, the hook binding), so
            // hostd presents the turn's own secret itself.
            let turn = pane::crewmate_id(pane_key)
                .and_then(|c| pane::task_id(pane_key, c))
                .and_then(|t| hub.crew.turn_cancels.lock().get(t).cloned())
                .and_then(|c| c.secret().map(str::to_string));
            let reply =
                approval::decide(hub, agent, pane_key, turn.as_deref(), &payload, true).await;
            if reply.allow == Some(true) {
                Ok(None)
            } else {
                Err(denied(
                    name,
                    None,
                    reply
                        .message
                        .unwrap_or_else(|| "nobody allowed it".to_string()),
                ))
            }
        }
    }
}

/// The task a read is for, from the pane the agent names: a task of this crewmate that is running now, one its runner
/// holds. A task that ended has no more reads, whatever process of it is left (a `nohup` job, a planted git hook).
pub(crate) fn live_task(hub: &Hub, crewmate_id: &str, pane_key: &str) -> Result<String, Coded> {
    pane::task_id(pane_key, crewmate_id)
        .filter(|t| {
            hub.crew
                .store
                .task(crewmate_id, t)
                .is_some_and(|t| t.state == TaskState::Running)
        })
        .filter(|t| {
            hub.crew
                .runners
                .running_tasks(crewmate_id)
                .iter()
                .any(|r| r == t)
        })
        .map(str::to_string)
        .ok_or_else(no_task)
}

pub(crate) fn deny_line(hub: &Hub, crewmate_id: &str, task: Option<&str>, name: &str, why: &Coded) {
    let now = hub.crew.audit.now();
    let key = task.map_or_else(|| format!("-:{crewmate_id}"), str::to_string);
    let mut fields = json!({
        "task_id": task, "name": name, "reason": why.code, "rule": why.args.get("rule"),
    });
    // What an agent can make up at will (a name that is not there, a task that is not running) is counted per task, 50 lines
    // in a window. A refusal by a rule, a revoke or a pause is the owner's to look for: written when first made for the
    // task, the name and the rule, and then at its 10th, 100th, ... repeat, so a loop on `secret exec` leaves a bounded trace.
    if matches!(why.code, UNKNOWN | NO_TASK) {
        match hub.crew.secrets.denied_line(&key, now) {
            Some(true) => {}
            Some(false) => {
                fields = json!({
                    "task_id": task, "name": "*", "reason": "crew.secret.denied_capped",
                    "note": format!("more than {MAX_DENIED_LINES} refusals for this task: the next ones are not written"),
                });
            }
            None => return,
        }
    } else {
        let rule = why.args.get("rule").and_then(Value::as_str).unwrap_or("");
        let n = hub
            .crew
            .secrets
            .denied_repeats(&format!("{key}|{name}|{}|{rule}", why.code), now);
        let is_power_of_ten = 10usize.pow(n.ilog10()) == n;
        if n > 1 && !is_power_of_ten {
            return;
        }
        if n > 1 {
            fields["count"] = json!(n);
        }
    }
    hub.crew
        .audit
        .record(Some(crewmate_id), "secret_denied", fields);
}

/// What an engine needs to sign in among the secrets a turn of `crewmate` would get in its environment, and nothing else:
/// for a question asked with no tools (`runner::side`). Each is a read like any other (the policy, a lease of `task`, a
/// line in the audit), but nobody is asked: one the policy holds or denies is not handed out.
pub(crate) fn engine_sign_in(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task: &str,
    engine: &str,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if hub.crew.may_start(crewmate_id).is_err() {
        return env;
    }
    let pane_key = pane::key(crewmate_id, task);
    for name in hub.crew.store.secret_env_names(crewmate_id) {
        if !crate::crew::engine_login::signs_in(engine, &name) {
            continue;
        }
        let Lookup::Found(found) = hub.crew.store.lookup_secret(crewmate_id, &name) else {
            continue;
        };
        if found.delivery != Delivery::Env {
            continue;
        }
        let payload = json!({
            "tool_name": TOOL,
            "tool_input": {"path": name, "name": name, "via": Via::SignIn.as_str()},
        });
        let rule = match approval::classify_pane(hub, &pane_key, &payload) {
            Auto::Allow(_) => None,
            Auto::Rule(hit) if hit.effect == Effect::Allow => Some(hit.id),
            _ => {
                let why = denied(&name, None, "the policy does not allow it".to_string());
                deny_line(hub, crewmate_id, Some(task), &name, &why);
                continue;
            }
        };
        let holder = match found.owner {
            "group" => hub.crew.store.group_id_of(crewmate_id).unwrap_or_default(),
            _ => crewmate_id.to_string(),
        };
        let now = hub.crew.audit.now();
        let read = record_read(
            hub,
            Lease {
                id: String::new(),
                crewmate: crewmate_id.to_string(),
                task: task.to_string(),
                name: name.clone(),
                scope: found.owner,
                holder,
                issued_at: now,
                expires_at: now + hub.crew.policy.grant_ttl().as_secs(),
            },
            &found.value,
            (Via::SignIn, found.delivery, rule.as_deref()),
            || Ok(()),
        );
        if let Ok(issued) = read {
            env.insert(name, issued.value);
        }
    }
    env
}

/// Hand out the secret `name` to crewmate `crewmate_id`'s task `pane_key` names. Every failure is a coded refusal and
/// a `secret_denied` line; a success is a `secret_read` line already on disk.
pub(crate) async fn issue(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    pane_key: &str,
    name: &str,
    via: Via,
) -> Result<Issued, Coded> {
    let task = match live_task(hub, crewmate_id, pane_key) {
        Ok(t) => t,
        Err(e) => {
            deny_line(hub, crewmate_id, None, name, &e);
            return Err(e);
        }
    };
    let mut result = issue_for(hub, crewmate_id, pane_key, &task, name, via).await;
    if let Err(e) = &mut result {
        deny_line(hub, crewmate_id, Some(&task), name, e);
        // What the owner can change: a value to give, a revoke to lift, a rule. A pause or a fault is not one.
        if matches!(e.code, UNKNOWN | REVOKED | DENIED | PRINT_NOT_ALLOWED)
            && let Some(stop) = crate::crew::refusals::note(
                hub,
                crewmate_id,
                &task,
                NeedKind::Secret,
                name,
                None,
                TOOL,
            )
        {
            e.message = format!("{} {stop}", e.message);
        }
    }
    result
}

async fn issue_for(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    pane_key: &str,
    task: &str,
    name: &str,
    via: Via,
) -> Result<Issued, Coded> {
    if hub.crew.may_start(crewmate_id).is_err() {
        return Err(paused());
    }
    let crewmate = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_err(|_| no_task())?;
    let found = match hub.crew.store.lookup_secret(crewmate_id, name) {
        Lookup::Found(f) => Some(f),
        Lookup::Revoked => return Err(revoked(name)),
        Lookup::Unknown => None,
    };
    let Some(found) = found else {
        // A name the GitHub App answers when the crewmate has no secret of its own.
        if matches!(name, "GITHUB_TOKEN" | "GH_TOKEN")
            && let Some(repo) = crate::crew::github::app::project_repo(hub, crewmate_id)
        {
            return issue_github(hub, crewmate_id, pane_key, task, &repo, via).await;
        }
        return Err(unknown(name));
    };
    if via == Via::Get && !found.allow_print {
        return Err(print_not_allowed(name));
    }
    let rule = authorize(hub, &crewmate.agent, pane_key, name, via).await?;
    // The secret may have been revoked while a held card waited for the owner.
    if matches!(
        hub.crew.store.lookup_secret(crewmate_id, name),
        Lookup::Revoked | Lookup::Unknown
    ) {
        return Err(revoked(name));
    }
    let now = hub.crew.audit.now();
    let expires_at = now + hub.crew.policy.grant_ttl().as_secs();
    let holder = match found.owner {
        "group" => hub.crew.store.group_id_of(crewmate_id).unwrap_or_default(),
        _ => crewmate_id.to_string(),
    };
    record_read(
        hub,
        Lease {
            id: String::new(),
            crewmate: crewmate_id.to_string(),
            task: task.to_string(),
            name: name.to_string(),
            scope: found.owner,
            holder,
            issued_at: now,
            expires_at,
        },
        &found.value,
        (via, found.delivery, rule.as_deref()),
        // Looked at again once the lease is in the book (a read held for the owner can wait a long while): a revoke that
        // lands from here on ends it (`end_secret`), one that landed before, and the end of its task, are seen here.
        || {
            live_task(hub, crewmate_id, pane_key)?;
            match hub.crew.store.lookup_secret(crewmate_id, name) {
                Lookup::Revoked | Lookup::Unknown => Err(revoked(name)),
                Lookup::Found(_) => Ok(()),
            }
        },
    )
}

/// An installation token of the GitHub App for `repo`, as a lease: decided by the same rules (the secret is named
/// `github:<owner>/<repo>`), audited with the task, scrubbed in every output while it lives and for a margin after.
pub(crate) async fn issue_github(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    pane_key: &str,
    task: &str,
    repo: &str,
    via: Via,
) -> Result<Issued, Coded> {
    use crate::crew::github::app::TokenError;
    let name = format!("github:{repo}");
    if hub.crew.may_start(crewmate_id).is_err() {
        return Err(paused());
    }
    if via == Via::Get {
        return Err(print_not_allowed(&name));
    }
    let crewmate = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_err(|_| no_task())?;
    let rule = authorize(hub, &crewmate.agent, pane_key, &name, via).await?;
    let token = hub.crew.github_app.token_for(repo).await.map_err(|e| {
        let code = match &e {
            TokenError::NoApp | TokenError::NotCovered(_) => UNKNOWN,
            TokenError::Failed(_) => UNAVAILABLE,
        };
        Coded::new(code, json!({"name": name}), e.to_string())
    })?;
    let now = hub.crew.audit.now();
    // The token's own life, less the margin the cache refreshes it by, and never longer than a lease may be.
    let ttl = hub.crew.policy.grant_ttl().as_secs();
    let expires_at = (token.expires_at.max(0) as u64)
        .saturating_sub(super::github::app::REFRESH_MARGIN_SECS as u64)
        .min(now + ttl)
        .max(now + 1);
    record_read(
        hub,
        Lease {
            id: String::new(),
            crewmate: crewmate_id.to_string(),
            task: task.to_string(),
            name,
            scope: "github",
            holder: String::new(),
            issued_at: now,
            expires_at,
        },
        &token.value,
        (via, Delivery::Lease, rule.as_deref()),
        || live_task(hub, crewmate_id, pane_key).map(|_| ()),
    )
}

/// The MCP tool `secrets` as `tools/list` answers it.
pub(crate) fn tool_schema() -> Value {
    json!({
        "name": "secrets",
        "description": "The secrets you may use, by name: never a value. `delivery: env` ones are already in your environment. A `lease` one is not: hand it to the command that needs it with `atlas crew secret exec --env VAR=NAME -- <command>` (the value is only in that command's environment, the read is audited with this task and ends with it). `allow_print: true` means the owner lets you print it with `atlas crew secret get NAME`; otherwise do not try to read it into the conversation.",
        "inputSchema": {"type": "object", "properties": {}}
    })
}

/// What the task's prompt says about the secrets it may use, `""` when it has no leased one (a crewmate with none gets
/// the prompt it always got). The owner's descriptions are the owner's text; the names are environment variable names.
pub(crate) fn prompt_note(hub: &Hub, crewmate_id: &str) -> String {
    let leased: Vec<_> = hub
        .crew
        .store
        .visible_secrets(crewmate_id)
        .into_iter()
        .filter(|s| s.delivery == Delivery::Lease)
        .collect();
    if leased.is_empty() {
        return String::new();
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "atlas".into());
    let list = leased
        .iter()
        .map(|s| {
            let mut one = s.name.clone();
            if let Some(d) = &s.description {
                one.push_str(&format!(" ({d})"));
            }
            if s.allow_print {
                one.push_str(&format!(
                    " [may be printed: {exe} crew secret get {}]",
                    s.name
                ));
            }
            one
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "Secrets are not in your environment. To use one, give it to the command that needs it: \
         `{exe} crew secret exec --env VAR=NAME -- <command>` (the value exists only in that command's environment; \
         never print or write it down). Each read is audited with this task and ends with it. Available: {list}.\n"
    )
}

/// hostd read a crewmate's secret for its own work on the owner's behalf (the hosted voice engine's key, the crewmate's own
/// `GITHUB_TOKEN` for a clone): not a lease, never refused by a rule, but written, so "who read this" has no gaps.
pub(crate) fn audit_hostd(hub: &Hub, crewmate_id: &str, name: &str, purpose: &str) {
    hub.crew.audit.record(
        Some(crewmate_id),
        "secret_read",
        json!({"name": name, "declared_via": "hostd", "purpose": purpose}),
    );
}

/// Whether the crewmate carries a `GITHUB_TOKEN` of its own (a revoked one counts: nothing else answers for it).
pub(crate) fn has_own_github_token(hub: &Hub, crewmate_id: &str) -> bool {
    !matches!(
        hub.crew.store.lookup_secret(crewmate_id, "GITHUB_TOKEN"),
        Lookup::Unknown
    )
}

/// Whether the crewmate's own `GITHUB_TOKEN` was revoked: then it has no GitHub credential, and nobody else's is used.
pub(crate) fn github_token_revoked(hub: &Hub, crewmate_id: &str) -> bool {
    matches!(
        hub.crew.store.lookup_secret(crewmate_id, "GITHUB_TOKEN"),
        Lookup::Revoked
    )
}

/// The crewmate's own `GITHUB_TOKEN`, for hostd to ask GitHub which account it commits as; written to the audit.
pub(crate) fn github_token_for_identity(hub: &Hub, crewmate_id: &str) -> Option<String> {
    match hub.crew.store.lookup_secret(crewmate_id, "GITHUB_TOKEN") {
        Lookup::Found(f) => {
            audit_hostd(hub, crewmate_id, "GITHUB_TOKEN", "identity");
            Some(f.value)
        }
        _ => None,
    }
}

/// [`CrewStore::git_for_checkout`] that records the crewmate's own `GITHUB_TOKEN` going to a git process of hostd's.
pub(crate) fn git_for_checkout(
    hub: &Hub,
    crewmate_id: &str,
    dir: &std::path::Path,
) -> crate::crew::gitrun::Git {
    let git = hub.crew.store.git_for_checkout(crewmate_id, dir);
    if git.has_own_token() {
        audit_hostd(hub, crewmate_id, "GITHUB_TOKEN", "checkout");
    }
    git
}

/// The lease, its line in the audit (on disk before this returns, or the read is refused) and the scrub of its value.
pub(crate) fn record_read(
    hub: &Arc<Hub>,
    lease: Lease,
    value: &str,
    (via, delivery, rule): (Via, Delivery, Option<&str>),
    still_allowed: impl FnOnce() -> Result<(), Coded>,
) -> Result<Issued, Coded> {
    let lease = hub.crew.secrets.add(lease.issued_at, lease);
    if let Err(e) = still_allowed() {
        hub.crew.secrets.drop_lease(&lease.id);
        return Err(e);
    }
    // Scrubbed from the moment it exists, before any output can carry it.
    hub.crew.audit.note_minted(
        &lease.crewmate,
        &lease.name,
        value,
        lease.expires_at + MARGIN_S,
    );
    let mut line = json!({
        "task_id": lease.task,
        "name": lease.name,
        "scope": lease.scope,
        "lease": lease.id,
        "declared_via": via.as_str(),
        "delivery": delivery.as_str(),
        "ttl_s": lease.expires_at - lease.issued_at,
    });
    if let Some(r) = rule {
        line["rule"] = Value::from(r);
    }
    if hub
        .crew
        .audit
        .record_checked(Some(&lease.crewmate), "secret_read", line)
        .is_err()
    {
        hub.crew.secrets.drop_lease(&lease.id);
        return Err(audit_failed(&lease.name));
    }
    Ok(Issued {
        value: value.to_string(),
        lease: lease.id,
        expires_at: lease.expires_at,
    })
}
