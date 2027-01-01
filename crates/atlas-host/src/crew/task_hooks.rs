//! A hook token per task, for a crewmate that is not its own Linux user (issue #1091, residual of #951).
//!
//! An isolated crewmate's calls are bound to a task by the kernel (`hook_binding`). One that runs as the crew user has no
//! such helper, and used to be handed hostd's global token: a process an ended task left running (a background job, a
//! detached shell) kept a token that stayed good for ever, and any task could post as any other by writing its pane key.
//! Here each task gets a token of its own when its agent starts. It opens that crewmate's agent routes for **that task's
//! pane only**, and hostd forgets it when the task ends ([`TaskHooks::revoke`], from `finish_task`), so what the task left
//! behind is refused (`401`).
//!
//! What this does **not** close: a task reading a sibling's token out of `/proc/<pid>/environ` (the same user can), or
//! reading hostd's own endpoint file. Without a separate Linux user the kernel gives no boundary there, so task binding
//! needs `isolation` (docs/crew.md, the crewmate's settings say so).
//!
//! In memory only: a restart forgets every token, which is fail-closed (the agents died with hostd, a recovered task
//! gets a new one). A live upgrade is the one handover: the terminal agents it adopts keep running, so their tokens travel
//! to the new hostd with the sessions ([`TaskHooks::snapshot`], [`TaskHooks::restore`]) over the handoff socket, and the
//! endpoint files stay (rewritten with the new hostd's port), so what an agent calls next is served as before.

use std::collections::HashMap;
use std::path::PathBuf;

use parking_lot::Mutex;

use super::store::{CrewStore, constant_time_eq};

/// The tasks whose token came from a predecessor and has not been settled yet (`settle_restored`).
#[derive(Default)]
struct Restored(Mutex<std::collections::HashSet<String>>);

struct Entry {
    crewmate: String,
    token: String,
}

/// The live task tokens, by task id.
#[derive(Default)]
pub(crate) struct TaskHooks {
    tokens: Mutex<HashMap<String, Entry>>,
    restored: Restored,
}

impl TaskHooks {
    /// The token of task `task` of `crewmate`, made on first use: a task's turns, and the run after an answered card,
    /// are the same task and share it.
    pub(crate) fn issue(&self, crewmate: &str, task: &str) -> std::io::Result<String> {
        let mut tokens = self.tokens.lock();
        if let Some(e) = tokens.get(task).filter(|e| e.crewmate == crewmate) {
            return Ok(e.token.clone());
        }
        let token = atlas_core::sys::random_hex(24)?;
        tokens.insert(
            task.to_string(),
            Entry {
                crewmate: crewmate.to_string(),
                token: token.clone(),
            },
        );
        Ok(token)
    }

    /// `(crewmate, task)` a presented token belongs to. Compared without stopping at the first different byte, against
    /// every live task (a handful).
    pub(crate) fn resolve(&self, presented: &str) -> Option<(String, String)> {
        if presented.len() < 16 {
            return None;
        }
        self.tokens
            .lock()
            .iter()
            .find(|(_, e)| constant_time_eq(e.token.as_bytes(), presented.as_bytes()))
            .map(|(task, e)| (e.crewmate.clone(), task.clone()))
    }

    /// Give task `task` the token its agent already holds (a turn taken up after a restart).
    #[cfg(unix)]
    pub(crate) fn insert(&self, crewmate: &str, task: &str, token: &str) {
        self.tokens.lock().insert(
            task.to_string(),
            Entry {
                crewmate: crewmate.to_string(),
                token: token.to_string(),
            },
        );
    }

    /// Whether task `task` of `crewmate` holds a live token.
    pub(crate) fn holds(&self, crewmate: &str, task: &str) -> bool {
        self.tokens
            .lock()
            .get(task)
            .is_some_and(|e| e.crewmate == crewmate)
    }

    /// The tokens of the tasks `keep` names (crewmate, task), for the successor of a live upgrade: only a task whose agent
    /// moves with it. The token of a headless turn, which ends with the old hostd, stays behind (its resumed run gets a new one).
    #[cfg(unix)]
    pub(crate) fn snapshot(&self, keep: impl Fn(&str, &str) -> bool) -> serde_json::Value {
        let tokens = self.tokens.lock();
        tokens
            .iter()
            .filter(|(task, e)| keep(&e.crewmate, task))
            .map(|(task, e)| {
                serde_json::json!({"crewmate": e.crewmate, "task": task, "token": e.token})
            })
            .collect()
    }

    /// Take over what [`snapshot`](Self::snapshot) sent, and point each task's endpoint file at the port this hostd's hook
    /// server is on (the old port went with the old hostd). Only a token of a task that is `running` in the store and whose pane is
    /// one of `panes` (the terminals that arrived alive) is taken, and only for names that are one path component (they make a
    /// file name): anything else is skipped.
    #[cfg(unix)]
    pub(crate) fn restore(
        &self,
        store: &CrewStore,
        handed: &serde_json::Value,
        port: u16,
        panes: &std::collections::HashSet<String>,
    ) {
        let Some(list) = handed.as_array() else {
            return;
        };
        for item in list {
            let field = |k: &str| item[k].as_str().filter(|s| !s.is_empty());
            let (Some(crewmate), Some(task), Some(token)) =
                (field("crewmate"), field("task"), field("token"))
            else {
                continue;
            };
            if token.len() < 16
                || !super::pane::is_plain_name(crewmate)
                || !super::pane::is_plain_name(task)
                || !panes.contains(&super::pane::key(crewmate, task))
                || !store
                    .task(crewmate, task)
                    .is_some_and(|t| t.state == super::store::TaskState::Running)
            {
                continue;
            }
            self.restored.0.lock().insert(task.to_string());
            self.tokens.lock().insert(
                task.to_string(),
                Entry {
                    crewmate: crewmate.to_string(),
                    token: token.to_string(),
                },
            );
            if let Err(e) = write_endpoint(store, crewmate, task, port, token) {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: crewmate {crewmate} task {task}: cannot keep its hook endpoint after the upgrade: {e}"
                );
            }
        }
    }

    /// Write every live task's endpoint file again with `port` (a handover that failed after the successor rewrote them).
    #[cfg(unix)]
    pub(crate) fn republish(&self, store: &CrewStore, port: u16) {
        for (task, e) in self.tokens.lock().iter() {
            let _ = write_endpoint(store, &e.crewmate, task, port, &e.token);
        }
    }

    /// Revoke every restored token whose task is not in `kept` (the agents recovery adopted), and forget which were restored.
    pub(crate) fn settle_restored(
        &self,
        store: &CrewStore,
        kept: &std::collections::HashSet<String>,
    ) {
        let restored: Vec<String> = self.restored.0.lock().drain().collect();
        for task in restored.into_iter().filter(|t| !kept.contains(t)) {
            let crewmate = self.tokens.lock().get(&task).map(|e| e.crewmate.clone());
            if let Some(crewmate) = crewmate {
                self.revoke(store, &crewmate, &task);
            }
        }
    }

    /// The task ended: its token stops working and its endpoint file goes.
    pub(crate) fn revoke(&self, store: &CrewStore, crewmate: &str, task: &str) {
        self.tokens.lock().remove(task);
        // tree-access: hostd's own file in the crewmate's store directory
        let _ = std::fs::remove_file(endpoint_file(store, crewmate, task));
    }
}

impl TaskHooks {
    /// Delete the endpoint files of every task with no live token: a crash leaves them behind (`revoke` never ran), and
    /// their tokens are dead. At hostd start nothing is live, so every file goes.
    pub(crate) fn sweep(&self, store: &CrewStore) {
        let live: std::collections::HashSet<String> = self.tokens.lock().keys().cloned().collect();
        for crewmate in store.list_crewmates() {
            // tree-access: hostd's own files in the crewmate's store directory
            let Ok(dir) = std::fs::read_dir(store.crewmate_dir(&crewmate.id)) else {
                continue;
            };
            for entry in dir.flatten() {
                let name = entry.file_name();
                let task = name.to_str().and_then(|n| {
                    n.strip_prefix(ENDPOINT_PREFIX)?
                        .strip_suffix(ENDPOINT_SUFFIX)
                });
                if task.is_some_and(|t| !live.contains(t)) {
                    // tree-access: hostd's own endpoint file in the crewmate's store directory
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
}

const ENDPOINT_PREFIX: &str = "hook-endpoint-";
const ENDPOINT_SUFFIX: &str = ".env";

/// Where a terminal agent of a task that is not isolated reads its hook endpoint (`ATLAS_HOOK_ENDPOINT`): the port and the
/// task's own token, in the format `atlas hook` and the status extensions already read.
pub(crate) fn endpoint_file(store: &CrewStore, crewmate: &str, task: &str) -> PathBuf {
    store
        .crewmate_dir(crewmate)
        .join(format!("{ENDPOINT_PREFIX}{task}{ENDPOINT_SUFFIX}"))
}

/// What an endpoint file says: `(port, token, host)` (the host only when the file names one). `None` when the file cannot be read.
/// What reads the file for every call (`atlas hook`, the GitHub App git helper, the crew MCP server) calls this each time: a
/// live upgrade rewrites it with the new hostd's port, and the environment an agent was started with still names the old one.
pub(crate) fn read_endpoint(
    path: &str,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
    // tree-access: the endpoint file hostd wrote for this agent, named by its own `ATLAS_HOOK_ENDPOINT`
    let file = std::fs::read_to_string(path).ok()?;
    let get = |k: &str| {
        file.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    Some((
        get("ATLAS_HOOK_PORT"),
        get("ATLAS_HOOK_TOKEN"),
        get("ATLAS_HOOK_HOST"),
    ))
}

/// Write [`endpoint_file`] (0600).
pub(crate) fn write_endpoint(
    store: &CrewStore,
    crewmate: &str,
    task: &str,
    port: u16,
    token: &str,
) -> std::io::Result<PathBuf> {
    let path = endpoint_file(store, crewmate, task);
    crate::paths::write_private(
        &path,
        format!("ATLAS_HOOK_PORT={port}\nATLAS_HOOK_TOKEN={token}\n").as_bytes(),
    )?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sweep_deletes_the_endpoint_files_of_tasks_with_no_live_token_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let store = CrewStore::new(dir.path());
        store
            .save_crewmate(&crate::crew::store::Crewmate {
                id: "c1".into(),
                name: "n".into(),
                role: String::new(),
                agent: "omp".into(),
                workdir: None,
                mode: crate::crew::store::Mode::Bypass,
                routines: vec![],
                triggers: vec![],
                look: None,
                engine: None,
                project: None,
                setup_step: None,
                short_replies: None,
                spoken_replies: false,
                created_at: 0,
                name_changed_at: None,
                from_chat: None,
                session: Default::default(),
            })
            .unwrap();
        let hooks = TaskHooks::default();
        let live = hooks.issue("c1", "live").unwrap();
        write_endpoint(&store, "c1", "live", 1, &live).unwrap();
        let stale = write_endpoint(&store, "c1", "stale", 1, "dead-token-dead-token").unwrap();
        let other = store.crewmate_dir("c1").join("hook-token");
        std::fs::write(&other, "keep").unwrap();
        hooks.sweep(&store);
        assert!(!stale.exists(), "a crash left it with a dead token");
        assert!(endpoint_file(&store, "c1", "live").exists());
        assert!(other.exists());
    }

    #[test]
    fn a_token_belongs_to_one_task_is_stable_and_dies_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = CrewStore::new(dir.path());
        let hooks = TaskHooks::default();
        let a = hooks.issue("c1", "t1").unwrap();
        let b = hooks.issue("c1", "t2").unwrap();
        assert_ne!(a, b);
        assert_eq!(
            hooks.issue("c1", "t1").unwrap(),
            a,
            "the same task keeps it"
        );
        assert_eq!(hooks.resolve(&a), Some(("c1".into(), "t1".into())));
        assert_eq!(hooks.resolve(&b), Some(("c1".into(), "t2".into())));
        hooks.revoke(&store, "c1", "t1");
        assert_eq!(hooks.resolve(&a), None, "revoked");
        assert_eq!(hooks.resolve(&b), Some(("c1".into(), "t2".into())));
        assert_ne!(
            hooks.issue("c1", "t1").unwrap(),
            a,
            "a task that runs again (resumed) gets a new token, never the old one"
        );
        for bad in ["", "x", &b[..b.len() - 1], &format!("{b}0")] {
            assert_eq!(hooks.resolve(bad), None, "{bad:?}");
        }
    }
}
