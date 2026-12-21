//! `session: continue` (#1063) and `per_subject` (#1323): a new task carries on the conversation of an earlier one.
//!
//! Every task has an engine session file of its own (`crew/<id>/sessions/<task>.json`, #1292), so two tasks never write one
//! file whatever the mode. `continue` only decides what a task's file *starts as*: a copy of the session of the crewmate's
//! most recent task that has one (the most recent task of the same automation, when the automation says `continue`), taken
//! when the task's first turn begins (`per_subject`: of the crewmate's most recent task with the same subject, a GitHub issue or
//! pull request or a Telegram chat). From then on the task keeps its own: an answered card, a restart or a held call continue
//! the task's file, never the one it was copied from, and a conversation the engine cannot resume starts a new one once.

use crate::crew::engine;
use crate::crew::store::{Crewmate, CrewmateSession, SessionMode, Task};
use crate::server::Hub;

/// One seed at a time: a task that starts while another is choosing its conversation must see that choice (it is how a second
/// `continue` task finds the first holding the conversation it wants).
static SEEDING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// The newest tasks looked through for the conversation to carry on.
const SCAN: usize = 500;

/// Which earlier tasks a continuing task may carry on after.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The crewmate's most recent task that has a session.
    Crewmate,
    /// The most recent task of the same automation that has one.
    Automation,
    /// The most recent task with this subject (`Task::subject`), whichever automation handled it.
    Subject(String),
}

/// How `task` starts its conversation: `None` for a new one. An automation that names a mode decides for its tasks; one that
/// names none follows the crewmate. A task whose engine keeps no conversation to resume always starts fresh, and so does a
/// `per_subject` task that has no subject. A task of an app's end user (#1317) is always `per_subject`.
pub(crate) fn scope(crewmate: &Crewmate, task: &Task) -> Option<Scope> {
    if !crewmate
        .engine
        .as_ref()
        .is_some_and(|e| engine::continues(&e.kind))
    {
        return None;
    }
    // An app's end user always carries their own conversation on, whatever the crewmate does for its own tasks: one thread for
    // each token, end user and crewmate (`agui::end_user`), and no other person's words in it.
    if task
        .author
        .as_ref()
        .is_some_and(|a| a.kind == crate::crew::author::AuthorKind::EndUser)
    {
        return task.subject().map(Scope::Subject);
    }
    let own = task
        .trigger_id
        .as_deref()
        .and_then(|id| crewmate.triggers.iter().find(|t| t.id == id))
        .and_then(|t| t.session);
    match (own, crewmate.session) {
        (Some(SessionMode::Continue), _) => Some(Scope::Automation),
        (Some(SessionMode::PerSubject), _) | (None, SessionMode::PerSubject) => {
            task.subject().map(Scope::Subject)
        }
        (Some(SessionMode::Fresh), _) | (None, SessionMode::Fresh) => None,
        (None, SessionMode::Continue) => Some(Scope::Crewmate),
    }
}

fn same(a: &CrewmateSession, b: &CrewmateSession) -> bool {
    (a.session_id.is_some() && a.session_id == b.session_id)
        || (a.session_file.is_some() && a.session_file == b.session_file)
}

/// The session a `continue` task starts from, saved as the task's own file; `None` when it starts a new conversation (its mode
/// is `fresh`, nothing earlier has a session, or the conversation cannot be shared with a task that is running it).
///
/// A task that is not the owner's (text a stranger can write reached its prompt) never continues, and neither does a task
/// start from one: a conversation that took such text in would carry it into the owner's next task. The exception is a
/// `per_subject` task: it is about one issue, and whoever wrote on it, the next task about it is as untrusted as the last
/// (held calls, no bypass), so it may carry the conversation on from another untrusted task of that subject, never from one
/// into a trusted task.
pub(super) fn seed(hub: &Hub, crewmate: &Crewmate, task: &Task) -> Option<CrewmateSession> {
    let scope = scope(crewmate, task)?;
    if task.untrusted() && !matches!(scope, Scope::Subject(_)) {
        return None;
    }
    let kind = crewmate.engine.as_ref()?.kind.as_str();
    let store = &hub.crew.store;
    let _one_at_a_time = SEEDING.lock();
    let (from, mut session) = store
        .read_tasks(&crewmate.id, SCAN)
        .into_iter()
        .find_map(|t| {
            if t.id == task.id || t.ts > task.ts || (t.untrusted() && !task.untrusted()) {
                return None;
            }
            match &scope {
                Scope::Automation if t.trigger_id != task.trigger_id => return None,
                Scope::Subject(s) if t.subject().as_deref() != Some(s) => return None,
                _ => {}
            }
            if !store.has_task_session(&crewmate.id, &t.id) {
                return None;
            }
            let s = store.load_task_session(&crewmate.id, &t.id, false);
            (s.session_id.is_some() || s.session_file.is_some()).then_some((t.id, s))
        })?;
    // Another running task holds the same conversation (the one it continues, or a sibling that continued it): two turns on one
    // conversation write one transcript. The engines that can, carry it on in a copy; omp forks by itself when a session is
    // open elsewhere; codex cannot, so this task starts a new one.
    let held = hub
        .crew
        .runners
        .running_tasks(&crewmate.id)
        .into_iter()
        .filter(|r| *r != task.id)
        .any(|r| same(&store.load_task_session(&crewmate.id, &r, false), &session));
    if held {
        if engine::fork(kind) == Some("flag") {
            session.fork = true;
        } else if engine::fork(kind).is_none() {
            hub.crew.audit.record(
                Some(&crewmate.id),
                "session_not_continued",
                serde_json::json!({"task_id": task.id, "from_task": from, "why": "in_use"}),
            );
            return None;
        }
    }
    if let Err(e) = store.save_task_session(&crewmate.id, &task.id, &session) {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {} ({}): cannot save the session it continues: {e}",
            crewmate.id, task.id
        );
        return None;
    }
    hub.crew.audit.record(
        Some(&crewmate.id),
        "session_continued",
        serde_json::json!({"task_id": task.id, "from_task": from, "forked": session.fork, "subject": task.subject()}),
    );
    Some(session)
}

/// Why a `session` setting cannot be kept for this crewmate: a conversation to continue needs a headless engine that keeps one.
pub(crate) fn check(engine_kind: Option<&str>, wanted: SessionMode) -> Result<(), String> {
    if wanted != SessionMode::Fresh && !engine_kind.is_some_and(engine::continues) {
        return Err(match engine_kind {
            Some(k) => format!("{k} keeps no conversation a later task can continue"),
            None => "a session that carries a conversation on needs a crewmate that runs headless on an engine".to_string(),
        });
    }
    Ok(())
}
