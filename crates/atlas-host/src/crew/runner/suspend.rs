//! A held tool call that ends the run and lets the engine session continue after the answer (#712, R15).
//!
//! The live wait of `approval::decide` lasts `approvals.suspend_after_s` (120 s by default; none when nobody can answer
//! now). After that the call is **suspended**: [`begin`] answers the engine's hook with a deny that stops the turn (claude's
//! `interrupt`, omp's abort), parks the prompt in `approvals::State`, and the turn ends. The runner then calls
//! [`after_turn`]: the task is stored `waiting_action` with a [`TaskAction::Approval`] card (the call, what held it, the engine
//! session pin, the expiry), the agent slot goes back, and a [`watch`] task (a future, not a process) waits for the answer.
//!
//! Nothing runs while it waits, and the crewmate's other tasks run (each in a work tree of its own; a crewmate that has only
//! one tree, no Git project, holds its queue, [`hold_queue`]). The answer, or the policy changing under the call, settles it:
//! the card gets its `decision`, the task goes back to the **head** of its crewmate's queue, and the next turn is
//! [`resume_from_card`]: the engine's own `--resume` on the pinned session, a prompt that says what the owner decided, and for
//! an allow a one-shot ticket (`approval::Ticket`) so exactly that call, held by the same rule, passes `decide` again.
//!
//! The call is decided again when the owner answers: a `deny` rule wins over a day-old allow, a call another rule holds now
//! asks again. An unanswered call ends the task `failed` with `crew.approval.expired` after `approvals.expires_hours`.
//! A restart loses nothing: the card is the record, [`reopen_all`] announces the prompts again with the same request ids.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::outcome::{audit_task, broadcast_task, finish_task, persist};
use crate::agents::{Answer, ApproveScope, Prompt};
use crate::crew::actor::Actor;
use crate::crew::approval::{self, Auto, Reply, Ticket};
use crate::crew::approval_records::{self, EventFields, Held};
use crate::crew::engine;
use crate::crew::policy::Effect;
use crate::crew::run_events::RunEvent;
use crate::crew::store::{
    ApprovalCard, ApprovalDecision, Crewmate, CrewmateSession, ProjectRef, SessionPin, Task,
    TaskAction, TaskState, WaitingOn,
};
use crate::crew::{events, now_s, pane};
use crate::server::Hub;

/// The most a held call's input may weigh to be stored in the card: a larger call keeps the live wait.
const MAX_INPUT: usize = 256 * 1024;
/// How long the engine has to end the turn itself before hostd kills it.
pub(crate) const GRACE: Duration = Duration::from_secs(10);

/// What the engine reads as the reason of the deny that ends its run.
pub(crate) const PAUSED_MESSAGE: &str = "Suspended: this call is held for the owner and your run is ending. Stop now; do not retry it or work around it. You will be told what the owner decided when the task continues.";

/// `Task::error_code` of a task whose held call nobody answered in time.
pub(crate) const CODE_EXPIRED: &str = "crew.approval.expired";
/// The stable name of a card of a suspended call.
pub(crate) const CODE_SUSPENDED: &str = "crew.approval.suspended";
/// `Task::error_code` of a task whose engine session could not be found again.
pub(crate) const CODE_NO_SESSION: &str = "crew.approval.session_gone";

/// A held call, as `decide` has it when the live wait ends.
pub(crate) struct Call {
    pub crewmate_id: String,
    pub task_id: String,
    pub payload: Value,
    pub req: String,
    pub action_hash: String,
    pub rail: Option<String>,
    /// The rule that held it as the event carries it (`{id, label, reason, scope}`).
    pub rule: Option<Value>,
    pub rule_id: Option<String>,
    pub created_at: u64,
    pub expires_at: u64,
    /// Nobody could answer when it was held.
    pub nobody: bool,
}

/// A call that ended its turn, waiting in `approvals::State` for the runner to park the task.
pub(crate) struct Suspension {
    call: Call,
    prompt: Prompt,
    /// When the turn that was cut began (unix ms), for the check of a session its gate named.
    turn_started_ms: Option<u64>,
}

/// Whether a call of `task_id` may be decided now. A headless engine's calls come from its turn: a task of the crewmate that has no
/// turn (`turn_cancels`) is not making calls. The hook token of a crewmate opens the decision route for
/// **any** pane of it, so without this a command of one task could post a call under the pane of another (one that is
/// suspended, parked or queued) and have it suspended, answered or paid for with that task's ticket. A crewmate with no engine
/// (a terminal agent) has no turn to look for, and a pane of no task holds nothing a ticket or a suspension could touch.
pub(crate) fn turn_is_live(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    let engine = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .is_ok_and(|c| c.engine.is_some());
    !engine || hub.crew.turn_cancels.lock().contains_key(task_id)
}

/// [`turn_is_live`] and the call comes from that turn: it presents the turn's own secret (`engine::TurnCancel::for_turn`, given
/// to its engine and MCP server only). The crewmate's hook token opens the route for every pane of the crewmate, so a command of
/// a sibling task that is running too cannot be told from the turn without it. A turn registered with no secret (a test's) needs
/// none. [INFERENCE] A sibling of the same Linux user can read another process's environment unless the host restricts it
/// (`ptrace_scope`, `hidepid`): binding the hook call to the process (#972) is the stronger layer.
pub(crate) fn turn_is_calling(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    presented: Option<&str>,
) -> bool {
    if !turn_is_live(hub, crewmate_id, task_id) {
        return false;
    }
    let cancel = hub.crew.turn_cancels.lock().get(task_id).cloned();
    match cancel.as_ref().and_then(|c| c.secret()) {
        Some(secret) => crate::crew::store::constant_time_eq(
            secret.as_bytes(),
            presented.unwrap_or_default().as_bytes(),
        ),
        None => true,
    }
}

/// May a held call of `pane`'s task end the run? Only a headless engine that resumes its sessions (`suspend` in
/// `data/agents.json`), asked through its own hook, with a call small enough to keep whole.
pub(crate) fn can_suspend(hub: &Hub, agent: &str, pane: &str, payload: &Value) -> bool {
    let Some(c) = pane::crewmate_id(pane).and_then(|id| hub.crew.store.load_crewmate(id).ok())
    else {
        return false;
    };
    let Some(e) = &c.engine else {
        return false;
    };
    e.kind == agent
        && engine::suspends(&e.kind)
        && payload["tool_input"].to_string().len() <= MAX_INPUT
        && approval::task_of(hub, pane).is_some()
        && pane::task_id(pane, &c.id).is_some_and(|t| {
            turn_is_live(hub, &c.id, t)
                && hub
                    .crew
                    .store
                    .task(&c.id, t)
                    .is_some_and(|t| t.state == TaskState::Running)
        })
}

/// The live wait of `call` is over and its run ends: remember it for the runner, tell the engine to stop. The reply is what
/// the hook answers.
pub(crate) fn begin(hub: &Arc<Hub>, call: Call, prompt: Prompt) -> Reply {
    let tool = call.payload["tool_name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (crewmate_id, task_id, req) = (
        call.crewmate_id.clone(),
        call.task_id.clone(),
        call.req.clone(),
    );
    let engine_kind = hub
        .crew
        .store
        .load_crewmate(&crewmate_id)
        .ok()
        .and_then(|c| c.engine.map(|e| e.kind))
        .unwrap_or_default();
    let after_ms = now_s().saturating_sub(call.created_at) * 1000;
    let turn_started_ms = hub
        .crew
        .turn_cancels
        .lock()
        .get(&task_id)
        .map(|c| c.started_ms());
    let why = if call.nobody {
        "nobody_can_answer"
    } else {
        "timeout_live"
    };
    let rule = call.rule_id.clone();
    let hash = call.action_hash.clone();
    let (created_at, expires_at) = (call.created_at, call.expires_at);
    let record = |kind: &str, f: Value| hub.crew.audit.record(Some(&crewmate_id), kind, f);
    let h = Held {
        id: &req,
        task: &task_id,
        tool: &tool,
        action_hash: &hash,
        rule: rule.as_deref(),
        created_at,
        expires_at,
        reasked_of: None,
    };
    if !hub.crew.approvals.try_suspend(
        &task_id,
        Suspension {
            call,
            prompt,
            turn_started_ms,
        },
    ) {
        // Another call of this turn suspended it first: this one is made again after the resume.
        hub.agents.forget(&req);
        approval_records::expired(&hub.crew.store, &crewmate_id, &h, "superseded");
        return Reply::suspended(PAUSED_MESSAGE.to_string());
    }
    approval_records::suspended(&hub.crew.store, &crewmate_id, &h, &engine_kind);
    record(
        "approval_suspended",
        json!({"task_id": task_id, "req": req, "tool": tool, "action_hash": hash, "rule": rule,
               "engine": engine_kind, "after_ms": after_ms, "why": why}),
    );
    hub.agents.mark_suspended(&req);
    // The engine ends the turn itself (claude on `interrupt`, omp on the abort the turn sends when asked); the kill is
    // for one that does not. codex and opencode never do (their hook and plugin can only deny the call, and the model goes on
    // to spend a request on it): their tree is killed now, and the session they printed first is what resumes.
    let cancel = hub.crew.turn_cancels.lock().get(&task_id).cloned();
    if let Some(cancel) = cancel {
        cancel.stop();
        if engine::ends_its_own_turn(&engine_kind) {
            tokio::spawn(async move {
                tokio::time::sleep(GRACE).await;
                cancel.fire();
            });
        } else {
            cancel.fire();
        }
    }
    Reply::suspended(PAUSED_MESSAGE.to_string())
}

/// The session an opencode call names for itself (`session_id` of its plugin's payload) when the stream printed none, if it is this
/// turn's own. The payload comes from the crewmate's process, so a task could name a session of another and have hostd resume
/// that conversation for it. It is taken only when
/// - it has the shape of an opencode session id, which says when opencode created it (`opencode::session_created_ms36`; an
///   unreadable id is refused, so an opencode that changes its ids fails closed, and `engines-real` runs this path),
/// - it was created after this turn began and before the call (a session that existed before the turn is not this turn's), and
/// - no other task has it: not as a pin of another card of the crewmate, not as the crewmate's stored session, and not as the
///   session a live turn of any task printed (a task that runs at the same time).
///
/// Not covered, said so: a session another task of the crewmate finished and did not pin or store, created after this turn began.
pub(crate) fn gate_named_session(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    call: &Call,
    turn_started_ms: Option<u64>,
) -> Result<String, &'static str> {
    let id = call.payload["session_id"]
        .as_str()
        .ok_or("not_named")?
        .to_string();
    let start = turn_started_ms.ok_or("no_turn")?;
    if !engine::opencode::session_created_within(
        &id,
        start,
        call.created_at.saturating_mul(1000) + 5_000,
    ) {
        return Err("not_created_in_this_turn");
    }
    let live_elsewhere = hub
        .crew
        .turn_cancels
        .lock()
        .iter()
        .any(|(t, c)| t != task_id && c.printed_session().as_deref() == Some(id.as_str()));
    let mut pinned_elsewhere = false;
    hub.crew.store.scan_tasks(crewmate_id, |t| {
        if t.id != task_id
            && matches!(&t.action, Some(TaskAction::Approval(c)) if c.session.id.as_deref() == Some(id.as_str()))
        {
            pinned_elsewhere = true;
        }
    });
    let stored = hub
        .crew
        .store
        .session_stored_by_other(crewmate_id, task_id, &id);
    let finished_elsewhere = hub
        .crew
        .approvals
        .turn_session_is_another_tasks(task_id, &id);
    if live_elsewhere || pinned_elsewhere || stored || finished_elsewhere {
        return Err("another_tasks_session");
    }
    Ok(id)
}

/// What the end of a turn was.
pub(super) enum After {
    /// An ordinary end: the caller goes on.
    No,
    /// The task is parked on its card; nothing more runs for it now (and it did not finish).
    Parked,
    /// The run ended at a held call that could not be suspended: the task failed.
    Ended,
}

/// The turn of `task` ended. When it ended at a held call (`decide` stopped it), park the task. `slot` goes back.
pub(super) async fn after_turn(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    slot: &mut Option<super::slots::Slot>,
) -> After {
    // Taken after every turn, so one that did not suspend leaves nothing behind.
    let turn_session = hub.crew.approvals.take_turn_session(&task.id);
    let Some(s) = hub.crew.approvals.take_suspension(&task.id) else {
        return After::No;
    };
    drop(slot.take());
    let Suspension {
        call,
        prompt,
        turn_started_ms,
    } = s;
    let tool = call.payload["tool_name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let kind = crewmate
        .engine
        .as_ref()
        .map(|e| e.kind.clone())
        .unwrap_or_default();
    // The session of the turn that was suspended, as that turn returned it: never what the crewmate's file says now (another
    // of its tasks may have saved over it), and none when the turn did not return one (the engine was killed).
    let session = turn_session.unwrap_or_default();
    let mut refused = None;
    let mut pin = SessionPin {
        engine: kind,
        id: session.session_id.clone(),
        file: session.session_file.clone(),
    };
    // An opencode that hostd cut before its first event reached it returned none, but its plugin named the session the call is
    // of (#1139). That name comes from the crewmate's own process, so it is only taken when it is this turn's own session
    // and nobody else's ([`gate_named_session`]).
    if pin.id.is_none() && pin.file.is_none() && pin.engine == "opencode" {
        match gate_named_session(hub, &crewmate.id, &task.id, &call, turn_started_ms) {
            Ok(id) => pin.id = Some(id),
            Err(why) => refused = Some(why),
        }
    }
    if pin.id.is_none() && pin.file.is_none() {
        // The engine's session is unknown: nothing to continue. The call is denied and the task ends by name.
        hub.agents.forget(&call.req);
        approval_records::expired(
            &hub.crew.store,
            &crewmate.id,
            &Held {
                id: &call.req,
                task: &task.id,
                tool: &tool,
                action_hash: &call.action_hash,
                rule: call.rule_id.as_deref(),
                created_at: call.created_at,
                expires_at: call.expires_at,
                reasked_of: None,
            },
            if refused.is_some() {
                "session_refused"
            } else {
                "no_session"
            },
        );
        if let Some(why) = refused {
            hub.crew.audit.record(
                Some(&crewmate.id),
                "approval_session_refused",
                json!({"task_id": task.id, "req": call.req, "engine": pin.engine, "why": why}),
            );
        }
        task.action = None;
        task.error_code = Some(CODE_NO_SESSION.to_string());
        finish_task(
            hub,
            crewmate,
            task,
            Err(atlas_i18n::t_in!(
                hub.crew.telegram.lang(),
                "cmd_hostd_approval_session_gone"
            )),
            vec![],
        );
        return After::Ended;
    }
    // The session is the task's own (`sessions/<task>.json`): the next task of this crewmate starts its own, not a half-done one.
    let holds_queue = !matches!(crewmate.project, Some(ProjectRef::Git { .. }));
    let tree = tree_state(hub, crewmate, &task.id, &call.payload["tool_input"]).await;
    let action = TaskAction::Approval(Box::new(ApprovalCard {
        req: call.req.clone(),
        tool: tool.clone(),
        tool_input: call.payload["tool_input"].clone(),
        action_hash: call.action_hash.clone(),
        rail: call.rail.clone(),
        rule: call.rule.clone(),
        created_at: call.created_at,
        suspended_at: now_s(),
        expires_at: call.expires_at,
        session: pin,
        tree,
        holds_queue,
        decision: None,
        code: CODE_SUSPENDED.to_string(),
        reason: "A tool call waits for the owner's answer and nothing runs meanwhile; the task continues when it is answered."
            .to_string(),
    }));
    let wait = WaitingOn::approval(&call.req);
    task.state = TaskState::WaitingAction;
    task.action = Some(action.clone());
    task.waiting_for = None;
    task.run.waiting_on = Some(wait.clone());
    // The state, the card and what it waits on are one write, so no client sees a parked task that waits on nothing (the
    // runner's own copy of the task does not carry `waiting_on`: the hook route wrote it).
    let stored = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        t.state = TaskState::WaitingAction;
        t.action = Some(action.clone());
        t.waiting_for = None;
        t.run.waiting_on = Some(wait);
        Ok(())
    });
    match stored {
        Ok(Some((t, ()))) => hub.broadcast_task(&crewmate.id, &t),
        _ => {
            let _ = persist(hub, &crewmate.id, task);
            broadcast_task(hub, &crewmate.id, task);
        }
    }
    if holds_queue {
        super::hold_queue(hub, &crewmate.id, &task.id);
    }
    // The repository's rules and the task's own worktree stay while it waits (see `release_kept`).
    hub.crew.approvals.keep(&task.id);
    // Nobody saw the live prompt: tell the owner through the one notification path.
    if call.nobody {
        crate::crew::notify::notify(
            hub,
            crate::crew::notify::Report::parked(&crewmate.id, &crewmate.name, task, &action),
        );
    }
    match hub.crew.hub_arc() {
        Some(h) => spawn_watch(h, crewmate.id.clone(), task.id.clone(), prompt),
        None => hub.agents.forget(&call.req),
    }
    After::Parked
}

/// The state of the task's Git work tree: `<HEAD>:<hash of its contents>`. hostd hashes the contents of
/// - every file `git diff --name-only HEAD` lists (what tracked files hold, staged or not),
/// - every untracked file that is not ignored,
/// - the files marked `skip-worktree` or `assume-unchanged`, which git never diffs (a sparse checkout has them by design), and
/// - the files the call itself names (the paths of its input, and the words of its command), ignored files included: a
///   `.gitignore` of `*` hides every untracked file from the lists above, but not `run.sh` from the call that runs it.
///
/// It reads the files itself (`hash-object` is not a subcommand of the helper that runs git as the crewmate, and a changed file of
/// any size is hashed, where a whole binary diff is cut at the helper's 64 MiB), without following a link, on a blocking thread, and
/// within a budget ([`MAX_FILES`] files, [`MAX_TOTAL`] bytes). A path git lists that is not a plain path under the tree, a state past
/// the budget and one that cannot be computed are no state: they give a value that never equals another, so the allow is void and the
/// call is asked again (a tree of that size asks again every time: the cost of failing closed). `None` only for a task with no Git
/// tree (a folder, no project).
///
/// Not covered, said so: ignored files the call does not name (`node_modules`, `.env`), the shared `.git` (hooks, config), anything
/// outside the tree, and the few milliseconds between the hook's answer and the tool running (a sibling of the same user can swap a
/// file in that window). When hostd runs git itself it turns `core.fsmonitor` and `core.untrackedCache` off; as the crewmate's user
/// the helper takes no `-c`, and a `.git/config` the crewmate could write is the existing limit of that trust boundary.
pub(crate) async fn tree_state(
    hub: &Hub,
    crewmate: &Crewmate,
    task_id: &str,
    input: &Value,
) -> Option<String> {
    if !matches!(crewmate.project, Some(ProjectRef::Git { .. })) {
        return None;
    }
    let dir = approval::work_dir_of(hub, crewmate, Some(task_id));
    match hashed_tree(hub, &dir, input).await {
        Some(state) => Some(state),
        None => Some(format!("unverified:{}", crate::paths::new_id())),
    }
}

/// Bytes of a file that are read to hash it; a larger one counts by its size and time.
pub(crate) const MAX_HASHED: u64 = 8 * 1024 * 1024;
/// Files, and bytes read, one state may cost.
pub(crate) const MAX_FILES: usize = 5_000;
pub(crate) const MAX_TOTAL: u64 = 256 * 1024 * 1024;

async fn hashed_tree(hub: &Hub, dir: &std::path::Path, input: &Value) -> Option<String> {
    let git = hub.crew.store.git_in(dir);
    // hostd's own git does not trust the repository's config for what it only reads; the helper takes no `-c`.
    let plain: &[&str] = if git.is_crewmate() {
        &[]
    } else {
        &[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ]
    };
    let run = |args: &'static [&'static str]| git_text(&git, dir, plain, args);
    let head = run(&["rev-parse", "HEAD"]).await?;
    // `S` skip-worktree, lower case assume-unchanged: git does not look at those files, so `git diff` cannot vouch for them.
    let flags = run(&["ls-files", "-v", "-z"]).await?;
    let hidden = flags
        .split('\0')
        .filter(|e| {
            e.chars()
                .next()
                .is_some_and(|t| t == 'S' || t.is_ascii_lowercase())
        })
        .filter_map(|e| e.get(2..));
    let changed = run(&["diff", "--name-only", "-z", "--no-renames", "HEAD"]).await?;
    let untracked = run(&["ls-files", "-z", "-o", "--exclude-standard"]).await?;
    let listed: Vec<String> = changed
        .split('\0')
        .chain(untracked.split('\0'))
        .chain(hidden)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    // What git lists is the tree's own paths: anything else (`..`, an absolute path) is not read.
    if !listed.iter().all(|p| is_plain(p)) {
        return None;
    }
    let (dir, input) = (dir.to_path_buf(), input.clone());
    // Reading files is blocking work, and a tree can hold any number of them: never on a worker of the runtime.
    let digest = tokio::task::spawn_blocking(move || digest_all(&dir, listed, &input))
        .await
        .ok()??;
    Some(format!("{}:{digest}", head.trim()))
}

/// A path of plain parts only: no `..`, no root, nothing empty.
pub(crate) fn is_plain(p: &str) -> bool {
    !p.is_empty()
        && std::path::Path::new(p)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Test seam: runs where the tree's files are about to be read, so a test can ask the runtime for work from there.
#[cfg(test)]
pub(crate) static TEST_WHILE_HASHING: crate::crew::test_scope::PerRuntime<
    std::sync::Arc<dyn Fn() + Send + Sync>,
> = crate::crew::test_scope::PerRuntime::new();

/// The digest of `files` and of the files the call names, under [`MAX_FILES`] and [`MAX_TOTAL`] (`None` past them).
pub(crate) fn digest_all(
    dir: &std::path::Path,
    mut files: Vec<String>,
    input: &Value,
) -> Option<String> {
    use sha2::{Digest, Sha256};
    #[cfg(test)]
    if let Some(f) = TEST_WHILE_HASHING.get() {
        f();
    }
    files.extend(named_files(dir, input));
    files.sort();
    files.dedup();
    if files.len() > MAX_FILES {
        return None;
    }
    let mut left = MAX_TOTAL;
    let mut h = Sha256::new();
    for rel in &files {
        h.update(b"\0");
        h.update(rel.as_bytes());
        h.update(b"\0");
        h.update(file_digest(dir, rel, &mut left)?);
    }
    Some(hex::encode(&h.finalize()[..12]))
}

/// `git <plain> <args>` in `dir`: its output, or `None` when it fails.
async fn git_text(
    git: &crate::crew::gitrun::Git,
    dir: &std::path::Path,
    plain: &[&str],
    args: &[&str],
) -> Option<String> {
    let all: Vec<&str> = plain.iter().chain(args).copied().collect();
    crate::crew::project::git_out(git, Some(dir), &all, false)
        .await
        .ok()
}

/// The paths the call names, as plain paths under `dir`: those of its input, and the words of its command or argv (a word that is
/// no file hashes as missing, and costs nothing).
pub(crate) fn named_files(dir: &std::path::Path, input: &Value) -> Vec<String> {
    let mut words: Vec<String> = approval::paths_of(input);
    let mut text: Vec<&str> = vec![];
    if let Some(c) = input["command"].as_str() {
        text.push(c);
    }
    for key in ["argv", "args"] {
        if let Some(list) = input[key].as_array() {
            text.extend(list.iter().filter_map(Value::as_str));
        }
    }
    for t in text {
        words.extend(
            t.split(|c: char| c.is_whitespace() || "&|;<>()'\"`=".contains(c))
                .filter(|w| !w.is_empty() && !w.starts_with('-'))
                .map(str::to_string),
        );
    }
    words
        .into_iter()
        .take(64)
        .filter_map(|w| {
            let path = std::path::Path::new(&w);
            let rel = path.strip_prefix(dir).unwrap_or(path);
            rel.to_str().filter(|r| is_plain(r)).map(str::to_string)
        })
        .collect()
}

/// A digest of one file of the tree: its contents (read without following a link anywhere on the way), the target of a link, or
/// what the file is when it is too large (size, time, inode and change time). `left` is the bytes still to be read. `None` when
/// that runs out, and when a regular file cannot be read: its contents are unknown, so there is no state.
/// No part of the path but the last is ever followed: a directory on the way that is a link hashes as a fixed value, so nothing
/// that a link points at (its size, its time) goes into the hash.
pub(crate) fn file_digest(dir: &std::path::Path, rel: &str, left: &mut u64) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    let parts: Vec<_> = std::path::Path::new(rel).components().collect();
    let mut at = dir.to_path_buf();
    for (n, part) in parts.iter().enumerate() {
        at.push(part);
        // tree-access: the kind of each part of the path, no link followed
        let Ok(meta) = std::fs::symlink_metadata(&at) else {
            h.update(b"missing");
            return Some(h.finalize().into());
        };
        if n + 1 < parts.len() {
            // A directory on the way that is not a real directory is not walked.
            // tree-access: the kind from the lstat above, nothing is opened
            if !meta.is_dir() {
                h.update(b"unread");
                return Some(h.finalize().into());
            }
            continue;
        }
        if meta.file_type().is_symlink() {
            h.update(b"link:");
            // tree-access: the target of a link is only read, never followed
            if let Ok(t) = std::fs::read_link(&at) {
                h.update(t.to_string_lossy().as_bytes());
            }
        // tree-access: the kind from the lstat above, nothing is opened
        } else if meta.is_file() {
            #[cfg(unix)]
            {
                // tree-access: the mode bits from the lstat above
                use std::os::unix::fs::PermissionsExt;
                h.update(meta.permissions().mode().to_le_bytes());
            }
            if meta.len() > MAX_HASHED {
                use std::time::UNIX_EPOCH;
                let nanos = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                h.update(format!("big:{}:{nanos}", meta.len()).as_bytes());
                // Its own inode and change time too: the time can be put back by hand, the change time cannot.
                #[cfg(unix)]
                {
                    // tree-access: the inode and change time from the lstat above
                    use std::os::unix::fs::MetadataExt;
                    h.update(
                        format!(":{}:{}:{}", meta.ino(), meta.ctime(), meta.ctime_nsec())
                            .as_bytes(),
                    );
                }
            } else {
                if *left < meta.len() {
                    return None;
                }
                match crate::crew::spawn::layout::read_bytes_beneath(dir, rel, MAX_HASHED) {
                    Ok(bytes) => {
                        *left -= bytes.len() as u64;
                        h.update(b"file:");
                        h.update(&bytes);
                    }
                    // A regular file that cannot be read (its mode, another user) is a file whose contents are unknown.
                    Err(_) => return None,
                }
            }
        // tree-access: the kind from the lstat above, nothing is opened
        } else if meta.is_dir() {
            h.update(b"dir");
        } else {
            h.update(b"special");
        }
    }
    Some(h.finalize().into())
}

fn spawn_watch(hub: Arc<Hub>, crewmate_id: String, task_id: String, prompt: Prompt) {
    tokio::spawn(async move { watch(hub, crewmate_id, task_id, prompt).await });
}

/// The card of a task that waits suspended, as the store has it.
fn card_of(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<(Task, TaskAction)> {
    let t = hub.crew.store.task(crewmate_id, task_id)?;
    match (&t.state, &t.action) {
        (TaskState::WaitingAction, Some(a)) if matches!(a, TaskAction::Approval(c) if c.decision.is_none()) =>
        {
            let a = a.clone();
            Some((t, a))
        }
        _ => None,
    }
}

/// Wait for the answer of a suspended call, for its expiry and for the policy changing under it. A future, not a process.
async fn watch(hub: Arc<Hub>, crewmate_id: String, task_id: String, mut prompt: Prompt) {
    let mut changes = hub.crew.approvals.subscribe();
    // The rule that decided the call by itself when the policy changed under it: also before this listened (a switch while the
    // turn was ending, an update of hostd).
    let mut woken = card_of(&hub, &crewmate_id, &task_id)
        .and_then(|(task, _)| reclassify(&hub, &crewmate_id, &task, &prompt.req, "none".into()));
    loop {
        let Some((task, TaskAction::Approval(card))) = card_of(&hub, &crewmate_id, &task_id) else {
            // Cancelled or ended meanwhile: nothing waits.
            hub.agents.forget(&prompt.req);
            return;
        };
        let left = card.expires_at.saturating_sub(hub.crew.approvals.now());
        if left == 0 {
            expire(&hub, &crewmate_id, &task, &prompt);
            return;
        }
        tokio::select! {
            a = prompt.answer() => match a {
                Some(a) => match answered(&hub, &crewmate_id, task, &prompt, a, woken.take()) {
                    Next::Done => return,
                    Next::Asked(p) => prompt = p,
                },
                // Taken away: the task was cancelled.
                None => return,
            },
            () = tokio::time::sleep(Duration::from_secs(left)) => {}
            changed = changes.changed() => {
                if changed.is_err() {
                    return;
                }
                let device = changes.borrow_and_update().device.clone();
                woken = reclassify(&hub, &crewmate_id, &task, &prompt.req, device);
            }
        }
    }
}

fn payload_of(tool: &str, input: &Value) -> Value {
    json!({"tool_name": tool, "tool_input": input})
}

/// The mode, the crew's settings, the policy or a grant moved: the call may run, or end, now. The rule that decided, if one.
fn reclassify(
    hub: &Hub,
    crewmate_id: &str,
    task: &Task,
    req: &str,
    device: String,
) -> Option<crate::crew::policy::Hit> {
    let Some(TaskAction::Approval(c)) = &task.action else {
        return None;
    };
    let pane = pane::key(crewmate_id, &task.id);
    let payload = payload_of(&c.tool, &c.tool_input);
    let (allow, source, hit) = match approval::classify_pane(hub, &pane, &payload) {
        Auto::Allow(source) => (true, source, None),
        Auto::Rule(hit) if hit.effect == Effect::Allow => (true, "policy", Some(hit)),
        Auto::Rule(hit) if hit.effect == Effect::Deny => (false, "policy", Some(hit)),
        // The owner put the crewmate in Bypass while the call was suspended.
        Auto::Waived { .. } => (true, "mode", None),
        Auto::AskUser => (false, "mode", None),
        _ => return None,
    };
    hub.agents.resolve(
        req,
        Answer {
            allow,
            by: device,
            scope: ApproveScope::Once,
            comment: None,
            source,
            voice: None,
            hash_bound: false,
        },
    );
    hit
}

enum Next {
    Done,
    /// The call is held by something else now: it asks again, on this prompt.
    Asked(Prompt),
}

/// The audit line every ending of a suspended call leaves (`approval_decision`).
fn audit_decision(
    hub: &Hub,
    crewmate_id: &str,
    task: &Task,
    card: &Card,
    d: &ApprovalDecision,
    hash_bound: Option<bool>,
) {
    let mut f = serde_json::Map::new();
    f.insert("req".into(), json!(card.req));
    f.insert("task_id".into(), json!(task.id));
    f.insert("tool".into(), json!(card.tool));
    f.insert("tool_input".into(), card.input.clone());
    f.insert(
        "decision".into(),
        json!(if d.allow { "allow" } else { "deny" }),
    );
    f.insert("source".into(), json!(d.source));
    f.insert(
        "actor".into(),
        Actor::decision(hub, &d.source, Some(&d.by), d.rule.as_deref()).to_value(),
    );
    if !d.by.is_empty() {
        f.insert("device".into(), json!(d.by));
    }
    f.insert(
        "wait_ms".into(),
        json!(d.at.saturating_sub(card.created_at) * 1000),
    );
    f.insert("suspended".into(), json!(true));
    if let Some(r) = &card.rail {
        f.insert("rail".into(), json!(r));
    }
    if let Some(r) = &d.rule {
        f.insert("rule".into(), json!(r));
    }
    if let Some(c) = &d.comment {
        f.insert("comment".into(), json!(c));
    }
    if let Some(b) = hash_bound {
        f.insert("hash_bound".into(), json!(b));
    }
    hub.crew
        .audit
        .record(Some(crewmate_id), "approval_decision", Value::Object(f));
}

/// The fields of a [`TaskAction::Approval`] a settle needs, copied out.
struct Card {
    req: String,
    tool: String,
    input: Value,
    hash: String,
    rail: Option<String>,
    rule: Option<Value>,
    created_at: u64,
    expires_at: u64,
}

impl Card {
    fn of(a: &TaskAction) -> Option<Self> {
        let TaskAction::Approval(c) = a else {
            return None;
        };
        Some(Self {
            req: c.req.clone(),
            tool: c.tool.clone(),
            input: c.tool_input.clone(),
            hash: c.action_hash.clone(),
            rail: c.rail.clone(),
            rule: c.rule.clone(),
            created_at: c.created_at,
            expires_at: c.expires_at,
        })
    }

    fn rule_id(&self) -> Option<&str> {
        self.rule.as_ref().and_then(|r| r["id"].as_str())
    }

    fn held<'a>(&'a self, task_id: &'a str) -> Held<'a> {
        Held {
            id: &self.req,
            task: task_id,
            tool: &self.tool,
            action_hash: &self.hash,
            rule: self.rule_id(),
            created_at: self.created_at,
            expires_at: self.expires_at,
            reasked_of: None,
        }
    }
}

/// An answer reached the suspended call: decide it again as of now, settle it, queue the task.
fn answered(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task: Task,
    prompt: &Prompt,
    a: Answer,
    woken: Option<crate::crew::policy::Hit>,
) -> Next {
    let Some(card) = task.action.as_ref().and_then(Card::of) else {
        return Next::Done;
    };
    let pane = pane::key(crewmate_id, &task.id);
    let payload = payload_of(&card.tool, &card.input);
    let mut allow = a.allow;
    let mut source = a.source.to_string();
    let mut rule = woken
        .as_ref()
        .map(|h| h.id.clone())
        .or_else(|| card.rule_id().map(str::to_string));
    // A person who allows a call a day later is allowing it under today's rules.
    if a.allow && a.source == "person" {
        let now = approval::classify_pane(hub, &pane, &payload);
        let asks_again = match &now {
            Auto::Rule(hit) if hit.effect == Effect::Deny => {
                allow = false;
                source = "policy".into();
                rule = Some(hit.id.clone());
                false
            }
            Auto::Rule(hit) if hit.effect == Effect::Hold => {
                card.rule_id() != Some(hit.id.as_str())
            }
            Auto::Hold(rail) => card.rail.as_deref() != *rail || card.rule_id().is_some(),
            _ => false,
        };
        if asks_again {
            return ask_again(hub, crewmate_id, &task, prompt, &card, &now, &payload);
        }
    }
    let comment = a
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| c.chars().take(approval::MAX_COMMENT).collect::<String>());
    if allow && a.scope == ApproveScope::Task && card.rail.is_none() && card.rule.is_none() {
        approval::install_grant(hub, &pane, crewmate_id, &card.tool, &card.input, &a.by);
    }
    let decision = ApprovalDecision {
        allow,
        source: source.clone(),
        by: a.by.clone(),
        comment,
        rule: rule.clone(),
        at: hub.crew.approvals.now(),
    };
    audit_decision(
        hub,
        crewmate_id,
        &task,
        &card,
        &decision,
        (a.source == "person").then_some(a.hash_bound),
    );
    approval_records::decided(
        &hub.crew.store,
        crewmate_id,
        &card.held(&task.id),
        if allow { "allow" } else { "deny" },
        &Actor::decision(hub, &source, Some(&a.by), rule.as_deref()),
        (a.source == "person").then_some(a.hash_bound),
    );
    hub.agents.finish(prompt, &Some(a));
    hub.crew.runs.emit_for_task(
        hub,
        crewmate_id,
        &task.id,
        RunEvent::ApprovalResolved {
            req: card.req.clone(),
            decision: if allow { "allow" } else { "deny" }.to_string(),
            source,
        },
    );
    // Decided: the task waits in its crewmate's queue, at the head, to continue (`resume_from_card`).
    let stored = hub.crew.store.update_task(crewmate_id, &task.id, |t| {
        if let Some(TaskAction::Approval(c)) = &mut t.action {
            c.decision = Some(decision.clone());
        }
        t.state = TaskState::Queued;
        t.run.waiting_on = None;
        Ok(())
    });
    super::release_queue(hub, crewmate_id, &task.id);
    if let Ok(Some((t, ()))) = stored {
        hub.broadcast_task(crewmate_id, &t);
        if let Ok(c) = hub.crew.store.load_crewmate(crewmate_id) {
            super::enqueue_front(hub, &c, t);
        }
    }
    Next::Done
}

/// The call the owner allowed is held by something else now: it is asked again, with the same expiry rule.
fn ask_again(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task: &Task,
    prompt: &Prompt,
    card: &Card,
    now: &Auto,
    payload: &Value,
) -> Next {
    let (rail, rule) = match now {
        Auto::Hold(r) => (r.map(str::to_string), None),
        Auto::Rule(h) => (None, Some(h.event())),
        Auto::Allow(_) | Auto::Waived { .. } | Auto::AskUser => (None, None),
    };
    let pane = pane::key(crewmate_id, &task.id);
    let engine_kind = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .ok()
        .and_then(|c| c.engine.map(|e| e.kind))
        .unwrap_or_default();
    let created_at = now_s();
    let expires_at = created_at + hub.crew.policy.approvals().expires.as_secs();
    let hash = card.hash.clone();
    let opened = hub.agents.open_as(
        None,
        &pane,
        &engine_kind,
        payload,
        true,
        rail.as_deref(),
        rule.clone(),
        Some(approval_records::event_fields(&EventFields {
            action_hash: &hash,
            expires_at,
            created_at,
            reasked_of: Some(&card.req),
            suspendable: true,
            suspended: true,
        })),
    );
    let Some(new) = opened else {
        return Next::Done;
    };
    hub.agents.finish(prompt, &None);
    approval_records::expired(
        &hub.crew.store,
        crewmate_id,
        &card.held(&task.id),
        "reclassified",
    );
    let rule_id = rule
        .as_ref()
        .and_then(|r| r["id"].as_str())
        .map(str::to_string);
    let line = Held {
        id: &new.req,
        task: &task.id,
        tool: &card.tool,
        action_hash: &hash,
        rule: rule_id.as_deref(),
        created_at,
        expires_at,
        reasked_of: Some(&card.req),
    };
    approval_records::asked(&hub.crew.store, crewmate_id, &line);
    approval_records::suspended(&hub.crew.store, crewmate_id, &line, &engine_kind);
    hub.crew.audit.record(
        Some(crewmate_id),
        "approval_reasked",
        json!({"task_id": task.id, "req": card.req, "new_req": new.req, "tool": card.tool,
               "why": "held_by_another_rule", "rule": rule_id, "rail": rail}),
    );
    let new_req = new.req.clone();
    let stored = hub.crew.store.update_task(crewmate_id, &task.id, |t| {
        if let Some(TaskAction::Approval(c)) = &mut t.action {
            c.req = new_req.clone();
            c.rail = rail.clone();
            c.rule = rule.clone();
            c.created_at = created_at;
            c.expires_at = expires_at;
        }
        t.run.waiting_on = Some(WaitingOn::approval(&new_req));
        Ok(())
    });
    if let Ok(Some((t, ()))) = stored {
        hub.broadcast_task(crewmate_id, &t);
    }
    Next::Asked(new)
}

/// Nobody answered in time: the call is denied and the task ends, as every unanswered card does.
fn expire(hub: &Arc<Hub>, crewmate_id: &str, task: &Task, prompt: &Prompt) {
    let Some(card) = task.action.as_ref().and_then(Card::of) else {
        return;
    };
    let pane = pane::key(crewmate_id, &task.id);
    approval_records::expired(
        &hub.crew.store,
        crewmate_id,
        &card.held(&task.id),
        "timeout",
    );
    let d = ApprovalDecision {
        allow: false,
        source: "timeout".into(),
        by: String::new(),
        comment: None,
        rule: card.rule_id().map(str::to_string),
        at: hub.crew.approvals.now(),
    };
    audit_decision(hub, crewmate_id, task, &card, &d, None);
    hub.agents.finish(prompt, &None);
    hub.crew.runs.emit_for_task(
        hub,
        crewmate_id,
        &task.id,
        RunEvent::ApprovalResolved {
            req: card.req.clone(),
            decision: "timeout".into(),
            source: "none".into(),
        },
    );
    hub.broadcast(events::approval_unanswered(
        crewmate_id,
        &task.id,
        &card.tool,
    ));
    super::release_queue(hub, crewmate_id, &task.id);
    let Ok(crewmate) = hub.crew.store.load_crewmate(crewmate_id) else {
        return;
    };
    let mut t = task.clone();
    t.action = None;
    t.run.waiting_on = None;
    t.error_code = Some(CODE_EXPIRED.to_string());
    t.ended_because = Some(crate::crew::ended::Ended::new(
        crate::crew::ended::Cause::ApprovalExpired,
        Some(card.tool.clone()),
    ));
    finish_task(
        hub,
        &crewmate,
        &mut t,
        Err(atlas_i18n::t_in!(
            hub.crew.telegram.lang(),
            "cmd_hostd_approval_expired"
        )),
        vec![],
    );
    hub.crew.approvals.forget(&pane);
    release_kept(hub.clone(), crewmate_id.to_string(), t.id.clone());
    crate::crew::triggers::on_task_finished(hub, crewmate_id, &t.id, t.state);
}

/// The card of a suspended task ended with no resumed run (expired, cancelled): what the parked run kept goes now, as it
/// would have at the end of the run: the repository's rules, and the worktree it had of its own.
fn release_kept(hub: Arc<Hub>, crewmate_id: String, task_id: String) {
    hub.crew.approvals.take_kept(&task_id);
    tokio::spawn(async move {
        hub.crew.policy.forget_repo_rules(&task_id);
        if let Ok(crewmate) = hub.crew.store.load_crewmate(&crewmate_id) {
            super::tree::release(&hub, &crewmate, &task_id).await;
        }
    });
}

/// A task the owner decided but that has not resumed was cancelled in the queue: nothing runs for it, so what its parked run
/// kept (the repository's rules, its worktree) is released here. `false` for any other task.
pub(super) fn cancel_decided(hub: &Hub, crewmate_id: &str, task: &Task) -> bool {
    if !is_resume(task) {
        return false;
    }
    if let Some(h) = hub.crew.hub_arc() {
        release_kept(h, crewmate_id.to_string(), task.id.clone());
    }
    true
}

/// The suspended task of `crewmate_id` that `task_id` names was cancelled: it ends like any cancelled task. `false`: it is
/// no such task.
pub(crate) fn cancel_card(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    let Some((task, action)) = card_of(hub, crewmate_id, task_id) else {
        return false;
    };
    let Some(card) = Card::of(&action) else {
        return false;
    };
    hub.agents.forget(&card.req);
    approval_records::expired(
        &hub.crew.store,
        crewmate_id,
        &card.held(task_id),
        "cancelled",
    );
    super::release_queue(hub, crewmate_id, task_id);
    let ended = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        t.state = TaskState::Cancelled;
        t.finished_at = Some(now_s());
        t.run.waiting_on = None;
        Ok(())
    });
    hub.crew.approvals.forget(&pane::key(crewmate_id, &task.id));
    if let Some(h) = hub.crew.hub_arc() {
        release_kept(h, crewmate_id.to_string(), task_id.to_string());
    }
    if let Ok(Some((t, ()))) = ended {
        audit_task(hub, crewmate_id, "task_finished", &t);
        hub.broadcast_task(crewmate_id, &t);
        crate::crew::delegation::child_ended(hub, crewmate_id, task_id);
        hub.crew.delegations.wake(task_id);
    }
    true
}

/// At start: every task parked on a suspended call asks again on the prompt it had, with the same request id and the same
/// expiry, and its watcher starts again. A call whose time ran out while hostd was down ends now.
pub(crate) fn reopen_all(hub: &Arc<Hub>) {
    for c in hub.crew.store.list_crewmates() {
        let Some(kind) = c.engine.as_ref().map(|e| e.kind.clone()) else {
            continue;
        };
        for t in hub
            .crew
            .store
            .read_tasks(&c.id, crate::crew::store::default_task_limit())
        {
            let Some((task, action)) = card_of(hub, &c.id, &t.id) else {
                continue;
            };
            let Some(card) = Card::of(&action) else {
                continue;
            };
            let TaskAction::Approval(held) = &action else {
                continue;
            };
            let holds_queue = &held.holds_queue;
            let pane = pane::key(&c.id, &task.id);
            let payload = payload_of(&card.tool, &card.input);
            let opened = hub.agents.open_as(
                Some(&card.req),
                &pane,
                &kind,
                &payload,
                true,
                card.rail.as_deref(),
                card.rule.clone(),
                Some(approval_records::event_fields(&EventFields {
                    action_hash: &card.hash,
                    expires_at: card.expires_at,
                    created_at: card.created_at,
                    reasked_of: None,
                    suspendable: true,
                    suspended: true,
                })),
            );
            let Some(prompt) = opened else {
                continue;
            };
            // The repository's rules that held the call are in force again (they lived in memory): without them a change
            // of policy while it waits could decide the call as if nothing held it.
            if let Ok(Some(p)) =
                crate::crew::profile::read(&approval::work_dir_of(hub, &c, Some(&task.id)))
            {
                hub.crew.policy.set_repo_rules(&task.id, p.rules);
            }
            if *holds_queue {
                super::hold_queue(hub, &c.id, &task.id);
            }
            spawn_watch(hub.clone(), c.id.clone(), task.id.clone(), prompt);
        }
    }
}

/// Whether `task` waits in the queue with the owner's decision on a suspended call: its next run continues the session.
pub(super) fn is_resume(task: &Task) -> bool {
    matches!(&task.action, Some(TaskAction::Approval(c)) if c.decision.is_some())
}

/// Another task of `crewmate_id` waits suspended in the crewmate's own work tree, which a task starting now must not take.
pub(super) fn tree_taken(hub: &Hub, crewmate_id: &str, except: &str) -> bool {
    let iso = hub.crew.store.isolated(crewmate_id);
    let main = crate::crew::project::task_tree(&hub.crew.dir, crewmate_id, None, iso.as_ref());
    hub.crew
        .store
        .read_tasks(crewmate_id, crate::crew::store::default_task_limit())
        .iter()
        .filter(|t| t.id != except)
        .filter(|t| matches!(&t.action, Some(TaskAction::Approval(_))))
        .filter(|t| matches!(t.state, TaskState::WaitingAction | TaskState::Queued))
        .any(|t| {
            crate::crew::project::task_tree(&hub.crew.dir, crewmate_id, Some(&t.id), iso.as_ref())
                == main
        })
}

/// What the continued run needs.
pub(super) struct Resume {
    pub prompt: String,
    pub session: CrewmateSession,
    /// The one-shot ticket of an allow whose tree is as it was: handed to the turn (`TicketGuard::hand_over`), not before.
    pub ticket: Option<Ticket>,
}

/// The ticket of a resumed run until its turn starts. A run that ends before the turn (a cancel while it waits for a slot, a
/// failed start) drops it here, and the audit says it was never used.
pub(crate) struct TicketGuard<'a> {
    hub: &'a Hub,
    crewmate_id: String,
    task_id: String,
    ticket: parking_lot::Mutex<Option<Ticket>>,
}

impl<'a> TicketGuard<'a> {
    pub(crate) fn new(
        hub: &'a Hub,
        crewmate_id: &str,
        task_id: &str,
        ticket: Option<Ticket>,
    ) -> Self {
        Self {
            hub,
            crewmate_id: crewmate_id.to_string(),
            task_id: task_id.to_string(),
            ticket: parking_lot::Mutex::new(ticket),
        }
    }

    /// The turn starts: the ticket is good for it, once.
    pub(crate) fn hand_over(&self) {
        if let Some(t) = self.ticket.lock().take() {
            self.hub
                .crew
                .approvals
                .give_ticket(&pane::key(&self.crewmate_id, &self.task_id), t);
        }
    }
}

impl Drop for TicketGuard<'_> {
    fn drop(&mut self) {
        if let Some(t) = self.ticket.lock().take() {
            audit_unused(self.hub, &self.crewmate_id, &self.task_id, &t);
        }
    }
}

fn audit_unused(hub: &Hub, crewmate_id: &str, task_id: &str, t: &Ticket) {
    hub.crew.audit.record(
        Some(crewmate_id),
        "approval_ticket_unused",
        json!({"task_id": task_id, "req": t.req, "tool": t.tool, "action_hash": t.action_hash}),
    );
}

/// The queued task carries the owner's decision on its suspended call: the prompt that tells the agent, the pinned session,
/// and for an allow the ticket that lets exactly that call through. The card is spent.
pub(super) async fn resume_from_card(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
) -> Option<Resume> {
    // Only the card of a decided call is spent: any other action of the task stays.
    if !is_resume(task) {
        return None;
    }
    let Some(TaskAction::Approval(c)) = task.action.take() else {
        return None;
    };
    let ApprovalCard {
        req,
        tool,
        tool_input,
        action_hash,
        rail,
        rule,
        session,
        created_at,
        decision,
        tree,
        ..
    } = *c;
    let d = decision?;
    // The tree is not what it was when the run ended: the files the call runs may be others now, so the owner's allow does not
    // stand and the call is asked again if the agent still wants it.
    let changed = tree.is_some() && tree_state(hub, crewmate, &task.id, &tool_input).await != tree;
    let tree_now = tree;
    if d.allow && changed {
        hub.crew.audit.record(
            Some(&crewmate.id),
            "approval_ticket_void",
            json!({"task_id": task.id, "req": req, "tool": tool, "why": "tree_changed"}),
        );
    }
    let summary = summary_of(&tool, &tool_input);
    let mut prompt;
    let mut ticket = None;
    if d.allow && changed {
        prompt = format!(
            "The server paused your run while this call waited for the owner, and the owner allowed it:\n  {summary}\nThe work tree changed meanwhile, so that answer no longer stands. If you still need the call, make it again: it will be asked again."
        );
    } else if d.allow {
        ticket = Some(Ticket {
            req: req.clone(),
            tool: tool.clone(),
            action_hash,
            rail,
            rule: rule
                .as_ref()
                .and_then(|r| r["id"].as_str())
                .map(str::to_string),
            by: d.by.clone(),
            tree: tree_now,
        });
        prompt = format!(
            "The server paused your run while this call waited for the owner, and the owner allowed it:\n  {summary}\nCheck the work tree first: it may have changed meanwhile. Then run exactly that call and continue the task."
        );
    } else {
        prompt = format!(
            "The server paused your run while this call waited, and it was denied:\n  {summary}\n{}Do not run it. Find a safer path, or ask the user, and continue the task.",
            match &d.rule {
                Some(r) if d.source == "policy" => format!("A policy rule ({r}) forbids it.\n"),
                _ => String::new(),
            }
        );
    }
    if let Some(c) = &d.comment {
        prompt.push_str(&format!("\nThe owner said: {c:?}"));
    }
    hub.crew.audit.record(
        Some(&crewmate.id),
        "approval_resumed",
        json!({"task_id": task.id, "req": req, "tool": tool, "decision": if d.allow {"allow"} else {"deny"},
               "source": d.source, "waited_ms": d.at.saturating_sub(created_at) * 1000,
               "engine": session.engine}),
    );
    let at = hub
        .crew
        .store
        .load_task_session(&crewmate.id, &task.id, true)
        .created_at;
    Some(Resume {
        prompt,
        session: session.as_session(if at == 0 { now_s() } else { at }),
        ticket,
    })
}

/// The call on one line for the agent: its tool and the strings of its input, cut.
fn summary_of(tool: &str, input: &Value) -> String {
    let text = input["command"]
        .as_str()
        .or_else(|| input["file_path"].as_str())
        .or_else(|| input["path"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| input.to_string());
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(300)
        .collect();
    format!("{tool}: {one}")
}

/// The turn ended: tickets it did not use are void, and audited.
pub(super) fn drop_tickets(hub: &Hub, crewmate_id: &str, task_id: &str) {
    for t in hub
        .crew
        .approvals
        .drop_tickets(&pane::key(crewmate_id, task_id))
    {
        audit_unused(hub, crewmate_id, task_id, &t);
    }
}
