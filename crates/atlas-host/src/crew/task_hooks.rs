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
//! gets a new one).

use std::collections::HashMap;
use std::path::PathBuf;

use parking_lot::Mutex;

use super::store::{CrewStore, constant_time_eq};

struct Entry {
    crewmate: String,
    token: String,
}

/// The live task tokens, by task id.
#[derive(Default)]
pub(crate) struct TaskHooks {
    tokens: Mutex<HashMap<String, Entry>>,
}

impl TaskHooks {
    /// The token of task `task` of `crewmate`, made on first use: a task's turns, and the run after an answered card,
    /// are the same task and share it.
    pub(crate) fn issue(&self, crewmate: &str, task: &str) -> std::io::Result<String> {
        let mut tokens = self.tokens.lock();
        if let Some(e) = tokens.get(task).filter(|e| e.crewmate == crewmate) {
            return Ok(e.token.clone());
        }
        let token = crate::paths::random_hex(24)?;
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

    /// The task ended: its token stops working and its endpoint file goes.
    pub(crate) fn revoke(&self, store: &CrewStore, crewmate: &str, task: &str) {
        self.tokens.lock().remove(task);
        // tree-access: hostd's own file in the crewmate's store directory
        let _ = std::fs::remove_file(endpoint_file(store, crewmate, task));
    }
}

/// Where a terminal agent of a task that is not isolated reads its hook endpoint (`ATLAS_HOOK_ENDPOINT`): the port and the
/// task's own token, in the format `atlas hook` and the status extensions already read.
pub(crate) fn endpoint_file(store: &CrewStore, crewmate: &str, task: &str) -> PathBuf {
    store
        .crewmate_dir(crewmate)
        .join(format!("hook-endpoint-{task}.env"))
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
