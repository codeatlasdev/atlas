//! A crewmate's own dev environment (W4 of the crew roadmap, #695): the project's services for ITS task work tree, and
//! the gate through the heavy queue.
//!
//! # What a crewmate gets
//!
//! The project tools of the atlas MCP server, scoped to the task's work tree: `atlas_status`, `atlas_start_service`,
//! `atlas_stop_service`, `atlas_logs`, `atlas_logs_search`, `atlas_wait_ready` and `atlas_url` ([`TOOLS`]), served by
//! `atlas mcp --crewmate` (`crew::mcp`). The root is never the agent's to name: hostd answers each call with the
//! task's own work tree ([`Devenv::authorize`]), so another worktree, or the owner's own `atlas dev`, is out of reach
//! of the tools. And the `gate` tool ([`gate`]): the profile's gate, run by hostd through `atlas run --heavy` (the
//! machine-wide queue), its exit code recorded for the review.
//!
//! # What the profile decides
//!
//! `atlas_start_service` and `atlas_stop_service` work only for a service the repository's profile lists
//! (`.atlas/crew.yaml`, `services`), read when the task started (`runner::profile`) and kept here: what the agent
//! writes into the file during the task changes nothing. A repository that lists none (ac: its stack is a person's)
//! gets every start refused with the reason, and a repository without a profile gets no dev environment at all.
//! Each refusal is audited (`devenv_denied`), each start or stop of a service too (`devenv_call`).
//!
//! # Ports
//!
//! Two worktrees of one repository on one machine do not get ports of their own from Atlas: a fixed `port` is the
//! same number in both, and the second server cannot bind it (`crates/atlas-cli/tests/worktree_ports.rs`). The
//! runtime's own answer is `ATLAS_PORT_OFFSET`, which shifts every fixed port of a run (`port: auto` already leases
//! one per checkout and is not shifted). So every task whose profile lists services gets its own offset, a multiple
//! of 100 no other task of the server holds, in the environment of everything it runs ([`Devenv::env`]): the agent,
//! the tools and the gate.
//!
//! # When it ends
//!
//! The services a task started stop when the task ends, by any end (done, failed, cancelled): `atlas down --dir
//! <work tree>`, the runtime's own stop (its pids file and exact PIDs, never a port kill), run as the crewmate's own
//! user when it has one ([`release`]). What a hostd that stopped leaves behind is on disk
//! (`crew/<id>/devenv/<task>.json`) and stopped at the next start ([`sweep`]).

pub(crate) mod gate;

use std::collections::HashMap;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::crew::engine::TurnCancel;
use crate::crew::engine::launch::{Cmd, exit_error, output};
use crate::crew::profile::{self, Profile};
use crate::crew::runner::isolation::Ctx;
use crate::crew::store::review::ReviewGate;
use crate::server::Hub;

/// The project tools a crewmate is offered, by the name the atlas MCP server gives them.
pub(crate) const TOOLS: [&str; 7] = [
    "atlas_status",
    "atlas_start_service",
    "atlas_stop_service",
    "atlas_logs",
    "atlas_logs_search",
    "atlas_wait_ready",
    "atlas_url",
];

/// The tools that start or stop a service: the profile's list applies to them.
fn names_a_service(tool: &str) -> bool {
    matches!(tool, "atlas_start_service" | "atlas_stop_service")
}

/// Offsets are multiples of this (what the desktop gives a worktree: 100, 200, ...).
const STEP: u16 = 100;
/// How many tasks with services run at once on a server: the offsets go up to `STEP * SLOTS`, which keeps a port in
/// the usual range of dev servers well under 65535.
const SLOTS: u16 = 30;

/// What hostd keeps for one running task whose repository has a profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub crewmate_id: String,
    pub task_id: String,
    /// The task's work tree: the root of every tool.
    pub work: String,
    /// The profile's `services`, as they were when the task started.
    pub services: Vec<String>,
    /// The profile's `gate`.
    pub gate: Option<String>,
    /// The task's `ATLAS_PORT_OFFSET`; `None` for a repository that lists no services.
    pub offset: Option<u16>,
    /// A service was started (or asked for): the stack is stopped when the task ends.
    #[serde(default)]
    pub used: bool,
    /// The last run of the gate (`gate`).
    #[serde(default)]
    pub gate_run: Option<ReviewGate>,
}

/// The dev environments of the running tasks, by task id.
#[derive(Default)]
pub(crate) struct Devenv(Mutex<HashMap<String, Entry>>);

/// Test-only: the program hostd runs for `atlas ...` instead of its own executable (a test binary is not `atlas`).
/// Per test runtime, like the engine program override.
#[cfg(test)]
pub(crate) static TEST_ATLAS: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

/// How long one `atlas down` of an ended task may take before it is killed and tried again. It gives up on its own
/// after 15 s; a start of the crewmate's next task must never wait on one that hangs.
const DOWN_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// [`DOWN_LIMIT`], or what a test shortened it to. Also the pause before a stop that failed is tried again.
pub(crate) fn down_limit() -> std::time::Duration {
    #[cfg(test)]
    if let Some(d) = TEST_DOWN_LIMIT.get() {
        return d;
    }
    DOWN_LIMIT
}

/// Test-only: a shortened [`DOWN_LIMIT`].
#[cfg(test)]
pub(crate) static TEST_DOWN_LIMIT: crate::crew::test_scope::PerRuntime<std::time::Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// How long the clean-up of an ended task may fail to stop its services before the next task stops waiting for it.
pub(crate) const GIVE_UP: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// [`GIVE_UP`], or what a test shortened it to.
pub(crate) fn give_up() -> std::time::Duration {
    #[cfg(test)]
    if let Some(d) = TEST_GIVE_UP.get() {
        return d;
    }
    GIVE_UP
}

/// Test-only: a shortened [`GIVE_UP`].
#[cfg(test)]
pub(crate) static TEST_GIVE_UP: crate::crew::test_scope::PerRuntime<std::time::Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// Test-only: the process registry hostd reads instead of the machine's.
#[cfg(test)]
pub(crate) static TEST_HYGIENE: crate::crew::test_scope::PerRuntime<std::path::PathBuf> =
    crate::crew::test_scope::PerRuntime::new();

/// The `atlas` hostd runs for `atlas down` and `atlas run --heavy`: its own executable.
pub(crate) fn atlas_exe() -> String {
    #[cfg(test)]
    if let Some(p) = TEST_ATLAS.get() {
        return p;
    }
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "atlas".into())
}

fn record_path(hub: &Hub, crewmate_id: &str, task_id: &str) -> std::path::PathBuf {
    hub.crew
        .store
        .crewmate_dir(crewmate_id)
        .join("devenv")
        .join(format!("{task_id}.json"))
}

impl Devenv {
    /// The task's repository has `profile` (`None`: none, or the owner overrode it): remember what the agent may do
    /// with the project, and give the task its port offset when the profile lists services. A task that runs again
    /// (a retry) is adopted again from scratch: its first run's services were stopped when that run ended.
    pub(crate) fn adopt(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        work: &str,
        profile: Option<&Profile>,
    ) {
        let Some(p) = profile else {
            self.0.lock().remove(task_id);
            return;
        };
        let mut map = self.0.lock();
        let offset = if p.services.is_empty() {
            None
        } else {
            match map.get(task_id).and_then(|e| e.offset) {
                Some(kept) => Some(kept),
                None => free_offset(&map),
            }
        };
        let entry = Entry {
            crewmate_id: crewmate_id.to_string(),
            task_id: task_id.to_string(),
            work: work.to_string(),
            services: p.services.clone(),
            gate: p.gate.clone(),
            offset,
            used: map.get(task_id).is_some_and(|e| e.used),
            gate_run: map.get(task_id).and_then(|e| e.gate_run.clone()),
        };
        save(hub, &entry);
        map.insert(task_id.to_string(), entry);
    }

    /// The environment of everything the task runs: its port offset, when it has one.
    pub(crate) fn env(&self, task_id: &str) -> Vec<(String, String)> {
        self.0
            .lock()
            .get(task_id)
            .and_then(|e| e.offset)
            .map(|n| {
                vec![(
                    atlas_tui::config::PORT_OFFSET_ENV.to_string(),
                    n.to_string(),
                )]
            })
            .unwrap_or_default()
    }

    pub(crate) fn entry(&self, task_id: &str) -> Option<Entry> {
        self.0.lock().get(task_id).cloned()
    }

    /// May the crewmate's agent call `tool` with `args`? `Ok` carries where to run it (`root`, the task's work tree)
    /// and the port offset the tool needs in its environment; `Err` is the reason, in the words the agent reads.
    pub(crate) fn authorize(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let denied = |reason: String| {
            hub.crew.audit.record(
                Some(crewmate_id),
                "devenv_denied",
                json!({"task_id": task_id, "tool": tool, "service": args["service"], "reason": reason}),
            );
            Err(reason)
        };
        if !TOOLS.contains(&tool) {
            return Err(format!(
                "{tool} is not a tool of this task's dev environment"
            ));
        }
        let mut map = self.0.lock();
        let Some(entry) = map
            .get_mut(task_id)
            .filter(|e| e.crewmate_id == crewmate_id)
        else {
            return denied(format!(
                "this task has no dev environment: its repository has no {} for hostd to read when the task started",
                profile::PATH
            ));
        };
        if names_a_service(tool) {
            let Some(service) = args["service"].as_str().filter(|s| !s.trim().is_empty()) else {
                return Err(format!("{tool}: 'service' is required"));
            };
            if entry.services.is_empty() {
                return denied(format!(
                    "the project profile ({}) of this repository lists no services: its dev stack is not for an \
                     agent to start. Read its state with the repository's own status command and report a stack \
                     that is down instead of starting it",
                    profile::PATH
                ));
            }
            if !entry.services.iter().any(|s| s == service) {
                return denied(format!(
                    "{service} is not a service the project profile ({}) lists ({}): ask the owner to add it \
                     there, or work without it",
                    profile::PATH,
                    entry.services.join(", ")
                ));
            }
            if tool == "atlas_start_service" && !entry.used {
                entry.used = true;
                save(hub, entry);
            }
            hub.crew.audit.record(
                Some(crewmate_id),
                "devenv_call",
                json!({"task_id": task_id, "tool": tool, "service": service}),
            );
        }
        Ok(json!({"root": entry.work, "offset": entry.offset}))
    }

    /// Record a run of the gate for the task (the review shows it).
    pub(crate) fn set_gate_run(&self, hub: &Hub, task_id: &str, run: ReviewGate) {
        if let Some(entry) = self.0.lock().get_mut(task_id) {
            entry.gate_run = Some(run);
            save(hub, entry);
        }
    }

    fn get(&self, task_id: &str) -> Option<Entry> {
        self.0.lock().get(task_id).cloned()
    }

    fn take(&self, task_id: &str) -> Option<Entry> {
        self.0.lock().remove(task_id)
    }
}

/// The lowest offset no entry holds.
fn free_offset(map: &HashMap<String, Entry>) -> Option<u16> {
    (1..=SLOTS)
        .map(|i| i * STEP)
        .find(|n| !map.values().any(|e| e.offset == Some(*n)))
}

/// The entry on disk, for a hostd that stops before the task ends (`sweep`). A failure is logged: the task goes on,
/// and a runner a stopped hostd leaves behind is the cost.
fn save(hub: &Hub, entry: &Entry) {
    let path = record_path(hub, &entry.crewmate_id, &entry.task_id);
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            atlas_core::fs::write_atomic(
                &path,
                &serde_json::to_vec(entry).unwrap_or_default(),
                atlas_core::fs::Mode::Exact(0o600),
            )
        });
    if let Err(e) = written {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {} task {}: cannot record its dev environment: {e}",
            entry.crewmate_id, entry.task_id
        );
    }
}

/// `atlas down --dir <work>` as the crewmate's own user (or hostd's): the runtime stops its services by its pids
/// file and exact PIDs. A work tree nothing runs in is `Ok`.
async fn down(hub: &Hub, crewmate_id: &str, work: &str) -> Result<(), String> {
    let exec = Ctx::of(hub, crewmate_id).exec();
    let mut cmd = Cmd::new(&atlas_exe(), work);
    cmd.args(["down".to_string(), "--dir".into(), work.to_string()]);
    let out = output(&exec, cmd, &TurnCancel::new(), "atlas down").await?;
    if out.success() {
        Ok(())
    } else {
        Err(exit_error("atlas down", &out))
    }
}

/// A task's run is over (any end): stop what it started and forget its entry. Before the work tree goes. A stop that
/// fails keeps the entry, so no other task is given its ports, and the caller tries again.
pub(crate) async fn release(hub: &Hub, task_id: &str) -> Result<(), String> {
    let Some(entry) = hub.crew.devenv.get(task_id) else {
        return Ok(());
    };
    stop(hub, &entry).await?;
    hub.crew.devenv.take(task_id);
    let _ = std::fs::remove_file(record_path(hub, &entry.crewmate_id, &entry.task_id));
    Ok(())
}

/// Stop the stack of `entry` when it started one.
async fn stop(hub: &Hub, entry: &Entry) -> Result<(), String> {
    if !entry.used {
        return Ok(());
    }
    // `atlas down` asks the stack through what is in `<work>/.logs`: with the folder gone nothing can be asked.
    if matches!(std::fs::metadata(&entry.work), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return if stack_may_live(hub, entry) {
            // i18n-ignore: the audit's error detail
            Err("the work folder is gone and a service of it may still run".to_string())
        } else {
            Ok(())
        };
    }
    // A task that stopped waiting for this one runs in the same folder: `atlas down` there would take its services.
    if folder_in_use(hub, entry) {
        // i18n-ignore: the audit's error detail
        return Err("a later task is running in the work folder".to_string());
    }
    let limit = down_limit();
    tokio::time::timeout(limit, down(hub, &entry.crewmate_id, &entry.work))
        .await
        // i18n-ignore: the audit's error detail
        .unwrap_or_else(|_| Err(format!("atlas down: no end after {limit:?}")))
}

/// Whether another task that has not ended works in the folder of `entry`.
fn folder_in_use(hub: &Hub, entry: &Entry) -> bool {
    let others: Vec<String> = hub
        .crew
        .devenv
        .0
        .lock()
        .values()
        .filter(|e| e.task_id != entry.task_id && e.work == entry.work)
        .map(|e| e.task_id.clone())
        .collect();
    others.iter().any(|id| {
        hub.crew
            .store
            .task(&entry.crewmate_id, id)
            .is_some_and(|t| {
                !matches!(
                    t.state,
                    crate::crew::store::TaskState::Done
                        | crate::crew::store::TaskState::Failed
                        | crate::crew::store::TaskState::Cancelled
                )
            })
    })
}

/// Whether a service started in the (gone) folder of `entry` may still run: the machine's process registry says so.
/// An isolated crewmate's registry is its own user's and hostd cannot read it, so it may.
fn stack_may_live(hub: &Hub, entry: &Entry) -> bool {
    use atlas_core::hygiene::{Owner, Registry};
    if hub.crew.store.isolated(&entry.crewmate_id).is_some() {
        return true;
    }
    #[cfg(test)]
    let registry = TEST_HYGIENE
        .get()
        .map_or_else(Registry::open, |d| Registry::at(&d));
    #[cfg(not(test))]
    let registry = Registry::open();
    let work = resolved(&entry.work);
    registry.roots().iter().any(|r| {
        let root = Owner {
            pid: r.pid,
            start: r.start,
        };
        r.project.as_deref().is_some_and(|p| resolved(p) == work)
            && (root.alive() || r.owner.alive())
    })
}

/// `path` with the links of its existing part resolved: a gone folder cannot be resolved whole.
fn resolved(path: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(path);
    path.ancestors()
        .find_map(|a| {
            let real = a.canonicalize().ok()?;
            Some(real.join(path.strip_prefix(a).ok()?))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// Audit a stop that failed (`devenv_stop_failed`).
pub(crate) fn stop_failed(hub: &Hub, crewmate_id: &str, task_id: &str, error: &str) {
    hub.crew.audit.record(
        Some(crewmate_id),
        "devenv_stop_failed",
        json!({"task_id": task_id, "error": error}),
    );
}

/// What a hostd that stopped left on disk.
fn leftovers(hub: &Hub) -> Vec<Entry> {
    let mut found = vec![];
    for crewmate in hub.crew.store.list_crewmates() {
        let dir = hub.crew.store.crewmate_dir(&crewmate.id).join("devenv");
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            match std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<Entry>(&t).ok())
            {
                Some(entry) => found.push(entry),
                // Not one of ours (or half written): never a reason to keep it.
                None => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }
    found
}

/// Whether a previous hostd left a dev environment behind.
pub(crate) fn has_leftovers(hub: &Hub) -> bool {
    !leftovers(hub).is_empty()
}

/// Start of hostd, before it takes any work: the stack a previous hostd left of a task that had ended holds that
/// task's ports, and whatever would share its tree, until it stops (`runner::hold_cleanup`).
pub(crate) fn hold_ended(hub: &std::sync::Arc<Hub>) {
    for entry in leftovers(hub) {
        let ended = hub
            .crew
            .store
            .task(&entry.crewmate_id, &entry.task_id)
            .is_some_and(|t| {
                matches!(
                    t.state,
                    crate::crew::store::TaskState::Done
                        | crate::crew::store::TaskState::Failed
                        | crate::crew::store::TaskState::Cancelled
                )
            });
        if ended {
            let side = entry.work.ends_with(&entry.task_id);
            let (crewmate, task) = (entry.crewmate_id.clone(), entry.task_id.clone());
            hub.crew.devenv.0.lock().insert(task.clone(), entry);
            crate::crew::runner::hold_cleanup(hub.clone(), crewmate, task, side);
        }
    }
}

/// Start of hostd: stop every other stack a previous hostd left running. A task that is resumed starts its services
/// again, so none of them is kept across the restart.
pub(crate) async fn sweep(hub: &Hub) {
    for entry in leftovers(hub) {
        if hub.crew.devenv.get(&entry.task_id).is_some() {
            continue;
        }
        if let Err(error) = stop(hub, &entry).await {
            stop_failed(hub, &entry.crewmate_id, &entry.task_id, &error);
        }
        let _ = std::fs::remove_file(record_path(hub, &entry.crewmate_id, &entry.task_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(offsets: &[u16]) -> HashMap<String, Entry> {
        offsets
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    format!("t{i}"),
                    Entry {
                        crewmate_id: "c".into(),
                        task_id: format!("t{i}"),
                        work: String::new(),
                        services: vec![],
                        gate: None,
                        offset: Some(*n),
                        used: false,
                        gate_run: None,
                    },
                )
            })
            .collect()
    }

    // Two tasks running at once never share an offset, and one that ended gives its offset back.
    #[test]
    fn an_offset_is_the_lowest_no_running_task_holds() {
        assert_eq!(free_offset(&held(&[])), Some(100));
        assert_eq!(free_offset(&held(&[100, 300])), Some(200));
        let all: Vec<u16> = (1..=SLOTS).map(|i| i * STEP).collect();
        assert_eq!(free_offset(&held(&all)), None, "no offset left");
    }
}
