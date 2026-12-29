//! Which held turns (`engine::held`) a hostd that starts takes up, and which it ends. A turn is taken up only when
//! nothing about it is in doubt and the crewmate may still do what it could when the turn began; otherwise its engine is
//! ended first and the task is left to the rest of `recover`.

use std::collections::{HashMap, HashSet};

use super::slots::Slot;
use crate::crew::engine::held::{self, Held, Kept, Record};
use crate::crew::engine::{TurnCancel, turn_record};
use crate::crew::spawn::client::Client;
use crate::crew::store::{Crewmate, Task, TaskState};
use crate::crew::task_hooks;
use crate::keeper::Keeper;
use crate::server::Hub;

/// A turn recovery takes up, until its worker does. It holds its slot from recovery on.
pub(super) struct TakenTurn {
    pub crewmate: String,
    pub record: Record,
    pub kept: Kept,
    /// Registered as the task's turn already: its agent's calls are that turn's.
    pub cancel: TurnCancel,
    pub slot: Slot,
}

#[derive(Default)]
pub(super) struct Recovered {
    /// Tasks whose engine goes on: nothing else ends it or queues the task.
    pub taken: HashSet<String>,
    /// Tasks that were being ended, whose result may or may not have gone out: they do not run again. With the reply each had.
    pub unknown: HashMap<String, Option<String>>,
}

/// What `crewmate` may do, and who spoke to `task`: a digest of everything that decides what a turn of it is allowed.
pub(super) fn permissions(hub: &Hub, crewmate: &Crewmate, task: &Task) -> String {
    let store = &hub.crew.store;
    // The role and the policy as hostd reads them now, not as a worker was handed them.
    let now = store.load_crewmate(&crewmate.id).ok();
    let group = store
        .group_of(&crewmate.id)
        .and_then(|id| store.load_group(&id).ok());
    let members: Vec<String> = task
        .author
        .iter()
        .map(|a| &a.id)
        .chain(&task.steered_by)
        .map(|id| format!("{id}:{:?}", hub.crew.members.role_of(id)))
        .collect();
    let mut all = serde_json::json!({
        "crewmate": now,
        "settings": store.load_crew_settings(),
        "group": group,
        "secrets": hub.crew.audit.secrets_digest(&crewmate.id),
        "members": members,
        "read_only": task.read_only,
        "account": task.run.account,
    })
    .to_string();
    let policy = hub.dir.join("crew").join(crate::crew::policy::DIR);
    let grants = hub.dir.join(crate::crew::capability::DIR);
    let own = format!("{}.json", crewmate.id);
    let mut files = vec![];
    for root in [&policy, &grants] {
        files.push(root.join("crew.json"));
        files.push(root.join("crewmates").join(&own));
    }
    // tree-access: hostd's own store
    if let Ok(servers) = std::fs::read_dir(grants.join("servers")) {
        let mut servers: Vec<_> = servers.flatten().map(|e| e.path()).collect();
        servers.sort();
        files.extend(servers);
    }
    for file in files {
        // tree-access: hostd's own store
        all.push_str(&std::fs::read_to_string(file).unwrap_or_default());
        all.push('\0');
    }
    crate::crew::audit::digest(&all).to_string()
}

fn take_up(
    hub: &Hub,
    keeper: &Keeper,
    crewmate: &Crewmate,
    task: &Task,
    record: Record,
) -> Option<TakenTurn> {
    let engine = crewmate.engine.as_ref()?;
    let own = own(hub, &crewmate.id);
    if engine.kind != record.kind
        || !held::holds_engine(&record.kind)
        // Started as the crew user and now run as its own, or the other way round: not the turn's processes.
        || record.helper.is_some() != own.is_some()
        || hub.crew.store.isolation_fault().is_some()
        || hub.crew.dry_run().is_some()
        || !atlas_core::sys::same_boot(&record.boot, &atlas_core::sys::boot_id())
        || hub.crew.may_start(&crewmate.id).is_err()
        // The turn that was counted may be what used the day up.
        || (!record.charged
            && crate::crew::budget::exhausted(
                hub,
                &crewmate.id,
                crate::crew::budget::now(),
                Some(&task.id),
            )
            .is_some())
        || {
            let a = super::accounts::current(task);
            a != crate::crew::engine_accounts::DEFAULT && hub.crew.engine_accounts.get(a).is_none()
        }
        || record.permissions != permissions(hub, crewmate, task)
    {
        return None;
    }
    // The helper still has this very process (one that restarted numbers its sessions again), and no other task of the
    // crewmate runs: ending an old turn of one could take every process of the user, this one too.
    if let Some((helper, ..)) = &own
        && (helper.session_pid(record.helper?).ok()? != record.pid
            || hub
                .crew
                .store
                .read_tasks(&crewmate.id, crate::crew::store::default_task_limit())
                .iter()
                .any(|t| t.state == TaskState::Running && t.id != task.id))
    {
        return None;
    }
    // An isolated crewmate's token is its own, in the file its agents read, and outlives hostd there.
    let endpoint = match hub.crew.store.isolated(&crewmate.id) {
        Some(iso) => iso.hook_endpoint(),
        None => task_hooks::endpoint_file(&hub.crew.store, &crewmate.id, &task.id),
    };
    let (_, token, _) = task_hooks::read_endpoint(endpoint.to_str()?)?;
    let token = token?;
    let turns = turn_record::dir(&hub.crew.store, &crewmate.id);
    held::journaled(&turns, &task.id).ok()?;
    // What the gate already decided comes back with the turn, before any call of its engine can reach this hostd.
    if crate::crew::engine::gate_of(&record.kind).is_some() {
        if record.gate_nonce.is_empty() {
            return None;
        }
        hub.crew
            .approvals
            .gate_restore(
                &crate::crew::pane::key(&crewmate.id, &task.id),
                &record.gate_nonce,
                held::file(&turns, &task.id, "gate"),
                hidden(hub, &crewmate.id, &token, &record.secret),
            )
            .ok()?;
    }
    let kept = Kept::take(keeper, &task.id, record.pid, own.is_some())?;
    if own.is_none() {
        hub.crew.task_hooks.insert(&crewmate.id, &task.id, &token);
    }
    let cancel = TurnCancel::taken_up(&record.secret, record.started);
    cancel.set_held();
    hub.crew
        .turn_cancels
        .lock()
        .insert(task.id.clone(), cancel.clone());
    hub.crew.audit.record(
        Some(&crewmate.id),
        "adopted",
        serde_json::json!({"task_id": task.id, "pid": record.pid}),
    );
    Some(TakenTurn {
        crewmate: crewmate.id.clone(),
        record,
        kept,
        cancel,
        slot: super::slots::take_adopted(hub, &crewmate.id),
    })
}

/// Take up what can be, end every other engine the keeper holds for a crew. Runs before anything is queued.
pub(super) fn recover(hub: &Hub) -> Recovered {
    let mut found = Recovered::default();
    let keeper = hub.chat.keeper().map(|dir| (Keeper::at(&dir), dir));
    let store = &hub.crew.store;
    for crewmate in store.list_crewmates() {
        let turns = turn_record::dir(store, &crewmate.id);
        for task_id in held::tasks(&turns) {
            let task = store
                .task(&crewmate.id, &task_id)
                .filter(|t| t.state == TaskState::Running);
            let record = held::load(&turns, &task_id).and_then(Result::ok);
            if let (Some(task), Some(record)) = (&task, record) {
                if record.settling {
                    found.unknown.insert(task_id.clone(), record.words);
                } else if let Some((k, _)) = &keeper
                    && let Some(taken) = take_up(hub, k, &crewmate, task, record)
                {
                    found.taken.insert(task_id.clone());
                    hub.crew.handoff.hold_turn(&task_id, taken);
                    continue;
                }
            }
            held::clear(
                keeper.as_ref().map(|(_, d)| d.as_path()),
                own(hub, &crewmate.id).as_ref(),
                &turns,
                &task_id,
            );
        }
    }
    // A program the keeper started for a hostd that was killed before it could write it down.
    if let Some((k, _)) = &keeper {
        for e in k.list().unwrap_or_default() {
            if let Some(task) = e.id.strip_prefix(held::PREFIX)
                && !found.taken.contains(task)
            {
                // Not a child of the keeper: the helper's, which `end_old_isolated_turns` ends.
                held::end_kept(k, &e.id, (e.child && e.exited.is_none()).then_some(e.pid));
            }
        }
    }
    found
}

/// The task left its worker, or waits with no engine: nothing of its turn is kept. A hostd that handed over leaves it all.
pub(super) async fn release(hub: &Hub, crewmate_id: &str, task_id: &str) {
    if let Some(clear) = clearing(hub, crewmate_id, task_id) {
        let _ = tokio::task::spawn_blocking(clear).await;
    }
}

/// The blocking part of [`release`], when there is anything to clear: the keeper and the processes are asked.
fn clearing(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<impl FnOnce() + Send + use<>> {
    if hub.crew.handoff.is_over() {
        return None;
    }
    let turns = turn_record::dir(&hub.crew.store, crewmate_id);
    let _ = held::load(&turns, task_id)?;
    let (keeper, task) = (hub.chat.keeper(), task_id.to_string());
    let own = own(hub, crewmate_id);
    Some(move || held::clear(keeper.as_deref(), own.as_ref(), &turns, &task))
}

/// The task is about to be ended (`held::settle`).
pub(super) fn settle(hub: &Hub, crewmate_id: &str, task: &Task) {
    let words = task.reply_full.as_deref().or(task.reply.as_deref());
    held::settle(
        &turn_record::dir(&hub.crew.store, crewmate_id),
        &task.id,
        words,
    );
}

/// A cancel or a pause of a turn whose worker has not taken it up yet: its engine ends now.
pub(super) fn drop_taken(hub: &Hub, task_id: &str) -> bool {
    let Some(taken) = hub.crew.handoff.take_turn(task_id) else {
        return false;
    };
    hub.crew.turn_cancels.lock().remove(task_id);
    if let Some(clear) = clearing(hub, &taken.crewmate, task_id) {
        std::thread::spawn(clear);
    }
    true
}

/// The spawn helper and the user of a crewmate that runs as its own.
fn own(hub: &Hub, crewmate: &str) -> Option<held::Own> {
    let setup = hub.crew.store.isolation()?;
    let user = hub.crew.store.isolated(crewmate)?.user;
    // A hostd that cannot look at its terminals takes it that there is one.
    let (arc, id) = (hub.crew.hub_arc(), crewmate.to_string());
    let terminals = move || {
        arc.as_ref()
            .is_none_or(|h| super::recover::has_terminal(h, &id))
    };
    Some((
        Client::at(&setup.socket),
        user,
        held::Terminals(std::sync::Arc::new(terminals)),
    ))
}

/// What a turn of `crewmate` must never leave on disk.
fn hidden(hub: &Hub, crewmate: &str, hook_token: &str, secret: &str) -> Vec<String> {
    let mut secrets = hub.crew.audit.values_to_hide(crewmate);
    secrets.extend([hook_token.to_string(), secret.to_string()]);
    secrets
}

/// The held turn `run_once` is about to run under, when this crew's engine can be held.
#[allow(clippy::too_many_arguments)]
pub(super) fn hold(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &Task,
    record: Record,
    kept: Option<Kept>,
    hook: (u16, &str),
) -> Option<std::sync::Arc<Held>> {
    let keeper = hub.chat.keeper()?;
    let store = &hub.crew.store;
    // Isolated: the crewmate's own file (`Ctx::prepare`), which it can read and not write.
    let endpoint = match store.isolated(&crewmate.id) {
        Some(iso) => iso.hook_endpoint(),
        None => task_hooks::write_endpoint(store, &crewmate.id, &task.id, hook.0, hook.1).ok()?,
    };
    let hide = hidden(hub, &crewmate.id, hook.1, &record.secret);
    let named = hub.crew.audit.secret_pairs(&crewmate.id);
    let unnamed = |s: &&String| named.iter().all(|(_, value)| value != *s);
    let secrets = held::Secrets {
        unnamed: hide.iter().filter(unnamed).cloned().collect(),
        hide,
    };
    Some(Held::new(
        keeper,
        turn_record::dir(store, &crewmate.id),
        record,
        kept,
        secrets,
        endpoint.to_string_lossy().into_owned(),
        own(hub, &crewmate.id),
    ))
}

#[cfg(test)]
pub(crate) fn permissions_for_test(hub: &Hub, crewmate: &Crewmate, task: &Task) -> String {
    permissions(hub, crewmate, task)
}

/// Recovery's look at the held turns, for a test of what it ends.
#[cfg(test)]
pub(crate) fn take_up_for_test(hub: &Hub) -> HashSet<String> {
    recover(hub).taken
}
