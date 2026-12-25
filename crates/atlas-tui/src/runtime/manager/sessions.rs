use std::process::Stdio;

use tokio::io::AsyncWriteExt;

use super::actions::drain_pumps;
use super::mobile::detect_mobile_phase;
use super::types::ManagedSession;
use super::{Finished, ManagerEvent, ServiceManager};
use crate::runtime::logs::LogStream;

/// A session waiting for what comes before its process.
#[derive(Debug, Clone)]
pub struct SessionPlan {
    seq: u64,
    action: crate::config::ActionConfig,
    /// Services it paused, started again when it ends.
    resume: Vec<String>,
    device_id_hint: Option<String>,
    host_env: Vec<(&'static str, String)>,
}

impl ServiceManager {
    /// Spawn a `session: true` action with an optional pre-selected device ID.
    /// Injects APPLE_DEVELOPMENT_TEAM env var from atlas.local.yaml — the correct
    /// way for Tauri to pick up the team ID on project generation.
    pub async fn run_session_with_device(
        &mut self,
        key: char,
        device_id: Option<String>,
    ) -> Option<String> {
        let mut action = self.find_action(key)?;
        // Prefer explicit device_id arg; fall back to pinned device_id in atlas.yaml
        let resolved = device_id.clone().or_else(|| action.device_id.clone());
        if let Some(id) = &resolved {
            action.command = format!("{} --device {}", action.command, id);
        }
        self.run_session_action(action, resolved).await
    }

    /// Spawn a `session: true` action — opens a dedicated log tab with
    /// stdout/stderr streamed in real time and basic stdin forwarding.
    /// If a session with the same label is already running, it is killed first.
    pub async fn run_session(&mut self, key: char) -> Option<String> {
        let action = self.find_action(key)?;
        self.run_session_action(action, None).await
    }

    async fn run_session_action(
        &mut self,
        action: crate::config::ActionConfig,
        device_id_hint: Option<String>,
    ) -> Option<String> {
        let label = action.label.clone();

        // Kill any existing session with the same label
        self.stop_session(&label).await;

        // Suspend services as with regular actions; resume only those that were
        // live (a service the user stopped on purpose must stay stopped).
        let resume = self.pause_for_action(&action.pause_services, None).await;

        self.session_seq += 1;
        let seq = self.session_seq;
        let prepare = self.prepare_session(SessionPlan {
            seq,
            action,
            resume,
            device_id_hint,
            host_env: Vec::new(),
        });
        if self.off_loop {
            self.starting_sessions.insert(label.clone(), seq);
            let tx = self.event_tx.clone();
            tokio::spawn(async move {
                let plan = Box::new(prepare.await);
                let _ = tx.send(ManagerEvent::Offloop(Finished::SessionReady(plan)));
            });
            return Some(label);
        }
        let plan = prepare.await;
        self.spawn_session(plan)
    }

    /// Everything slow a session waits for before its process: the services it pauses, their ports,
    /// the iOS project patch and the host a device reaches this computer on.
    fn prepare_session(
        &self,
        mut plan: SessionPlan,
    ) -> impl Future<Output = SessionPlan> + Send + 'static {
        let paused = self.kills_done();
        let ports: Vec<u16> = plan
            .resume
            .iter()
            .filter_map(|n| self.services.get(n.as_str()).and_then(|s| s.status.port))
            .collect();
        let ios = matches!(
            plan.action.platform,
            Some(crate::config::SessionPlatform::Ios)
        );
        let root = self.root_dir.clone();
        // host_mode: tell the dev server which host to advertise to the device.
        // Only for mobile (platform) sessions. A value the user already provides
        // (env_files, a service `env`, or the inherited environment) is kept.
        let missing: Vec<&'static str> = if plan.action.platform.is_some() {
            let user_set = |var: &str| {
                self.file_env.contains_key(var)
                    || self.services.values().any(|s| s.env.contains_key(var))
                    || std::env::var_os(var).is_some()
            };
            crate::runtime::dev_host::ENV_VARS
                .iter()
                .copied()
                .filter(|v| !user_set(v))
                .collect()
        } else {
            Vec::new()
        };
        async move {
            paused.await;
            // Wait for suspended services' ports to be free before spawning.
            // This avoids the race where the child vite process is still holding
            // the port when Tauri's beforeDevCommand tries to bind it.
            for port in ports {
                crate::runtime::health::wait_port_free(
                    "127.0.0.1",
                    port,
                    std::time::Duration::from_secs(5),
                )
                .await;
            }
            // iOS: ensure the generated project.yml has the correct PATH for the build phase.
            // Tauri's xcode-script needs bun and cargo, but Xcode runs build phases with a
            // minimal PATH that doesn't include ~/.bun/bin or ~/.cargo/bin.
            // We patch project.yml transparently — survives tauri ios init overwrites.
            if ios {
                ServiceManager::patch_ios_project_yml_path(root).await;
            }
            if !missing.is_empty() {
                let (mode, platform, device) = (
                    plan.action.host_mode,
                    plan.action.platform.clone(),
                    plan.device_id_hint.clone(),
                );
                // route/ifconfig/xcrun are blocking subprocesses: off the runtime.
                let host = tokio::task::spawn_blocking(move || {
                    crate::runtime::dev_host::resolve_blocking(
                        mode,
                        platform.as_ref(),
                        device.as_deref(),
                    )
                })
                .await
                .unwrap_or_else(|_| crate::runtime::dev_host::LOOPBACK.to_string());
                plan.host_env = missing.into_iter().map(|v| (v, host.clone())).collect();
            }
            plan
        }
    }

    /// A preparation that came back. One stopped or replaced meanwhile starts nothing and gives the
    /// services it paused back.
    pub(super) fn spawn_planned_session(&mut self, plan: SessionPlan) {
        let label = plan.action.label.clone();
        if self.starting_sessions.get(&label) != Some(&plan.seq) {
            self.resume_after_session(plan.resume);
            return;
        }
        self.starting_sessions.remove(&label);
        self.spawn_session(plan);
    }

    fn resume_after_session(&self, resume: Vec<String>) {
        for name in resume {
            let _ = self.event_tx.send(ManagerEvent::ActionCompleted {
                label: String::new(),
                ok: true,
                resume: vec![name],
            });
        }
    }

    fn spawn_session(&mut self, plan: SessionPlan) -> Option<String> {
        let SessionPlan {
            action,
            resume,
            host_env,
            ..
        } = plan;
        let label = action.label.clone();

        let mut cmd = crate::runtime::process::task_command(&action.spawn_command());
        cmd.current_dir(&self.root_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // The user's login-shell env (a desktop launch has a bare PATH), then env_files on top.
        cmd.envs(atlas_core::login_env::vars());
        cmd.envs(&self.file_env);

        // Inject env from atlas.local.yaml frontend service (Android SDK, etc.)
        for svc in self.services.values() {
            for (k, v) in &svc.env {
                cmd.env(k, v);
            }
        }

        // Inject APPLE_DEVELOPMENT_TEAM from mobile.ios.team_id — this is the
        // env var Tauri reads to set DEVELOPMENT_TEAM in the generated .xcodeproj.
        // Each dev sets their own team_id in atlas.local.yaml (never committed).
        if let Some(crate::config::SessionPlatform::Ios) = &action.platform
            && let Some(ios) = &self.config_mobile.ios
            && let Some(team_id) = &ios.team_id
        {
            cmd.env("APPLE_DEVELOPMENT_TEAM", team_id);
        }

        cmd.envs(host_env);

        let tag_name = format!("session/{label}");
        self.tag_spawn(&mut cmd, &tag_name);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = self.event_tx.send(ManagerEvent::SessionEnded {
                    label: label.clone(),
                    ok: false,
                });
                tracing::error!("session spawn failed: {e}");
                return None;
            }
        };

        let stdin = child.stdin.take().map(|mut pipe| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
            tokio::spawn(async move {
                while let Some(bytes) = rx.recv().await {
                    if pipe.write_all(&bytes).await.is_err() || pipe.flush().await.is_err() {
                        break;
                    }
                }
            });
            tx
        });
        if let Some(pid) = child.id() {
            self.register_root(&tag_name, pid, atlas_core::hygiene::Kind::Agent);
        }

        // stdout and stderr both stream log lines, with mobile phase detection
        // when platform is set (Gradle/xcode errors come on stderr).
        let pumps: Vec<_> =
            [
                child.stdout.take().map(|s| {
                    self.session_pump(s, &label, action.platform.clone(), LogStream::Stdout)
                }),
                child.stderr.take().map(|s| {
                    self.session_pump(s, &label, action.platform.clone(), LogStream::Stderr)
                }),
            ]
            .into_iter()
            .flatten()
            .collect();

        let _ = self.event_tx.send(ManagerEvent::SessionStarted {
            label: label.clone(),
        });

        self.sessions.insert(
            label.clone(),
            ManagedSession {
                child,
                stdin,
                resume,
                pumps,
            },
        );

        Some(label)
    }

    fn session_pump(
        &self,
        stream: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        label: &str,
        platform: Option<crate::config::SessionPlatform>,
        kind: LogStream,
    ) -> tokio::task::JoinHandle<()> {
        let tx = self.event_tx.clone();
        let tab = label.to_string();
        crate::runtime::logs::spawn_line_pump(stream, move |line| {
            if let Some(p) = &platform
                && let Some(phase) = detect_mobile_phase(&line, p)
            {
                let _ = tx.send(ManagerEvent::MobileSessionPhaseChanged {
                    label: tab.clone(),
                    phase,
                });
            }
            let _ = tx.send(ManagerEvent::LogLine {
                name: tab.clone(),
                line,
                stream: kind,
            });
        })
    }

    /// Collect sessions whose child exited on its own. `try_wait` reaps the
    /// zombie, so (unlike `kill(pid, 0)`) it sees the exit. Emits `SessionEnded`
    /// and resumes the services the session had paused.
    pub(crate) async fn reap_sessions(&mut self) {
        let exited: Vec<(String, bool)> = self
            .sessions
            .iter_mut()
            .filter_map(|(label, s)| match s.child.try_wait() {
                Ok(Some(status)) => Some((label.clone(), status.success())),
                _ => None,
            })
            .collect();
        for (label, ok) in exited {
            let Some(mut session) = self.sessions.remove(&label) else {
                continue;
            };
            // The child is gone: let the pumps flush buffered output, but a
            // background grandchild holding the pipes must not keep them alive.
            let pumps = std::mem::take(&mut session.pumps);
            // Whatever the session left behind under its tag (a device log tailer, a dev server
            // started by the build) has no session to answer to.
            let tags = vec![self.session_tag(&format!("session/{label}"))];
            let (registry, tx) = (self.hygiene.clone(), self.event_tx.clone());
            let resume = session.resume;
            let end = async move {
                drain_pumps(pumps).await;
                super::offloop::reap(tags, registry).await;
                let _ = tx.send(ManagerEvent::SessionEnded { label, ok });
                for name in resume {
                    let _ = tx.send(ManagerEvent::ActionCompleted {
                        label: String::new(),
                        ok: true,
                        resume: vec![name],
                    });
                }
            };
            if self.off_loop {
                self.spawn_tracked(end);
            } else {
                end.await;
            }
        }
    }

    /// Kill a running session by label and clean up. One still being prepared never starts.
    pub async fn stop_session(&mut self, label: &str) {
        self.starting_sessions.remove(label);
        if let Some(mut session) = self.sessions.remove(label) {
            // Drop stdin first so the process sees EOF
            drop(session.stdin.take());
            let tags = vec![self.session_tag(&format!("session/{label}"))];
            let registry = self.hygiene.clone();
            let end = async move {
                crate::runtime::process::kill_gracefully(
                    &mut session.child,
                    std::time::Duration::from_secs(2),
                )
                .await;
                let _ = session.child.kill().await;
                for pump in session.pumps.drain(..) {
                    pump.abort();
                }
                super::offloop::reap(tags, registry).await;
            };
            if self.off_loop {
                self.spawn_tracked(end);
            } else {
                end.await;
            }
        }
    }

    /// Send input bytes to a named session's stdin.
    pub fn send_session_input(&mut self, label: &str, bytes: &[u8]) {
        if let Some(stdin) = self.sessions.get(label).and_then(|s| s.stdin.as_ref()) {
            let _ = stdin.send(bytes.to_vec());
        }
    }

    /// True if a session with the given label is running or being prepared.
    pub fn session_active(&self, label: &str) -> bool {
        self.sessions.contains_key(label) || self.starting_sessions.contains_key(label)
    }
}
