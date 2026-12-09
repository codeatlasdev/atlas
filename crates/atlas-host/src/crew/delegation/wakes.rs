//! The wake-up of a task that waits for the task it delegated (`runner::delegated`).
//!
//! Not the action waiters (`CrewHub::wait_action`): those carry an owner's answer to a card, and a parent can hold a
//! card and a delegation at once. A wake carries nothing; the waiter reads the child's state from the store, so a wake
//! that comes early, late or twice changes nothing.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::Notify;

/// One [`Notify`] per task that waits, by task id.
#[derive(Default)]
pub(crate) struct Wakes(Mutex<HashMap<String, Arc<Notify>>>);

impl Wakes {
    /// The waiter of `task_id` takes its handle before it looks at the child, so a wake between the look and the wait
    /// is kept (`Notify` stores one).
    pub(crate) fn of(&self, task_id: &str) -> Arc<Notify> {
        self.0
            .lock()
            .entry(task_id.to_string())
            .or_default()
            .clone()
    }

    /// Wake `task_id` if it waits. Nothing is kept for a task that does not.
    pub(crate) fn wake(&self, task_id: &str) {
        if let Some(n) = self.0.lock().get(task_id) {
            n.notify_one();
        }
    }

    /// `task_id` waits no more.
    pub(crate) fn forget(&self, task_id: &str) {
        self.0.lock().remove(task_id);
    }
}
