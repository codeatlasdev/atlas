//! What no sweep may end, whatever the records say: a write that failed leaves them stale.

use std::collections::HashSet;

use super::{Kind, Registry};

/// What no sweep may end, whatever the records say (a write that failed leaves them stale).
pub(super) struct Spared {
    pub(super) sessions: HashSet<String>,
    /// Some other process may hold terminals this one cannot name.
    pub(super) terminals: bool,
}

impl Spared {
    pub(super) fn covers(&self, session: &str, kind: Option<Kind>) -> bool {
        self.sessions.contains(session)
            || (self.terminals && matches!(kind, Some(Kind::Terminal) | None))
    }
}

impl Registry {
    /// The caller's live sessions and what the terminal keeper of this dir holds. While another hostd of this dir
    /// runs, or a keeper that does not answer, terminals are theirs alone to judge.
    pub(super) fn spared(&self) -> Spared {
        let mut out = Spared {
            sessions: self.keep.clone(),
            terminals: false,
        };
        let Some(base) = self.dir.parent() else {
            return out;
        };
        #[cfg(unix)]
        match crate::keeper_wire::held(base) {
            crate::keeper_wire::Held::Nobody => {}
            crate::keeper_wire::Held::Sessions(ids) => out.sessions.extend(ids),
            crate::keeper_wire::Held::Silent => out.terminals = true,
        }
        out.terminals |= std::fs::read_to_string(base.join("hostd.pid"))
            .ok()
            .and_then(|t| t.trim().parse::<u32>().ok())
            .is_some_and(|pid| pid != std::process::id() && crate::sys::pid_alive(pid));
        out
    }
}
