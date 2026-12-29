//! What no sweep may end, whatever the records say: a write that failed leaves them stale.

use std::collections::HashSet;

use super::{Kind, Registry};

/// Whether a session is the caller's and still runs.
#[derive(Clone)]
pub(super) struct Keep(std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>);

impl std::fmt::Debug for Keep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keep")
    }
}

/// What no sweep may end, whatever the records say (a write that failed leaves them stale).
pub(super) struct Spared<'a> {
    pub(super) sessions: HashSet<String>,
    live: Option<&'a Keep>,
    /// Some other process may hold terminals this one cannot name.
    pub(super) terminals: bool,
}

impl Spared<'_> {
    pub(super) fn covers(&self, session: &str, kind: Option<Kind>) -> bool {
        self.sessions.contains(session)
            || self.live.is_some_and(|k| (k.0)(session))
            || (self.terminals && matches!(kind, Some(Kind::Terminal) | None))
    }
}

impl Registry {
    /// `live` says whether a session is the caller's own and runs (hostd's terminals): none of its sweeps ends
    /// those. Asked when a sweep decides, never before: a list taken earlier does not have the terminal made since.
    pub fn keeping(mut self, live: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        self.keep = Some(Keep(std::sync::Arc::new(live)));
        self
    }

    /// The caller's live sessions and what the terminal keeper of this dir holds. While another hostd of this dir
    /// runs, or a keeper that does not answer, terminals are theirs alone to judge.
    pub(super) fn spared(&self) -> Spared<'_> {
        let mut out = Spared {
            sessions: HashSet::new(),
            live: self.keep.as_ref(),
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
