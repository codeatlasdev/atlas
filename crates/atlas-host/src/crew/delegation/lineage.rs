//! The stricter of a delegated task's own authority and its ancestors' (RFC 15.6: a delegation never raises authority).
//!
//! A delegated task is bound by every crewmate that handed it down, as far up as the delegations go (at most
//! [`MAX_DEPTH`](super::MAX_DEPTH) levels, and only through `delegation` tasks: a chain trigger starts an automation the
//! owner configured, which is not bound by the task that triggered it).
//!
//! * **Policy rules.** A call of the child is judged by the child's own rules and by each ancestor's, as that ancestor's
//!   own task would have been (its origin, engine, project and crewmate files). A `deny` or `hold` of an ancestor binds
//!   the child: "a command the parent's policy denies is denied in the child too". An `allow` of an ancestor grants the
//!   child nothing: the child is allowed only by what its own files say. The most restrictive of all of them wins, the
//!   child's own on a tie. A hit that came from an ancestor says so (`scope: "parent"`).
//! * **Mode.** The child runs in the narrowest permission mode of the lineage: a crewmate in `bypass` that works for one in
//!   `ask` asks.
//! * **Taint** and the `no_auto` rail are inherited when the task is made (`route`).
//!
//! Egress is not here: it is per crewmate user (A4), and a child runs as its own user.

use crate::crew::approval::{self, Call};
use crate::crew::policy::Hit;
use crate::crew::store::{Crewmate, Mode, Task};
use crate::server::Hub;

use super::SOURCE;

/// The most levels walked: the depth limit, plus one for a record that says more than it can.
const MAX_LEVELS: usize = super::MAX_DEPTH as usize + 1;

/// The crewmates and tasks `task` was delegated down from, nearest first. Empty for a task that is not a delegation, and
/// for one whose parent the log no longer has.
pub(crate) fn ancestors(hub: &Hub, task: &Task) -> Vec<(Crewmate, Task)> {
    let mut out = vec![];
    let mut cur = task.clone();
    while out.len() < MAX_LEVELS && cur.source == SOURCE {
        let Some(p) = cur.run.parent.clone() else {
            break;
        };
        let (Ok(crewmate), Some(parent)) = (
            hub.crew.store.load_crewmate(&p.crewmate),
            hub.crew.store.task(&p.crewmate, &p.task),
        ) else {
            break;
        };
        // A record that loops on itself is walked once.
        if out
            .iter()
            .any(|(_, t): &(Crewmate, Task)| t.id == parent.id)
            || parent.id == task.id
        {
            break;
        }
        cur = parent.clone();
        out.push((crewmate, parent));
    }
    out
}

/// `own`, the rule that decides the call under the child's own files, made at most as permissive as what its ancestors'
/// `deny` and `hold` rules say of the same call.
pub(crate) fn restrict(
    hub: &Hub,
    own: Option<Hit>,
    task: Option<&Task>,
    call: &Call,
) -> Option<Hit> {
    let Some(task) = task.filter(|t| t.source == SOURCE) else {
        return own;
    };
    let mut best = own;
    for (crewmate, parent) in ancestors(hub, task) {
        let project = approval::project_key_of(&crewmate);
        let hit = hub.crew.policy.verdict(
            &approval::who_of(&crewmate, Some(&parent), project.as_deref()),
            call,
        );
        let Some(mut hit) = hit.filter(|h| h.effect != crate::crew::policy::Effect::Allow) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|b| hit.effect.rank() > b.effect.rank())
        {
            hit.scope = "parent";
            best = Some(hit);
        }
    }
    best
}

fn rank(mode: Mode) -> u8 {
    match mode {
        Mode::Ask => 0,
        Mode::Edits => 1,
        Mode::Bypass => 2,
    }
}

/// `mode` (the child's own, with the crew's `allow_bypass` already applied) narrowed by every ancestor's current mode.
pub(crate) fn narrow_mode(hub: &Hub, mode: Mode, task: Option<&Task>) -> Mode {
    let Some(task) = task.filter(|t| t.source == SOURCE) else {
        return mode;
    };
    let allow_bypass = hub.crew.store.load_crew_settings().allow_bypass;
    ancestors(hub, task)
        .into_iter()
        .map(|(c, _)| match c.mode {
            Mode::Bypass if !allow_bypass => Mode::Ask,
            m => m,
        })
        .fold(mode, |a, b| if rank(b) < rank(a) { b } else { a })
}
