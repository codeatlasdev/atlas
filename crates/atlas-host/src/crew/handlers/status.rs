//! `crewmate_pause`, `crewmate_resume`, `crewmate_archive` (#685): one crewmate's status (`store::Status`).
//!
//! Pausing cancels the running task (`cancelled`, error `paused`, whatever engine runs it) and holds the
//! queue and every automation (`CrewHub::may_start`); the other crewmates keep running. Archiving does the
//! same and also refuses new tasks (`crew.crewmate.archived`); every file stays. Resuming is the way back
//! from both. Each command is idempotent (a phone button can be tapped twice), audited with who asked, and
//! ends in `crewmate_updated` so every client reads the list again.

use serde_json::{Value, json};

use super::super::approval::owner_only;
use super::super::store::Status;
use super::super::{events, runner};
use crate::server::Hub;
use atlas_core::progress::Coded;
use atlas_core::progress::Failure;

/// `crew.crewmate.archived`: a task was sent to an archived crewmate.
pub(crate) const ARCHIVED: &str = "crew.crewmate.archived";

pub(crate) fn archived(id: &str) -> Coded {
    Coded::new(
        ARCHIVED,
        json!({"id": id}),
        format!("crewmate {id} is archived"),
    )
}

/// What `crewmate_pause` / `crewmate_resume` / `crewmate_archive` ask for.
#[derive(Clone, Copy)]
pub(crate) enum Change {
    Pause,
    Resume,
    Archive,
}

/// Apply `change` to crewmate `id` for `origin` (`Hub::origin_of`: `desktop`, `phone:<node>`,
/// `telegram:<chat>`). A crewmate's own process (`crewmate:<id>`) is refused: it would stop itself, or lift
/// what the owner put on it. Replies `{id, status}` with the status the crewmate has afterwards.
pub(crate) fn change(hub: &Hub, id: &str, change: Change, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    owner_only(origin, "pause, resume or archive a crewmate")?;
    let store = &hub.crew.store;
    if store.load_crewmate(id).is_err() {
        return Err(format!("crewmate {id} not found").into());
    }
    let before = store.crewmate_status(id);
    let to = match (change, before) {
        (Change::Pause, Status::Active) => Status::Paused,
        // Pausing an archived crewmate would lift the archive: it stays archived (`resume` restores it).
        (Change::Pause, s) => s,
        (Change::Resume, _) => Status::Active,
        (Change::Archive, _) => Status::Archived,
    };
    // The status is stored before the task is cancelled: a worker that pops between the two sees the hold.
    store
        .set_crewmate_status(id, to)
        .map_err(|e| format!("set_crewmate_status: {e}"))?;
    // An archived crewmate is nobody's first mate any more; the bot says so on the next message that names no crewmate.
    if to == Status::Archived
        && let Ok(c) = store.load_crewmate(id)
    {
        store.clear_first_mate_of(id, Some(&c.name));
    }
    if to != Status::Active {
        cancel_running(hub, id);
    } else if before != Status::Active {
        runner::resume_all(hub);
    }
    if to != before {
        let kind = match to {
            Status::Active => "crewmate_resumed",
            Status::Paused => "crewmate_paused",
            Status::Archived => "crewmate_archived",
        };
        hub.crew.audit.record(
            Some(id),
            kind,
            json!({"from": before.as_str(), "device": origin}),
        );
    }
    hub.broadcast(events::crewmate_updated(id));
    Ok(json!({"id": id, "status": to.as_str()}))
}

/// End the tasks this crewmate is running (`cancelled`, error `paused`): a claude, codex, opencode or omp turn
/// and its child processes, or the pty an agent runs in. Its queue stays.
pub(crate) fn cancel_running(hub: &Hub, id: &str) {
    for task_id in hub.crew.runners.running_tasks(id) {
        if let Err(e) = runner::cancel_with(hub, &hub.crew.store, id, &task_id, Some("paused")) {
            // i18n-ignore: log
            eprintln!("atlas crew: pause: cannot cancel task {task_id} of {id}: {e}");
        }
    }
}
