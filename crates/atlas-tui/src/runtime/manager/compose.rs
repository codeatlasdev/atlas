//! Compose services (no `command:`, a project with `infra:`): their start is a `docker compose up` run off
//! the caller's loop, and what happens to them when Docker goes away and comes back.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::json;
use tokio::sync::watch;

use super::offloop::Finished;
use super::types::{INFRA_PORT_WAIT, ManagerEvent};
use super::{ManagedService, ServiceManager};
use crate::runtime::docker::{Miss, UpError};
use crate::runtime::note::Note;
use crate::runtime::service::ServiceState;

/// What a compose start is for.
pub(super) enum Run {
    /// The whole stack (`compose up` of the project, when `up`): `InfraReady` with `apps` however it went.
    Stack {
        up: bool,
        apps: Vec<String>,
    },
    Start,
    /// A running container is restarted as well.
    Restart,
}

impl ServiceManager {
    /// Start `names` off the loop: `compose up`, then the wait for each port, each result coming
    /// back as [`Finished::Composed`]. Stopping every one of them ends the `compose` run.
    pub(super) fn compose_start(&mut self, names: Vec<String>, run: Run) {
        let (alive, mut cancel) = watch::channel(());
        let alive = Arc::new(alive);
        let mut wanted = Vec::with_capacity(names.len());
        for name in names {
            let Some(svc) = self.services.get_mut(&name) else {
                continue;
            };
            svc.epoch += 1;
            svc.compose = Some(Arc::clone(&alive));
            svc.sched.fail_reason = None;
            svc.sched.lost_docker = false;
            svc.sched.starting_since = Some(std::time::Instant::now());
            wanted.push((name.clone(), svc.epoch, svc.status.port));
            self.set_state_if_changed(&name, ServiceState::Starting);
        }
        // Nothing modelled needs it: only quit ends this run.
        if wanted.is_empty() {
            self.compose_whole = Some(alive);
        }

        let docker = self
            .docker
            .clone()
            .filter(|_| !matches!(run, Run::Stack { up: false, .. }));
        let abandoned = Arc::clone(&self.abandoned);
        let tx = self.event_tx.clone();
        let task = tokio::spawn(async move {
            let done = |name: &str, epoch: u64, failed: Option<(Note, bool)>| {
                let _ = tx.send(ManagerEvent::Offloop(Finished::Composed {
                    name: name.to_string(),
                    epoch,
                    failed,
                }));
            };
            let up = match &docker {
                Some(docker) => {
                    let services: Vec<String> = match run {
                        Run::Stack { .. } => Vec::new(),
                        Run::Start | Run::Restart => {
                            wanted.iter().map(|(n, ..)| n.clone()).collect()
                        }
                    };
                    let restart = matches!(run, Run::Restart);
                    let ports: Vec<u16> = wanted.iter().filter_map(|w| w.2).collect();
                    docker.up(&services, &ports, restart, &mut cancel).await
                }
                None => Ok(None),
            };
            match up {
                Ok(said) => {
                    if let Some(note) = said {
                        for (name, ..) in &wanted {
                            let _ = tx.send(ManagerEvent::Offloop(Finished::Said {
                                name: name.clone(),
                                note: note.clone(),
                            }));
                        }
                    }
                    for (name, epoch, closed) in port_waits(&wanted, &cancel).await {
                        done(name, epoch, closed.map(|n| (n, false)));
                    }
                }
                Err(UpError::Cancelled) => {}
                Err(e) => {
                    let (reason, no_daemon) = match e {
                        UpError::NoDaemon(r) => (r, true),
                        UpError::Failed(r) => (r, false),
                        UpError::Cancelled => return,
                    };
                    let _ = tx.send(ManagerEvent::CriticalAlert {
                        service: "docker".to_string(),
                        note: reason.clone(),
                    });
                    for (name, epoch, _) in &wanted {
                        done(name, *epoch, Some((reason.clone(), no_daemon)));
                    }
                }
            }
            // App services start whatever became of the infra, unless the stack is going down.
            if let Run::Stack {
                apps: app_names, ..
            } = run
                && !abandoned.load(Ordering::SeqCst)
            {
                let _ = tx.send(ManagerEvent::InfraReady { app_names });
            }
        });
        self.composing.retain(|t| !t.is_finished());
        self.composing.push(task);
    }

    /// Quit or restart of the whole stack: end every `compose` run and wait for it to be gone.
    pub(super) async fn abandon_compose(&mut self) {
        self.abandoned.store(true, Ordering::SeqCst);
        self.abandoned = Arc::default();
        self.compose_whole = None;
        for svc in self.services.values_mut() {
            svc.compose = None;
        }
        for task in std::mem::take(&mut self.composing) {
            let _ = task.await;
        }
    }

    /// Apply the end of a compose start. One of an older start, or of a service stopped since, is dropped.
    pub(super) async fn settle_compose(
        &mut self,
        name: &str,
        epoch: u64,
        failed: Option<(Note, bool)>,
    ) {
        let Some(svc) = self
            .services
            .get_mut(name)
            .filter(|s| s.epoch == epoch && s.compose.is_some())
        else {
            return;
        };
        svc.compose = None;
        match failed {
            Some((reason, no_daemon)) => {
                svc.sched.lost_docker = no_daemon;
                self.record_failure(&[name.to_string()], &reason);
                self.note(name, reason);
                self.set_state_if_changed(name, ServiceState::Failed);
            }
            None => {
                self.set_state_if_changed(name, ServiceState::Running);
                self.revive_dependents(name);
                self.schedule().await;
            }
        }
    }

    /// Queue again what failed only because `name` (or something that did) had failed.
    fn revive_dependents(&mut self, name: &str) {
        let revived: Vec<String> = self
            .order
            .iter()
            .filter(|n| {
                self.services.get(*n).is_some_and(|s| {
                    s.status.state == ServiceState::Failed
                        && s.sched.fail_reason.as_ref().is_some_and(|r| {
                            r.code == "sched.dependency_failed" && r.args["dep"] == name
                        })
                })
            })
            .cloned()
            .collect();
        for dependent in revived {
            if let Some(svc) = self.services.get_mut(&dependent) {
                svc.sched.fail_reason = None;
                svc.sched.pending_start = true;
            }
            self.set_state_if_changed(&dependent, ServiceState::Stopped);
            self.revive_dependents(&dependent);
        }
    }

    /// What the watcher saw of the daemon (`ManagerEvent::DockerSeen`). Gone: the compose services that were
    /// up fail with its reason. Silent: only those whose own probe already failed do, since a slow daemon says
    /// nothing about a container that answers. Up: those that failed for either are started again.
    pub fn docker_seen(&mut self, seen: Result<(), Miss>) {
        let up = seen.is_ok();
        let gone = matches!(seen, Err(Miss::Gone(_)));
        // Silence is no word on the daemon: the last one stands.
        let before = self.docker_up;
        if up || gone {
            self.docker_up = Some(up);
        }
        // Said for every project: a service `command:` may run docker too.
        if (gone && before != Some(false)) || (up && before == Some(false)) {
            let code = if up {
                "docker.recovered"
            } else {
                "docker.unreachable"
            };
            let _ = self.event_tx.send(ManagerEvent::CriticalAlert {
                service: "docker".into(),
                note: Note::new(code, json!({})),
            });
        }
        if self.docker.is_none() {
            return;
        }
        let names: Vec<String> = self
            .order
            .iter()
            .filter(|n| {
                self.services.get(*n).is_some_and(|s| {
                    if s.command.is_some() || s.compose.is_some() {
                        return false;
                    }
                    let failed = s.status.state == ServiceState::Failed;
                    // `Failed` with no reason: its own probe saw the port close.
                    let by_probe = failed && s.sched.fail_reason.is_none();
                    match &seen {
                        Ok(()) => failed && s.sched.lost_docker,
                        Err(Miss::Silent) => by_probe,
                        Err(Miss::Gone(_)) => {
                            by_probe
                                || (before != Some(false)
                                    && matches!(
                                        s.status.state,
                                        ServiceState::Running
                                            | ServiceState::Degraded
                                            | ServiceState::Unhealthy
                                    ))
                        }
                    }
                })
            })
            .cloned()
            .collect();
        if names.is_empty() {
            return;
        }
        let reason = match seen {
            Ok(()) => return self.compose_start(names, Run::Start),
            Err(Miss::Gone(reason)) => reason,
            Err(Miss::Silent) => crate::runtime::docker::daemon_down(),
        };
        self.record_failure(&names, &reason);
        for name in &names {
            if let Some(svc) = self.services.get_mut(name) {
                svc.sched.lost_docker = true;
            }
            self.set_state_if_changed(name, ServiceState::Failed);
        }
    }
}

/// Whether the health tick has nothing to say about `svc`: its start or Docker's return decides.
pub(super) fn left_to_compose(svc: &ManagedService, compose: bool) -> bool {
    // No daemon: whatever answers on its port is not this container, and turning it green there would leave
    // its dependents failed. `docker_seen` or a start by hand brings it back.
    (svc.sched.lost_docker && svc.status.state == ServiceState::Failed)
        // Its `compose up` is still running: a closed port says nothing yet.
        || svc.compose.is_some()
        // Nothing to probe: it is what compose said it is.
        || (compose
            && svc.command.is_none()
            && svc.status.port.is_none()
            && svc.status.health_url.is_none())
}

/// Wait for every port at once; why each one never opened. A stop of them all ends the wait.
async fn port_waits<'a>(
    wanted: &'a [(String, u64, Option<u16>)],
    cancel: &watch::Receiver<()>,
) -> Vec<(&'a str, u64, Option<Note>)> {
    let waits: Vec<_> = wanted
        .iter()
        .map(|&(_, _, port)| {
            let mut cancel = cancel.clone();
            tokio::spawn(async move {
                let port = port?;
                let open = tokio::select! {
                    open = crate::runtime::health::wait_for_port("127.0.0.1", port, INFRA_PORT_WAIT) => open,
                    _ = cancel.changed() => return None,
                };
                (!open).then(|| {
                    Note::new(
                        "infra.port_closed",
                        json!({"port": port, "secs": INFRA_PORT_WAIT.as_secs()}),
                    )
                })
            })
        })
        .collect();
    let mut out = Vec::with_capacity(wanted.len());
    for ((name, epoch, _), wait) in wanted.iter().zip(waits) {
        out.push((name.as_str(), *epoch, wait.await.ok().flatten()));
    }
    out
}
