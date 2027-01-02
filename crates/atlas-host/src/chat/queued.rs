//! Which message of a chat's queue starts next: an agent's is still under the rules between agents while it waits.

use super::session::Inner;
use crate::server::Hub;

impl Inner {
    /// The first message of the queue that may start now. An agent's waits while the talk between agents is off, and
    /// stays for the person when this chat may by now do more without asking than the one that wrote it.
    pub(super) fn goes_next(&self, hub: &Hub) -> Option<usize> {
        let quiet = crate::mail::quiet_on(hub);
        let level = crate::mail::level(&self.record.agent, self.record.mode.as_deref(), &[]);
        self.record.queue.iter().position(|m| {
            m.shown.as_ref().is_none_or(|s| {
                !(quiet && s.from.is_some()) && s.level.is_none_or(|had| had >= level)
            })
        })
    }
}
