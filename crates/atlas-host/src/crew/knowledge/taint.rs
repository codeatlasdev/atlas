//! Which crewmate's writes are tainted, beyond the task the pane key names.
//!
//! Every task of a crewmate runs under one hook token and one Linux user, and the pane key of a request is the caller's
//! own word: a process a task a stranger's text started has left behind can post `knowledge_add` with the pane key of a
//! clean task that runs later. So a crewmate is **marked** when a tainted task starts, and every write it makes is
//! tainted while the mark stands. The mark is cleared only after hostd has ended the crewmate's processes (the spawn
//! helper's `Reap`, which ends every process of its Linux user) once its last tainted task is over; and a task that
//! is still queued or parked counts as live. A crewmate that is not its own Linux user (a development machine) has no
//! helper to ask: the end of the task, which hostd ends as a process tree, is the kill there.
//!
//! When the helper binds a hook call to the task that made it (#972, `hook_binding`), the forgery itself is closed and
//! none of that is needed: the taint is the calling task's own (`agent::caller`), a process a task left behind descends
//! from no live task and is refused, so no mark is set and nothing ends every process of the user. The task's own
//! sessions end with it, as for any task (`launch::Session`), and another session of the crewmate (an engine's login
//! terminal, a clean sibling's turn) is left alone. Only a crewmate whose calls are not bound keeps the mark and `Reap`.

use std::io;

use crate::crew::now_s;
use crate::crew::store::{Taint, Task, TaskState};
use crate::server::Hub;

/// How many of a crewmate's newest tasks are looked at for the ones that are live.
const WINDOW: usize = 200;

/// What a test says the helper does when asked to end a crewmate's processes (and what else happens meanwhile).
#[cfg(test)]
type TestReap = std::sync::Arc<dyn Fn() -> io::Result<()> + Send + Sync>;
#[cfg(test)]
static TEST_REAP: crate::crew::test_scope::PerRuntime<TestReap> =
    crate::crew::test_scope::PerRuntime::new();

/// The helper ends the processes (`Some(true)`), cannot (`Some(false)`), or is the real one (`None`).
#[cfg(all(test, unix))]
pub(crate) fn set_test_reap(works: Option<bool>) {
    TEST_REAP.set(works.map(|ok| -> TestReap {
        std::sync::Arc::new(move || {
            if ok {
                Ok(())
            } else {
                Err(io::Error::other("the helper cannot end processes"))
            }
        })
    }));
}

/// The helper runs `during` while it ends the processes, then succeeds: a tainted task that starts in that time.
#[cfg(all(test, unix))]
pub(crate) fn set_test_reap_during(during: impl Fn() + Send + Sync + 'static) {
    TEST_REAP.set(Some(std::sync::Arc::new(move || {
        during();
        Ok(())
    })));
}

fn live(t: &Task) -> bool {
    matches!(
        t.state,
        TaskState::Queued | TaskState::Running | TaskState::WaitingAction
    )
}

/// The taint of the first live task of `crewmate_id` that has one, apart from `except`.
pub(crate) fn live_taint(hub: &Hub, crewmate_id: &str, except: Option<&str>) -> Option<Taint> {
    hub.crew
        .store
        .read_tasks(crewmate_id, WINDOW)
        .iter()
        .filter(|t| live(t) && Some(t.id.as_str()) != except)
        .find_map(Task::taint)
}

/// Whether the spawn helper binds the hook calls of `crewmate_id` to their task (#972): an isolated crewmate and a helper
/// that advertises `peer_task`. Then the taint follows the task and the crewmate is never marked. A helper that cannot be
/// asked is not binding: the mark and the `Reap` of the older rule stay.
fn binds(hub: &Hub, crewmate_id: &str) -> bool {
    #[cfg(unix)]
    if let Some((setup, _)) = hub
        .crew
        .store
        .isolation()
        .zip(hub.crew.store.isolated(crewmate_id))
    {
        let client = crate::crew::spawn::client::Client::at(&setup.socket);
        return blocking(|| client.about()).is_ok_and(|a| {
            a.caps
                .iter()
                .any(|c| c == crate::crew::spawn::protocol::CAP_PEER_TASK)
        });
    }
    let _ = (hub, crewmate_id);
    false
}

/// Run a call to the helper, which blocks, where it may.
#[cfg(unix)]
fn blocking<R>(f: impl FnOnce() -> R) -> R {
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(f)
        }
        _ => f(),
    }
}

/// A task started: one a stranger's text led to marks its crewmate, unless its calls are bound to their task.
pub(crate) fn task_started(hub: &Hub, crewmate_id: &str, task: &Task) {
    if let Some(taint) = task.taint().filter(|_| task.untrusted())
        && !binds(hub, crewmate_id)
    {
        hub.crew.knowledge.mark(crewmate_id, &taint, now_s());
    }
}

/// A task of `crewmate_id` ended (`ending` is its id: its stored state may still say it runs). When no tainted task is
/// live and none runs at all (ending the processes of the user would end a clean task's too), they are ended and the
/// mark goes; if they cannot be ended, it stays.
pub(crate) fn task_ended(hub: &Hub, crewmate_id: &str, ending: &str) {
    // The generation read here is what the clearing is allowed to clear: a tainted task that starts while the processes
    // are being ended brings its own, and its mark stays.
    let Some((_, generation)) = hub.crew.knowledge.mark_state(crewmate_id) else {
        return;
    };
    // The calls are bound now: a leftover is refused whatever it names, so a mark an unbound time left goes without ending
    // the user's processes.
    if binds(hub, crewmate_id) {
        hub.crew.knowledge.unmark_if(crewmate_id, generation);
        return;
    }
    let others: Vec<Task> = hub
        .crew
        .store
        .read_tasks(crewmate_id, WINDOW)
        .into_iter()
        .filter(|t| live(t) && t.id != ending)
        .collect();
    if others
        .iter()
        .any(|t| t.untrusted() || t.state == TaskState::Running)
    {
        return;
    }
    match reap(hub, crewmate_id) {
        Ok(()) => hub.crew.knowledge.unmark_if(crewmate_id, generation),
        Err(e) => {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: knowledge: the processes of {crewmate_id} were not ended, its writes stay marked: {e}"
            );
        }
    }
}

/// End every process of the crewmate's Linux user.
pub(crate) fn reap(hub: &Hub, crewmate_id: &str) -> io::Result<()> {
    #[cfg(test)]
    if let Some(reap) = TEST_REAP.get() {
        return reap();
    }
    #[cfg(unix)]
    if let Some((setup, iso)) = hub
        .crew
        .store
        .isolation()
        .zip(hub.crew.store.isolated(crewmate_id))
    {
        let client = crate::crew::spawn::client::Client::at(&setup.socket);
        return blocking(|| client.reap(&iso.user));
    }
    let _ = (hub, crewmate_id);
    Ok(())
}
