//! Slow work off the caller's loop. The TUI owns its `ServiceManager` on the loop that reads keys
//! and draws, so it turns `off_loop` on: probes, process-tree kills, resource samples, port holders
//! and session preparation run on their own tasks and come back as `ManagerEvent::Offloop`, which
//! the loop hands to [`ServiceManager::settle`]. The runner and the headless paths leave it off and
//! every call completes before it returns.
//!
//! What the loop's order used to guarantee is kept by hand:
//! - `ManagedService::epoch` moves on every spawn and every stop; a result of an older one is dropped.
//! - `probing` keeps one probe per service in flight.
//! - `killing` keeps one kill per service in flight and holds what follows it. A later request only
//!   replaces that: a stop during a restart wins.
//! - `kills` lets an action, a session or quit wait for the processes to be gone.

use std::collections::HashMap;

use tokio::process::Child;
use tokio::sync::watch;

use super::sessions::SessionPlan;
use super::{ManagerEvent, ServiceManager};
use crate::runtime::note::Note;
use crate::runtime::port_conflict::PortConflict;
use crate::runtime::process::{KillTree, kill_tree_gracefully, process_table_async};
use crate::runtime::service::ServiceState;
use crate::runtime::usage::Usage;

/// What happens to a service once its processes are gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum After {
    Stopped,
    Start,
    Disable,
    Fail,
    /// Paused for the action with this label (`None`: for a session).
    Suspend(Option<String>),
}

/// A result of work that ran off the loop.
#[derive(Debug, Clone)]
pub enum Finished {
    /// The processes of these services (name, epoch of the kill) are gone.
    Killed(Vec<(String, u64)>),
    Probed {
        name: String,
        epoch: u64,
        /// The service had a live child when the probe left.
        had_child: bool,
        healthy: bool,
        ready: Option<Result<(), String>>,
    },
    Sampled(HashMap<String, Usage>),
    PortHolder {
        name: String,
        epoch: u64,
        conflict: Option<PortConflict>,
    },
    SessionReady(Box<SessionPlan>),
    /// Something a compose start has to tell about `name`: its event log and its log file.
    Said {
        name: String,
        note: Note,
    },
    /// A compose service's start ended (`compose.rs`).
    Composed {
        name: String,
        epoch: u64,
        /// Why it is not up, and whether that is only because no daemon answered.
        failed: Option<(Note, bool)>,
    },
}

/// What [`ServiceManager::settle`] completed that a person is told about.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// Services stopped by hand, now off.
    pub stopped: Vec<String>,
    /// Services started again.
    pub restarted: usize,
}

/// End the trees of `children` (which lead their own groups), then whatever left them under the
/// same owner tags.
pub(super) async fn kill_services(
    mut children: Vec<Child>,
    tags: Vec<String>,
    registry: atlas_core::hygiene::Registry,
) {
    // One process-table snapshot while every tree is still connected: turbo-style
    // tasks live in new process groups, so group signals alone would miss them.
    let table = process_table_async().await;
    let mut tree = KillTree::default();
    for pid in children.iter().filter_map(Child::id) {
        tree.merge(KillTree::collect(pid as i32, Some(pid as i32), &table));
    }
    // SIGTERM everything simultaneously, shared grace, SIGKILL survivors.
    if !tree.is_empty() {
        kill_tree_gracefully(&tree, super::types::STOP_GRACE, || {
            for child in &mut children {
                let _ = child.try_wait();
            }
        })
        .await;
    }
    reap(tags, registry).await;
}

/// The tree kill follows parent links; a grandchild that daemonized (a browser, a dev server that
/// forked away) left them and only its owner tag still names it.
pub(super) async fn reap(tags: Vec<String>, registry: atlas_core::hygiene::Registry) {
    let _ = tokio::task::spawn_blocking(move || {
        for tag in &tags {
            registry.reap_session(tag, std::time::Duration::from_secs(2));
        }
    })
    .await;
}

/// Sends `Killed` when the kill task ends, however it ends: a service left `killing` could never
/// start again.
struct SettleOnDrop(
    tokio::sync::mpsc::UnboundedSender<ManagerEvent>,
    Vec<(String, u64)>,
);

impl Drop for SettleOnDrop {
    fn drop(&mut self) {
        let killed = std::mem::take(&mut self.1);
        let _ = self.0.send(ManagerEvent::Offloop(Finished::Killed(killed)));
    }
}

impl ServiceManager {
    /// Being killed off the loop right now.
    pub fn is_stopping(&self, name: &str) -> bool {
        self.services.get(name).is_some_and(|s| s.killing.is_some())
    }

    /// A start of a service still being killed off the loop: it happens once that is done.
    pub(super) fn start_once_killed(&mut self, name: &str) -> bool {
        match self.services.get_mut(name) {
            Some(svc) if svc.killing.is_some() => {
                svc.killing = Some(After::Start);
                true
            }
            _ => false,
        }
    }

    /// Turn on for a loop that must never wait (see the module docs).
    pub fn set_off_loop(&mut self) {
        self.off_loop = true;
    }

    /// Quit, first half: begin stopping everything off the loop, one kill per service so the screen
    /// can count them down. `stop_all` finishes the job.
    pub async fn begin_quit(&mut self) {
        self.stop_actions();
        self.starting_sessions.clear();
        let labels: Vec<String> = self.sessions.keys().cloned().collect();
        for label in labels {
            self.stop_session(&label).await;
        }
        for name in self.order.clone() {
            if self
                .services
                .get(&name)
                .is_some_and(|s| s.child.is_some() || s.killing.is_some())
            {
                self.kill_off_loop(&[name], After::Stopped);
            }
        }
    }

    /// Kills of quit still running.
    pub fn stops_left(&self) -> usize {
        self.kills
            .iter()
            .filter(|k| k.has_changed().is_ok())
            .count()
    }

    /// Run `work` on its own task; quit and dependents wait for it (`kills_done`).
    pub(super) fn spawn_tracked(&mut self, work: impl Future<Output = ()> + Send + 'static) {
        let (done, rx) = watch::channel(());
        self.kills.retain(|k| k.has_changed().is_ok());
        self.kills.push(rx);
        tokio::spawn(async move {
            work.await;
            drop(done);
        });
    }

    /// Resolves once every kill in flight now has finished.
    pub(super) fn kills_done(&self) -> impl Future<Output = ()> + Send + 'static {
        let kills = self.kills.clone();
        async move {
            for mut kill in kills {
                // Nothing is ever sent: this returns when the sender is dropped.
                let _ = kill.changed().await;
            }
        }
    }

    /// Stop `names` off the loop and apply `after` once their processes are gone. A service already
    /// being killed only gets the new `after`.
    pub(super) fn kill_off_loop(&mut self, names: &[String], after: After) {
        let mut killed = Vec::new();
        let mut children = Vec::new();
        for name in names {
            let Some(svc) = self.services.get_mut(name) else {
                continue;
            };
            svc.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
            svc.sched.reset_for_user_action();
            svc.compose = None;
            if svc.killing.replace(after.clone()).is_some() {
                continue;
            }
            svc.epoch += 1;
            children.extend(svc.child.take());
            killed.push((name.clone(), svc.epoch));
        }
        // The new note (stopping, restarting) is shown and reaches the status file.
        self.write_status_file();
        let _ = self.event_tx.send(ManagerEvent::StatusChanged);
        if killed.is_empty() {
            return;
        }
        let tags = killed.iter().map(|(n, _)| self.session_tag(n)).collect();
        let registry = self.hygiene.clone();
        let tx = self.event_tx.clone();
        let settle = SettleOnDrop(tx, killed);
        self.spawn_tracked(async move {
            let _settle = settle;
            kill_services(children, tags, registry).await;
        });
    }

    /// Stop then start each of `names`, in that order once all are down.
    pub async fn restart_services(&mut self, names: &[String]) {
        if self.off_loop {
            self.kill_off_loop(names, After::Start);
            return;
        }
        for name in names {
            self.restart_service(name).await;
        }
    }

    /// Apply a result that came back from off the loop. A result of an older spawn or stop is dropped.
    pub async fn settle(&mut self, finished: Finished) -> Settled {
        let mut settled = Settled::default();
        match finished {
            Finished::Killed(names) => {
                for (name, epoch) in names {
                    let Some(svc) = self.services.get_mut(&name).filter(|s| s.epoch == epoch)
                    else {
                        continue;
                    };
                    let Some(after) = svc.killing.take() else {
                        continue;
                    };
                    svc.status.pid = None;
                    // A grandchild holding the pipes would keep the pumps alive for ever.
                    for pump in svc.pumps.drain(..) {
                        pump.abort();
                    }
                    match after {
                        After::Stopped => self.set_state_if_changed(&name, ServiceState::Stopped),
                        After::Disable => {
                            self.set_state_if_changed(&name, ServiceState::Disabled);
                            settled.stopped.push(name);
                        }
                        After::Fail => self.set_state_if_changed(&name, ServiceState::Failed),
                        After::Suspend(label) => {
                            self.set_state_if_changed(&name, ServiceState::Suspended);
                            if let Some(svc) = self.services.get_mut(&name) {
                                svc.sched.paused_by = label;
                            }
                        }
                        After::Start => {
                            self.set_state_if_changed(&name, ServiceState::Stopped);
                            self.start_service(&name).await;
                            settled.restarted += 1;
                        }
                    }
                }
                self.sync_pid_file();
                self.write_status_file();
            }
            Finished::Probed {
                name,
                epoch,
                had_child,
                healthy,
                ready,
            } => {
                let Some(svc) = self.services.get_mut(&name) else {
                    return settled;
                };
                if svc.probing == Some(epoch) {
                    svc.probing = None;
                }
                // Stopped or respawned since the probe left, or its child died meanwhile (that
                // exit is `check_health`'s to decide).
                let child_alive = svc
                    .child
                    .as_mut()
                    .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                if svc.epoch == epoch && svc.killing.is_none() && had_child == child_alive {
                    self.apply_probe(&name, healthy, ready).await;
                }
            }
            Finished::Sampled(usage) => self.apply_usage(usage).await,
            Finished::PortHolder {
                name,
                epoch,
                conflict,
            } => {
                self.checking_holder.remove(&name);
                if self.services.get(&name).is_some_and(|s| s.epoch == epoch) {
                    self.set_port_conflict(&name, conflict);
                }
            }
            Finished::SessionReady(plan) => self.spawn_planned_session(*plan),
            Finished::Said { name, note } => {
                self.append_log_mark(&name, &note.message);
                self.note(&name, note);
            }
            Finished::Composed {
                name,
                epoch,
                failed,
            } => self.settle_compose(&name, epoch, failed).await,
        }
        settled
    }
}
