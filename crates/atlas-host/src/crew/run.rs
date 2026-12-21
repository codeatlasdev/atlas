//! A task's `run.waiting_on` while a hook route holds it (`store::Run`): a tool call held for a person
//! (`approval::decide`) or a question the agent asked (`ask_user`). One value does both ends: it records the wait
//! when it is made and clears it when it is dropped, however the wait ended (an answer, a timeout, a cancel, the
//! request going away), so no path can leave a task waiting on something that is over. (A wait for a delegated task
//! is not one of these: `delegation` records it, the runner ends it.)

use super::pane;
use super::store::{WaitKind, WaitingOn};
use crate::server::Hub;

pub(crate) struct Held<'a> {
    hub: &'a Hub,
    crewmate_id: String,
    task_id: String,
    wait: WaitingOn,
}

impl<'a> Held<'a> {
    /// Record that `task_id` waits on `wait`. A task that has no record (a pane of no stored task) records nothing. A task
    /// that waits for a task it delegated keeps saying so (`crew::delegation`): that wait is hostd's own record of a
    /// task that exists, not the agent process's, and the runner reads it when the turn ends.
    pub(crate) fn new(hub: &'a Hub, crewmate_id: &str, task_id: &str, wait: WaitingOn) -> Self {
        Self::with(hub, crewmate_id, task_id, wait, |_| {})
    }

    /// [`new`](Self::new) that also changes the task in the same update (what the wait is about, such as the open
    /// question): a client that sees the wait sees that too.
    pub(crate) fn with(
        hub: &'a Hub,
        crewmate_id: &str,
        task_id: &str,
        wait: WaitingOn,
        with: impl FnOnce(&mut super::store::Task),
    ) -> Self {
        write(hub, crewmate_id, task_id, |t| {
            if !matches!(&t.run.waiting_on, Some(w) if w.kind == WaitKind::Child) {
                t.run.waiting_on = Some(wait.clone());
            }
            with(t);
        });
        Self {
            hub,
            crewmate_id: crewmate_id.to_string(),
            task_id: task_id.to_string(),
            wait,
        }
    }
}

impl Drop for Held<'_> {
    /// Stop waiting on this, unless something else was recorded since. A task can hold several prompts at once
    /// (parallel tool calls): another one still held becomes what it waits on.
    fn drop(&mut self) {
        let next = (self.wait.kind == WaitKind::Approval)
            .then(|| {
                let pane = pane::key(&self.crewmate_id, &self.task_id);
                self.hub
                    .agents
                    .pending_approvals()
                    .iter()
                    .filter(|p| p["pane_key"] == pane.as_str())
                    .filter_map(|p| p["req"].as_str())
                    .find(|r| *r != self.wait.reference)
                    .map(WaitingOn::approval)
            })
            .flatten();
        write(self.hub, &self.crewmate_id, &self.task_id, |t| {
            if t.run.waiting_on.as_ref() == Some(&self.wait) {
                t.run.waiting_on = next;
            }
        });
    }
}

fn write(hub: &Hub, crewmate_id: &str, task_id: &str, f: impl FnOnce(&mut super::store::Task)) {
    let stored = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        f(t);
        Ok(())
    });
    if let Ok(Some((t, ()))) = stored {
        hub.broadcast_task(crewmate_id, &t);
    }
}
