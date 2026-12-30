//! The stricter of a delegated task's own authority and its ancestors' (RFC 15.6: a delegation never raises authority).
//!
//! A delegated task is bound by every crewmate that handed it down, as far up as the delegations go (at most
//! [`MAX_DEPTH`](super::MAX_DEPTH) levels, and only through `delegation` tasks: a chain trigger starts an automation the
//! owner configured, which is not bound by the task that triggered it).
//!
//! What binds it is a **copy** made when the child is made (`run.inherited`, [`snapshot`]): its ancestors' restrictions as
//! they were then, kept with the task. The parent's task ending, its crewmate being deleted, the repository's rules of the
//! parent's task being forgotten or the owner editing a file later do not loosen it. A delegated task with no such copy,
//! or whose ancestors' files could not be read, asks for every call. In `bypass` nothing asks: an ancestor's `deny` still
//! denies, its `hold` does not hold, and files that could not be read deny.
//!
//! * **Policy rules.** A call of the child is judged by the child's own rules and by the `deny` and `hold` rules of each
//!   ancestor's files (crew, project, crewmate, and the repository's own), judged for the origin and engine of that
//!   ancestor's task. "A command the parent's policy denies is denied in the child too". An `allow` of an ancestor grants
//!   the child nothing: the child is allowed only by what its own files say. The most restrictive of all of them wins, the
//!   child's own on a tie. A hit that came from an ancestor says so (`scope: "parent"`).
//! * **Mode.** The child runs in the narrower permission mode of its own and the lineage's. A crewmate in `bypass` is the
//!   exception: its owner said it never asks, so it does not ask for whom it works either (`crew::bypass`).
//! * **Taint** and the `no_auto` rail are inherited when the task is made (`route`).
//!
//! Egress is not here: it is per crewmate user (A4), and a child runs as its own user.

use crate::crew::approval::{self, Call};
use crate::crew::policy::{self, Effect, Hit};
use crate::crew::store::{Crewmate, Inherited, Level, Mode, Task};
use crate::server::Hub;

use super::SOURCE;

fn rank(mode: Mode) -> u8 {
    match mode {
        Mode::Ask => 0,
        Mode::Edits => 1,
        Mode::Bypass => 2,
    }
}

fn narrower(a: Mode, b: Mode) -> Mode {
    if rank(b) < rank(a) { b } else { a }
}

/// What a task delegated by `parent` (a task of `from`) inherits, as of now: the restrictions its ancestors already had,
/// plus `from`'s own. The child keeps this copy (`run.inherited`) and is bound by it for as long as it lives; nothing
/// that happens to the parent's task, the parent's crewmate or the owner's files afterwards loosens it. An ancestor
/// whose files cannot be read is not skipped: the child asks for every call (`unreadable`).
pub(crate) fn snapshot(hub: &Hub, from: &Crewmate, parent: &Task) -> Inherited {
    let mut inherited = match (&parent.run.inherited, parent.source == SOURCE) {
        (Some(i), _) => i.clone(),
        (None, true) => unreadable("the task that delegated this has no record of what bound it"),
        (None, false) => Inherited {
            // No ancestor restricts it: the widest mode there is.
            mode: Mode::Bypass,
            levels: vec![],
            unreadable: None,
        },
    };
    inherited.mode = narrower(
        inherited.mode,
        hub.crew.store.load_crew_settings().allowed(from.mode),
    );
    let project = approval::project_key_of(from);
    let who = approval::who_of(from, Some(parent), project.as_deref());
    match hub.crew.policy.restrictions(&who) {
        Ok(rules) if rules.is_empty() => {}
        Ok(rules) => inherited.levels.push(Level {
            origin: parent.origin(),
            engine: who.engine.to_string(),
            rules,
        }),
        Err(why) => {
            inherited.unreadable = Some(why);
            inherited.mode = Mode::Ask;
        }
    }
    inherited
}

fn unreadable(why: &str) -> Inherited {
    Inherited {
        mode: Mode::Ask,
        levels: vec![],
        unreadable: Some(why.to_string()),
    }
}

/// `own`, the rule that decides the call under the child's own files, made at most as permissive as what its ancestors'
/// `deny` and `hold` rules said of the same call when the child was made. A delegated task with no record of them is
/// held on every call.
pub(crate) fn restrict(own: Option<Hit>, task: Option<&Task>, call: &Call) -> Option<Hit> {
    // A delegated task, or any task that carries what bound others (`standing` copies the rules of a crewmate's other running
    // tasks onto the one a call names).
    let Some(task) = task.filter(|t| t.source == SOURCE || t.run.inherited.is_some()) else {
        return own;
    };
    let missing = unreadable("this delegated task has no record of what bound it");
    let inherited = task.run.inherited.as_ref().unwrap_or(&missing);
    let mut best = own;
    let found = inherited
        .unreadable
        .iter()
        .map(|why| Hit::unreadable(std::slice::from_ref(why)))
        .chain(
            inherited
                .levels
                .iter()
                .filter_map(|l| policy::verdict_over(&l.rules, l.origin, &l.engine, call)),
        );
    for mut hit in found {
        if hit.scope != "policy" {
            hit.scope = "parent";
        }
        match best.as_mut() {
            // Two holds that conditions may lift: both must hold. A plain hold of either side stands whatever the other
            // says: conditions never loosen a hold of an ancestor that has none.
            Some(b) if b.effect == Effect::Hold && hit.effect == Effect::Hold => {
                if hit.conditions.is_empty() {
                    if !b.conditions.is_empty() {
                        *b = hit;
                    }
                } else if !b.conditions.is_empty() {
                    b.conditions.extend(hit.conditions);
                }
            }
            Some(b) if hit.effect.rank() <= b.effect.rank() => {}
            _ => best = Some(hit),
        }
    }
    best
}

/// `mode` (the child's own, with the crew's `allow_bypass` already applied) narrowed by the lineage's, as it was when the
/// child was made. `ask` for a delegated task with no record of it. Bypass is not narrowed.
pub(crate) fn narrow_mode(mode: Mode, task: Option<&Task>) -> Mode {
    let Some(task) = task.filter(|t| t.source == SOURCE && mode != Mode::Bypass) else {
        return mode;
    };
    narrower(
        mode,
        task.run.inherited.as_ref().map_or(Mode::Ask, |i| i.mode),
    )
}

/// Whether hostd can make `inherited` bind a task of `to`: its calls go through hostd's approval (`approval::can_ask`),
/// or the lineage is no narrower than `to` already is (bypass, and no rule that `to`'s own files lack).
pub(crate) fn binds(hub: &Hub, to: &Crewmate, inherited: &Inherited) -> bool {
    if approval::unattended_ok(hub, to) {
        return true;
    }
    if inherited.mode != Mode::Bypass || inherited.unreadable.is_some() {
        return false;
    }
    let project = approval::project_key_of(to);
    let own = hub
        .crew
        .policy
        .restrictions(&approval::who_of(to, None, project.as_deref()));
    match own {
        Ok(own) => inherited
            .levels
            .iter()
            .all(|l| l.rules.iter().all(|r| own.contains(r))),
        Err(_) => false,
    }
}

/// What `task` carries of a delegation's restrictions: its copy, or (for a delegated task that has none) the record that
/// asks for everything. `None` for a task no delegation made.
fn carried(task: &Task) -> Option<Inherited> {
    match (&task.run.inherited, task.source == SOURCE) {
        (Some(i), _) => Some(i.clone()),
        (None, true) => Some(unreadable(
            "a task of this crewmate was delegated and has no record of what bound it",
        )),
        (None, false) => None,
    }
}

/// [`standing`] over the tasks of `from` that its runner holds now (a task parked on a card is held too): what a call that
/// names `claimed` (a pane key, the caller's own word) is judged as, by delegation and by every in-hostd route that reads
/// a secret or a repository token.
pub(crate) fn standing_of(hub: &Hub, from: &Crewmate, claimed: Task) -> Task {
    let running = hub
        .crew
        .runners
        .running_tasks(&from.id)
        .into_iter()
        .filter_map(|id| hub.crew.store.task(&from.id, &id));
    standing(hub, from, running, claimed)
}

/// The task a delegation of `claimed`'s crewmate derives from. Every task of a crewmate runs under one token and one
/// Linux user, so the pane key of a request names a task the caller may not be; the child therefore inherits the worst of
/// the crewmate's running tasks: the deepest depth, every crewmate of any chain, the taint of any of them, the
/// least trusted origin and the narrowest restrictions. `claimed` still is the parent in every record (its id, and the wait).
///
/// A sibling also brings **its own** standing: one copied level of its restrictions, judged for the origin it was started with
/// and with its repository's rules, so claiming the owner's pane does not drop what binds an automatic task.
pub(crate) fn standing(
    hub: &Hub,
    from: &Crewmate,
    running: impl IntoIterator<Item = Task>,
    claimed: Task,
) -> Task {
    let mut eff = claimed;
    let own_origin = eff.origin();
    let mut worst = own_origin;
    let own = eff.clone();
    let mut inherited = carried(&eff);
    let project = approval::project_key_of(from);
    for t in running.into_iter().filter(|t| t.id != eff.id) {
        let who = approval::who_of(from, Some(&t), project.as_deref());
        let mut level = match hub.crew.policy.restrictions(&who) {
            Ok(rules) => Some(Inherited {
                mode: Mode::Bypass,
                levels: if rules.is_empty() {
                    vec![]
                } else {
                    vec![Level {
                        origin: t.origin(),
                        engine: who.engine.to_string(),
                        rules,
                    }]
                },
                unreadable: None,
            }),
            Err(why) => Some(unreadable(&why)),
        };
        // The origin too: a task a stranger's text started (a trigger with `allow_auto` carries no taint) that names the
        // owner's running task is still judged as the stranger's.
        if worse(t.origin(), worst) {
            worst = t.origin();
        }
        eff.run.depth = eff.run.depth.max(t.run.depth);
        // A read-only task beside it binds what it delegates too: claiming another task's pane does not lift the flag.
        eff.read_only |= t.read_only;
        if eff.run.taint.is_none() {
            eff.run.taint = t.taint();
        }
        for c in &t.chain {
            if !eff.chain.contains(c) {
                eff.chain.push(c.clone());
            }
        }
        // The sibling's own level, then what it carried from its ancestors.
        for theirs in [level.take(), carried(&t)].into_iter().flatten() {
            inherited = Some(match inherited {
                None => theirs,
                Some(mine) => Inherited {
                    mode: narrower(mine.mode, theirs.mode),
                    levels: [mine.levels, theirs.levels].concat(),
                    unreadable: mine.unreadable.or(theirs.unreadable),
                },
            });
        }
    }
    // The claimed task keeps what binds it under its own origin: a rule for owner tasks does not stop applying to it because
    // a less trusted task runs beside it (the call is judged under the worst origin, and under this level too).
    if worst != own_origin {
        let who = approval::who_of(from, Some(&own), project.as_deref());
        let level = match hub.crew.policy.restrictions(&who) {
            Ok(rules) if rules.is_empty() => None,
            Ok(rules) => Some(Inherited {
                mode: Mode::Bypass,
                levels: vec![Level {
                    origin: own_origin,
                    engine: who.engine.to_string(),
                    rules,
                }],
                unreadable: None,
            }),
            Err(why) => Some(unreadable(&why)),
        };
        if let Some(theirs) = level {
            inherited = Some(match inherited {
                None => theirs,
                Some(mine) => Inherited {
                    mode: narrower(mine.mode, theirs.mode),
                    levels: [mine.levels, theirs.levels].concat(),
                    unreadable: mine.unreadable.or(theirs.unreadable),
                },
            });
        }
    }
    eff.run.inherited = inherited;
    eff.started_by = Some(worst);
    eff
}

/// Whether `a` is a less trusted way to start a task than `b`: stranger, then delegated, then automatic, then the owner.
fn worse(a: crate::crew::policy::Origin, b: crate::crew::policy::Origin) -> bool {
    use crate::crew::policy::Origin::*;
    let rank = |o| match o {
        Owner => 0,
        Automatic => 1,
        Delegated => 2,
        Stranger => 3,
    };
    rank(a) > rank(b)
}
