//! Who delegated what: the one lock per delegating crewmate that makes its calls take turns, and the index of its children.
//!
//! An agent may start several `delegate` calls at once (claude issues parallel tool calls). Each call checks the hourly cap,
//! the one wait per turn and the budget carve against what the others made, so the check and the write of the child
//! (and of the wait) happen under the delegator's lock ([`Book::turn`]), one call at a time.
//!
//! The index lists the delegator's own children, `(recipient, task id)`, so counting and carving read exactly those tasks
//! and not a window of each recipient's newest. The log is the truth: the index is built from it the first time a
//! delegator is asked about and kept current by [`Book::add`].

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::{ArcMutexGuard, Mutex, RawMutex};

use crate::crew::store::{CrewStore, Task};

/// One entry of the index.
type Child = (String, String);

/// A held turn.
pub(crate) type Turn = ArcMutexGuard<RawMutex, ()>;

#[derive(Default)]
pub(crate) struct Book {
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    children: Mutex<HashMap<String, Vec<Child>>>,
}

impl Book {
    /// The delegator's turn: held until the guard drops. Calls of other delegators do not wait for it.
    pub(crate) fn turn(&self, delegator: &str) -> Turn {
        let lock = self
            .locks
            .lock()
            .entry(delegator.to_string())
            .or_default()
            .clone();
        lock.lock_arc()
    }

    /// `(recipient, task id)` of every task `delegator` delegated, oldest first.
    pub(crate) fn children(&self, store: &CrewStore, delegator: &str) -> Vec<Child> {
        let mut map = self.children.lock();
        map.entry(delegator.to_string())
            .or_insert_with(|| scan(store, delegator))
            .clone()
    }

    /// `delegator` made the task `task` of `recipient`.
    pub(crate) fn add(&self, store: &CrewStore, delegator: &str, recipient: &str, task: &str) {
        let mut map = self.children.lock();
        let list = map
            .entry(delegator.to_string())
            .or_insert_with(|| scan(store, delegator));
        if !list.iter().any(|(_, t)| t == task) {
            list.push((recipient.to_string(), task.to_string()));
        }
    }
}

/// Every task of the log that a delegation of `delegator` made, whichever crewmate has it.
fn scan(store: &CrewStore, delegator: &str) -> Vec<Child> {
    let mut found: Vec<(u64, Child)> = store
        .list_crewmates()
        .into_iter()
        .flat_map(|c| {
            store
                .read_tasks(&c.id, usize::MAX)
                .into_iter()
                .filter(|t: &Task| is_child_of(t, delegator))
                .map(move |t| (t.ts, (c.id.clone(), t.id)))
        })
        .collect();
    found.sort_by_key(|(ts, _)| *ts);
    found.into_iter().map(|(_, c)| c).collect()
}

fn is_child_of(t: &Task, delegator: &str) -> bool {
    t.source == super::SOURCE
        && t.run
            .parent
            .as_ref()
            .is_some_and(|p| p.crewmate == delegator)
}
