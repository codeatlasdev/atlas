//! How many agents the crew server runs at once (`max_agents` in crew settings). A task takes a slot
//! right before its agent starts and gives it back when the agent ends, so a task that only waits
//! for a person (a GitHub login, an action card, a refusal) never holds one, and a task that cannot
//! get one shows "server busy" instead of a bare "Queued" (#296).
//!
//! A group of its own (`max_agents` in the group file, #807) has its own share of the server's slots: a task
//! takes one of the server's and one of its group's, and one that cannot get its group's shows "group busy".
//! Every crewmate that is in no group, or in a group with no `max_agents`, shares what the limited groups
//! leave (the server's limit minus the sum of theirs), so each limited group always has its slots.

use std::sync::Arc;
use std::time::Duration;

use super::outcome::{broadcast_task, persist, was_cancelled};
use crate::crew::store::{Crewmate, Task, TaskState};
use crate::server::Hub;

/// What a task shows while every slot is taken.
pub(crate) const BUSY: &str = "server busy";

/// What a task shows while its group's slots are taken (#807).
pub(crate) const GROUP_BUSY: &str = "group busy";

/// How often a task waiting for a slot looks at the store for a cancel.
const CANCEL_POLL: Duration = Duration::from_millis(500);

/// Test-only: the limit the crew starts with, whatever `crew.json` says.
#[cfg(test)]
pub(crate) static TEST_MAX_AGENTS: parking_lot::Mutex<Option<usize>> =
    parking_lot::Mutex::new(None);

struct Counts {
    running: usize,
    limit: usize,
    /// Agents running per pool: a limited group's id, or "" for everyone that shares what is left.
    pools: std::collections::HashMap<String, usize>,
}

/// The slots a crewmate's group gives it (#807): which pool it counts against and how large that pool is.
pub(crate) struct Pool {
    key: String,
    limit: usize,
}

/// The slots of the server. The limit can change while agents run: a larger one takes effect at
/// once, a smaller one as agents end (nothing is killed).
pub(crate) struct AgentSlots {
    counts: parking_lot::Mutex<Counts>,
    freed: tokio::sync::Notify,
}

/// A held slot, given back when dropped (the agent ended, or the task with it).
pub(crate) struct Slot(Arc<AgentSlots>, String);

impl Drop for Slot {
    fn drop(&mut self) {
        let mut c = self.0.counts.lock();
        c.running -= 1;
        if let Some(n) = c.pools.get_mut(&self.1) {
            *n = n.saturating_sub(1);
        }
        drop(c);
        self.0.freed.notify_waiters();
    }
}

impl AgentSlots {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        #[cfg(test)]
        let limit = TEST_MAX_AGENTS.lock().unwrap_or(limit);
        Arc::new(Self {
            counts: parking_lot::Mutex::new(Counts {
                running: 0,
                limit: limit.max(1),
                pools: Default::default(),
            }),
            freed: tokio::sync::Notify::new(),
        })
    }

    /// Apply a new limit from the settings.
    pub(crate) fn set_limit(&self, limit: usize) {
        self.counts.lock().limit = limit.max(1);
        self.freed.notify_waiters();
    }

    /// A group's limits changed: tasks waiting for a slot look again.
    pub(crate) fn wake(&self) {
        self.freed.notify_waiters();
    }

    /// The server's limit now.
    pub(crate) fn limit(&self) -> usize {
        self.counts.lock().limit
    }

    /// A slot for an agent that is running already (one a live upgrade left running), taken whatever the limit says: it holds the
    /// place it holds, and cannot wait for it (`runner::handoff`).
    fn force_take(self: &Arc<Self>, pool: &Pool) -> Slot {
        let mut c = self.counts.lock();
        c.running += 1;
        *c.pools.entry(pool.key.clone()).or_default() += 1;
        Slot(self.clone(), pool.key.clone())
    }

    /// The word a task of `pool` would wait with now; `None` when a slot is free. Takes nothing.
    pub(crate) fn full(&self, pool: &Pool) -> Option<&'static str> {
        let c = self.counts.lock();
        let pool_full = c.pools.get(&pool.key).copied().unwrap_or(0) >= pool.limit;
        if pool_full && pool.limit < c.limit {
            return Some(GROUP_BUSY);
        }
        (pool_full || c.running >= c.limit).then_some(BUSY)
    }

    /// A slot of the server and one of `pool`, or the word a task shows for the one that is full. A group's is
    /// named only when it is the group that holds the task back: a pool as large as the server's limit (a server
    /// with no limited group) is the server's.
    fn try_take(self: &Arc<Self>, pool: &Pool) -> Result<Slot, &'static str> {
        let mut c = self.counts.lock();
        let pool_full = c.pools.get(&pool.key).copied().unwrap_or(0) >= pool.limit;
        if pool_full && pool.limit < c.limit {
            return Err(GROUP_BUSY);
        }
        if pool_full || c.running >= c.limit {
            return Err(BUSY);
        }
        c.running += 1;
        *c.pools.entry(pool.key.clone()).or_default() += 1;
        Ok(Slot(self.clone(), pool.key.clone()))
    }
}

/// The pool `crewmate_id` counts against: its group's own, when the group has a `max_agents`, else the
/// shared rest, which is what the server's limit leaves after the limited groups' (#807).
pub(crate) fn pool_of(hub: &Hub, crewmate_id: &str) -> Pool {
    let store = &hub.crew.store;
    let own = store
        .group_of(crewmate_id)
        .and_then(|id| store.load_group(&id).ok())
        .and_then(|g| g.max_agents.map(|n| (g.id, n)));
    match own {
        Some((key, limit)) => Pool { key, limit },
        None => Pool {
            key: String::new(),
            limit: hub
                .crew
                .agent_slots
                .limit()
                .saturating_sub(store.group_slot_sum(None)),
        },
    }
}

/// The slot of the agent a live upgrade left running for a task of `crewmate_id`: taken at once, over the limit if need be, and
/// never a `queued` task (an agent that is running is a task that is running: its hook calls are served only then).
pub(super) fn take_adopted(hub: &Hub, crewmate_id: &str) -> Slot {
    hub.crew.agent_slots.force_take(&pool_of(hub, crewmate_id))
}

/// A slot for `task`'s agent, waiting for one when all are taken (the task says "server busy"
/// meanwhile). `None` when the store says the task was cancelled, before or while it waited: the
/// store is the arbiter, so an agent is never started for a cancelled task.
pub(super) async fn take(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> Option<Slot> {
    let slots = &hub.crew.agent_slots;
    let mut told: Option<&'static str> = None;
    loop {
        // Registered before the check, so a slot freed in between wakes this wait.
        let freed = slots.freed.notified();
        tokio::pin!(freed);
        freed.as_mut().enable();
        // A hostd that handed over starts nothing: the slot an ended turn gave back is not for this task (the successor resumes it).
        if hub.crew.handoff.is_over() {
            return None;
        }
        if was_cancelled(hub, &crewmate.id, &task.id) {
            clear_busy(hub, crewmate, task, told.is_some());
            return None;
        }
        // Looked up on every try: the group's limits can change while the task waits.
        let busy = match slots.try_take(&pool_of(hub, &crewmate.id)) {
            Ok(slot) => {
                clear_busy(hub, crewmate, task, told.is_some());
                // A helper that restarted forgot the cap hostd set; the agent about to start runs under
                // the current one, this crewmate's own limit included. Only isolated servers have anyone
                // to tell.
                if hub.crew.store.isolation().is_some() {
                    crate::crew::memory_cap::apply_async(hub, Some(&crewmate.id)).await;
                }
                return Some(slot);
            }
            Err(busy) => busy,
        };
        if told != Some(busy) {
            told = Some(busy);
            task.state = TaskState::Queued;
            task.waiting_for = Some(busy.to_string());
            let code = if busy == GROUP_BUSY {
                super::StageCode::GroupBusy
            } else {
                super::StageCode::ServerBusy
            };
            super::set_stage(task, code, None);
            super::say_stage(hub, &crewmate.id, &task.id, code);
            let _ = persist(hub, &crewmate.id, task);
            broadcast_task(hub, &crewmate.id, task);
        }
        tokio::select! {
            () = &mut freed => {}
            () = tokio::time::sleep(CANCEL_POLL) => {}
        }
    }
}

fn clear_busy(hub: &Hub, crewmate: &Crewmate, task: &mut Task, told: bool) {
    if told {
        task.waiting_for = None;
        let _ = persist(hub, &crewmate.id, task);
        broadcast_task(hub, &crewmate.id, task);
    }
}
