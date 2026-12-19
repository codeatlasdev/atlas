//! Containers for a crewmate (#969): the owner turns them on **per crewmate** (`crewmate_limits_set {containers: true}`), and
//! hostd then keeps that crewmate's rootless Docker daemon (`spawn::containers`) up while it works and stops it after it has
//! been idle for [`IDLE`]. Off, a crewmate that runs `docker` gets a plain error and the owner a notice (`shim`), never a
//! silent failure. There is no shared Docker and no `docker` group involved anywhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::json;

use crate::server::Hub;

/// A daemon with no task running is stopped after this long (each is about 160 MB).
pub(crate) const IDLE: Duration = Duration::from_secs(10 * 60);

/// `<crewmate dir>/run/docker.sock`, the crewmate's own daemon (`DOCKER_HOST` of everything it runs).
pub(crate) fn socket_of(crewmate_dir: &Path) -> PathBuf {
    crewmate_dir.join("run").join("docker.sock")
}

/// The daemons hostd started and when each crewmate was last working.
#[derive(Default)]
pub(crate) struct Containers {
    /// Crewmate id → the last moment it was known to be working.
    up: Mutex<HashMap<String, Instant>>,
}

impl Containers {
    /// The crewmate is gone: nothing to stop or keep.
    pub(crate) fn forget(&self, id: &str) {
        self.up.lock().remove(id);
    }
}

/// Whether the owner turned containers on for crewmate `id`.
pub(crate) fn enabled(hub: &Hub, id: &str) -> bool {
    hub.crew.store.crewmate_limits(id).containers == Some(true)
}

/// Why a crewmate with several tasks at once has no containers (#1004). A task of such a crewmate is confined by the helper's
/// write sandbox, which every process it starts inherits; the crewmate's rootless Docker daemon is not one of them, and a task
/// reaches it through its socket (Landlock does not mediate `connect`), so `docker run -v <work>:/w` would write the clone's
/// `.git/config` as the crewmate and take the sandbox away. The two settings exclude each other.
pub(crate) const EXCLUDED_BY_SANDBOX: &str = "containers and several tasks at once exclude each other: a task of a crewmate with several tasks at \
     once runs in a write sandbox, and the crewmate's Docker daemon is outside it (a task could write anything through a container)";

/// Whether the tasks of crewmate `id` are confined to their own worktree (it runs several at once), which rules containers out.
pub(crate) fn tasks_are_sandboxed(store: &crate::crew::store::CrewStore, id: &str) -> bool {
    store.isolated(id).is_some() && super::runner::tree::tasks_at_once_of(store, id) > 1
}

/// Before a task starts: when containers are on for the crewmate, its daemon is up. `Err` is why the task cannot start (the
/// owner asked for containers and they are not there: running without them would fail later in a way nobody can read).
pub(crate) async fn ensure(hub: &Hub, id: &str) -> Result<(), String> {
    if tasks_are_sandboxed(&hub.crew.store, id) {
        // Whatever the setting says: a daemon from before the crewmate ran several tasks at once, one that a failed stop left, or one
        // hostd forgot across a restart, would serve tasks it cannot confine (a container is outside every sandbox). `down` is
        // idempotent. A daemon that will not stop holds the task (#1004, N7).
        stop_checked(hub, id, "its tasks run in a write sandbox").await?;
        return if enabled(hub, id) {
            Err(EXCLUDED_BY_SANDBOX.into())
        } else {
            Ok(())
        };
    }
    if !enabled(hub, id) {
        return Ok(());
    }
    if let Some(why) = unavailable(hub) {
        return Err(why);
    }
    let Some(setup) = hub.crew.store.isolation() else {
        return Err(NO_USERS.into());
    };
    let Some(iso) = hub.crew.store.isolated(id) else {
        return Err("containers need this crewmate to run as its own Linux user".into());
    };
    #[cfg(unix)]
    {
        let client = crate::crew::spawn::client::Client::at(&setup.containers_socket);
        let user = iso.user.clone();
        let started = hub
            .crew
            .containers
            .up
            .lock()
            .insert(id.to_string(), Instant::now())
            .is_none();
        // The crewmate's caps are in the containers helper's cgroup tree before its daemon joins it (a helper that restarted
        // has forgotten them).
        super::memory_cap::apply_async(hub, Some(id)).await;
        tokio::task::spawn_blocking(move || client.containers_up(&user))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| {
                hub.crew.containers.up.lock().remove(id);
                format!("the container daemon of this crewmate could not start: {e}")
            })?;
        if started {
            hub.crew
                .audit
                .record(Some(id), "containers_started", json!({}));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (setup, iso);
        Err("containers need a Linux crew server".into())
    }
}

const NO_USERS: &str = "containers need a crew server with one Linux user per crewmate";

/// Why this server cannot give a crewmate containers, if it cannot: no per-crewmate users, or no containers unit
/// (`atlas crew install --containers` makes `atlas-crew-containers.socket`).
pub(crate) fn unavailable(hub: &Hub) -> Option<String> {
    unavailable_in(&hub.crew.store)
}

fn unavailable_in(store: &crate::crew::store::CrewStore) -> Option<String> {
    let setup = store.isolation()?;
    (!crate::crew::spawn::layout::active_at(&setup.containers_socket)).then(|| {
        format!(
            "this server has no containers unit ({} is missing): `atlas crew install <server> --containers` adds it",
            setup.containers_socket.display()
        )
    })
}

/// [`unavailable`], or the missing per-crewmate users: the reason the owner cannot turn containers on.
pub(crate) fn refusal(hub: &Hub) -> Option<String> {
    refusal_in(&hub.crew.store)
}

fn refusal_in(store: &crate::crew::store::CrewStore) -> Option<String> {
    if store.isolation().is_none() {
        return Some(NO_USERS.into());
    }
    unavailable_in(store)
}

/// A crewmate ran `docker` with containers off (`docker_shim`, `containers_needed`): the owner is told, once per crewmate until
/// it is answered, with the command that turns them on. Never an error for the crewmate: it already got its own.
pub(crate) fn needed(hub: &Hub, id: &str, body: &serde_json::Value) {
    let Ok(crewmate) = hub.crew.store.load_crewmate(id) else {
        return;
    };
    let command: String = body["command"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    hub.crew
        .audit
        .record(Some(id), "containers_needed", json!({ "command": command }));
    hub.broadcast(
        json!({"ev": "containers_needed", "crewmate_id": id, "crewmate": crewmate.name})
            .to_string(),
    );
    crate::crew::notify::notify(
        hub,
        crate::crew::notify::Report {
            category: crate::crew::notify::Category::NeedsYou,
            task_id: String::new(),
            crewmate_id: id.to_string(),
            crewmate: crewmate.name.clone(),
            title: format!(
                "{} ran docker and has no containers. Turn them on: atlas crew containers <server> {} on",
                crewmate.name, crewmate.name
            ),
            decision_required: true,
            key: format!("containers:{id}"),
            body: crate::crew::notify::Body::None,
            addressed: None,
        },
    );
}

/// A crewmate whose limits say containers are on, on a server that cannot give them (a build that offered them before the
/// containers unit existed left the setting, and this server has no unit), has them turned off: nothing could start its daemon,
/// so every task of it would fail. One `containers_disabled` audit line says why, once: the setting is gone afterwards. Where the
/// unit is there nothing is touched.
pub(crate) fn clear_unavailable(
    store: &crate::crew::store::CrewStore,
    audit: &crate::crew::audit::Audit,
) {
    let Some(why) = refusal_in(store) else {
        return;
    };
    for crewmate in store.list_crewmates() {
        if store.crewmate_limits(&crewmate.id).containers != Some(true) {
            continue;
        }
        if store
            .update_crewmate_limits(&crewmate.id, |l| l.containers = None)
            .is_ok()
        {
            audit.record(
                Some(&crewmate.id),
                "containers_disabled",
                json!({"reason": why}),
            );
        }
    }
}

/// Stop `id`'s daemon (the owner turned containers off, the crewmate is deleted, or it was idle). An error of the helper is not
/// reported: nothing waits on it here.
pub(crate) async fn stop(hub: &Hub, id: &str, why: &str) {
    let _ = stop_checked(hub, id, why).await;
}

/// [`stop`] that says when the helper could not stop the daemon.
async fn stop_checked(hub: &Hub, id: &str, why: &str) -> Result<(), String> {
    let was_up = hub.crew.containers.up.lock().remove(id).is_some();
    #[cfg(unix)]
    let result = if let (Some(setup), Some(iso)) =
        (hub.crew.store.isolation(), hub.crew.store.isolated(id))
    {
        // A server without the containers unit has no daemon to stop.
        if !crate::crew::spawn::layout::active_at(&setup.containers_socket) {
            return finish_stop(hub, id, why, was_up, Ok(()));
        }
        let client = crate::crew::spawn::client::Client::at(&setup.containers_socket);
        let user = iso.user;
        match tokio::task::spawn_blocking(move || client.containers_down(&user)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(format!(
                "the container daemon of this crewmate could not be stopped: {e}"
            )),
            Err(e) => Err(e.to_string()),
        }
    } else {
        Ok(())
    };
    #[cfg(not(unix))]
    let result = Ok(());
    finish_stop(hub, id, why, was_up, result)
}

/// The end of [`stop_checked`]: the audit line when a daemon was up, and the answer.
fn finish_stop(
    hub: &Hub,
    id: &str,
    why: &str,
    was_up: bool,
    result: Result<(), String>,
) -> Result<(), String> {
    if was_up {
        hub.crew
            .audit
            .record(Some(id), "containers_stopped", json!({"why": why}));
    }
    result
}

/// The idle check (every 30 s, from the egress loop): a crewmate with a task running is busy now; one that has been idle for
/// [`IDLE`] has its daemon stopped.
pub(crate) fn tick(hub: &Hub, now: Instant) {
    let ids: Vec<String> = hub.crew.containers.up.lock().keys().cloned().collect();
    for id in ids {
        if !hub.crew.runners.running_tasks(&id).is_empty() {
            hub.crew.containers.up.lock().insert(id, now);
            continue;
        }
        let idle = hub
            .crew
            .containers
            .up
            .lock()
            .get(&id)
            .is_some_and(|t| now.duration_since(*t) >= IDLE);
        if idle && let Some(h) = hub.crew.hub_arc() {
            tokio::spawn(async move { stop(&h, &id, "idle").await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_socket_is_in_the_crewmates_run_directory() {
        assert_eq!(
            socket_of(Path::new("/var/lib/atlas-cm/3f2a9c1e5b7d")),
            Path::new("/var/lib/atlas-cm/3f2a9c1e5b7d/run/docker.sock")
        );
    }
}
