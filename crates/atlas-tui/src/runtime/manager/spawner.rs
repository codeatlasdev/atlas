use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::ServiceManager;
use super::types::{
    ManagerEvent, WATCH_HEALTHY_INTERVAL, WATCH_PROBE_TIMEOUT, WATCH_STARTUP_INTERVAL,
};
use crate::runtime::logs::{LogStream, spawn_line_pump};
use crate::runtime::note::Note;
use crate::runtime::service::ServiceState;

impl ServiceManager {
    pub(crate) async fn start_service(&mut self, name: &str) {
        if self.start_once_killed(name) {
            return;
        }
        let can_start = match self.services.get_mut(name) {
            Some(service) => match service.child.as_mut() {
                Some(child) => match child.try_wait() {
                    Ok(None) => false,
                    Ok(Some(_)) | Err(_) => {
                        service.child = None;
                        service.status.pid = None;
                        true
                    }
                },
                None => true,
            },
            None => false,
        };

        if !can_start {
            return;
        }
        // Started by hand (menu/palette/MCP): it joins the run from now on.
        if let Some(service) = self.services.get_mut(name) {
            service.deselected = false;
        }

        let (command, dir, port, extra_env, last_log, lock_file, ready_re) =
            match self.services.get(name) {
                Some(service) => (
                    service.command.clone(),
                    service.dir.clone(),
                    service.status.port,
                    service.env.clone(),
                    Arc::clone(&service.last_log),
                    service.lock_file.clone(),
                    service.sched.ready_log.clone(),
                ),
                None => return,
            };
        // No command: with `infra:` it is a compose service, started by `compose up`.
        // Without, it is externally managed — state was already set by wait_for_port.
        // Only set Starting if never probed (Stopped) or switched off (Disabled):
        // check_health then settles it from its port.
        let Some(command) = command else {
            if self.docker.is_some() {
                let idle = self.services.get(name).is_some_and(|s| {
                    s.compose.is_none() && s.status.state != ServiceState::Running
                });
                if idle {
                    self.compose_start(vec![name.to_string()], super::compose::Run::Start);
                }
                return;
            }
            if let Some(svc) = self.services.get(name)
                && matches!(
                    svc.status.state,
                    ServiceState::Stopped | ServiceState::Disabled
                )
            {
                self.set_state_if_changed(name, ServiceState::Starting);
            }
            return;
        };
        if command.trim().is_empty() {
            self.fail_to_start(name, &Note::new("spawn.empty_command", json!({})));
            return;
        }

        if let Some(svc) = self.services.get_mut(name) {
            svc.epoch += 1;
        }

        // Fresh readiness flag per spawn: a restarted service must log "ready" again.
        let log_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(svc) = self.services.get_mut(name) {
            svc.sched.log_ready = Arc::clone(&log_ready);
            svc.sched.spawned = true;
            svc.sched.spawned_at = Some(std::time::Instant::now());
            // A restart goes Starting → Starting: the wait clock restarts too.
            svc.sched.starting_since = Some(std::time::Instant::now());
            svc.sched.completed_ok = false;
            svc.sched.fail_reason = None;
            // Fresh slots: the previous spawn's watcher must not write into these.
            svc.sched.held = Default::default();
            svc.sched.unanswered = svc.sched.unanswered.take().map(|_| Arc::default());
            svc.exit_code = None;
            // Nothing of the previous process's health carries over; the pumps of this
            // spawn write into this fresh context.
            svc.probes.reset_for_spawn();
            // A respawn closes a leak-watch cycle with what the old process reached.
            svc.mem.on_respawn();
        }
        let health_ctx = self
            .services
            .get(name)
            .map(|s| Arc::clone(&s.probes.ctx))
            .unwrap_or_default();

        self.set_state_if_changed(name, ServiceState::Starting);

        if let Some(lock) = &lock_file {
            crate::runtime::envfile::cleanup_lock(&self.root_dir, lock).await;
        }

        // The port may be held by something atlas did not start (an agent's `bun dev`, another
        // project). Name it now, in the service's own log, instead of leaving the developer
        // with the framework's "another dev server is already running". The spawn still goes
        // ahead: some tools pick another port, and the framework's message stays in the log.
        if let Some(p) = port {
            self.detect_port_conflict(name, p).await;
        }

        // `${api.url}` and friends (#873), from this run's addresses: a worktree, a reload or the proxy changes them.
        let command = crate::config::refs::expand(&command, Some(name), &self.addresses);
        let extra_env: std::collections::HashMap<String, String> = extra_env
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    crate::config::refs::expand(v, Some(name), &self.addresses),
                )
            })
            .collect();
        let work_dir = dir
            .as_ref()
            .map(|d| self.root_dir.join(d))
            .unwrap_or_else(|| self.root_dir.clone());
        // A `port: auto` service whose server ignores `PORT` (Vite, Astro, Expo…) gets the port as flags (#872).
        // Fixed ports are left as written: their command already knows the number.
        let command = match port {
            Some(p) if self.auto_ports.contains(name) => {
                crate::runtime::frameworks::adapt(&command, p, &work_dir)
            }
            _ => command,
        };
        let mut cmd = crate::runtime::process::task_command(&command);
        cmd.current_dir(&work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Env precedence (low→high): login shell < peer URLs (`ATLAS_URL_<SERVICE>`) < env_files < service `env:`
        // < atlas-injected (PORT, FORCE_COLOR, BROWSER below). A peer URL the user sets by hand wins.
        let login = atlas_core::login_env::vars();
        // HTTPS (#875): Node and Bun add the proxy's local CA to the roots they trust, so a server-side `fetch` of an
        // https Atlas URL works. Additive (unlike `SSL_CERT_FILE`, which would replace the system bundle); a value the
        // shell, an env file or `env:` sets wins.
        if let Some(ca) = crate::runtime::proxy::node_ca()
            && !login
                .iter()
                .any(|(k, _)| k == crate::runtime::proxy::NODE_CA_ENV)
        {
            cmd.env(crate::runtime::proxy::NODE_CA_ENV, ca);
        }
        cmd.envs(login);
        cmd.envs(crate::config::refs::peer_env(name, &self.addresses));
        cmd.envs(crate::runtime::envfile::layered_env(
            &self.file_env,
            &extra_env,
        ));

        // Inject the configured port so services that default to their own port
        // (e.g. `process.env.PORT || 3001`) respect atlas.yaml.
        if let Some(p) = port {
            cmd.env("PORT", p.to_string());
        }

        // Prevent interactive TTY detection in node/bun children — avoids
        // SIGTTOU when vite/bun tries to write to a terminal it doesn't own.
        cmd.env("FORCE_COLOR", "1")
            .env_remove("NO_COLOR")
            .env("BROWSER", "none");

        // Inject docker socket for commands that use docker/docker compose
        if command.starts_with("docker") {
            crate::runtime::docker::apply_docker_env(&mut cmd);
        }

        // Last, so a service `env:` can never retag its tree into another session.
        self.tag_spawn(&mut cmd, name);
        let result = cmd.spawn();

        match result {
            Ok(mut child) => {
                let pid = child.id();
                if let Some(pid) = pid {
                    self.register_root(name, pid, atlas_core::hygiene::Kind::Service);
                }
                if let Some(service) = self.services.get_mut(name) {
                    service.status.pid = pid;
                }

                // Disk log: rotate on (re)start; stdout/stderr readers each own an
                // append handle so no lock is shared across tasks or services.
                let (mut log_out, mut log_err) =
                    super::disk_log::open_service_writers(&self.log_dir, name);

                let _ = self.event_tx.send(ManagerEvent::ServiceRestarted {
                    name: name.to_string(),
                });
                // After the writers above rotated the log: a line written earlier would move
                // to `.prev.log` with it. Once per spawn, so a restart on the same holder says it again.
                self.announce_port_conflict(name);
                let mut pumps = Vec::with_capacity(2);
                if let Some(stdout) = child.stdout.take() {
                    let tx = self.event_tx.clone();
                    let service_name = name.to_string();
                    let last_log_stdout = Arc::clone(&last_log);
                    let ready = ready_re.clone();
                    let flag = Arc::clone(&log_ready);
                    let ctx = Arc::clone(&health_ctx);
                    pumps.push(spawn_line_pump(stdout, move |line| {
                        if let Some(w) = log_out.as_mut() {
                            w.write_line(LogStream::Stdout, &line);
                        }
                        detect_ready(&ready, &flag, &line, &service_name, &tx);
                        feed_context(&ctx, &line);
                        if let Ok(mut guard) = last_log_stdout.lock() {
                            *guard = line.clone();
                        }
                        let _ = tx.send(ManagerEvent::LogLine {
                            name: service_name.clone(),
                            line,
                            stream: LogStream::Stdout,
                        });
                    }));
                }

                if let Some(stderr) = child.stderr.take() {
                    let tx = self.event_tx.clone();
                    let service_name = name.to_string();
                    let last_log_stderr = Arc::clone(&last_log);
                    let ready = ready_re.clone();
                    let flag = Arc::clone(&log_ready);
                    let ctx = Arc::clone(&health_ctx);
                    pumps.push(spawn_line_pump(stderr, move |line| {
                        if let Some(w) = log_err.as_mut() {
                            w.write_line(LogStream::Stderr, &line);
                        }
                        detect_ready(&ready, &flag, &line, &service_name, &tx);
                        feed_context(&ctx, &line);
                        if let Ok(mut guard) = last_log_stderr.lock() {
                            *guard = line.clone();
                        }
                        let _ = tx.send(ManagerEvent::LogLine {
                            name: service_name.clone(),
                            line,
                            stream: LogStream::Stderr,
                        });
                    }));
                }

                if let Some(service) = self.services.get_mut(name) {
                    service.child = Some(child);
                    // The previous spawn's pumps (if it crashed on its own) are
                    // retired together with its watcher.
                    for old in std::mem::replace(&mut service.pumps, pumps) {
                        old.abort();
                    }
                    service.exited_ok = false;
                    // `start_timeout` counts from the process, not from the port lookup before it.
                    service.sched.starting_since = Some(std::time::Instant::now());
                    // Retire the previous spawn's watcher (it may still be running
                    // if the service crashed on its own), then give this spawn a
                    // fresh flag so the old watcher can never be revived.
                    service
                        .stopped
                        .store(true, std::sync::atomic::Ordering::Release);
                    service.stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
                }

                // Per-service health watcher — runs independently of the periodic
                // tick. Polls at 500ms while Starting, 3s once Running.
                let tx_watch = self.event_tx.clone();
                let svc_name = name.to_string();
                let health_url = self
                    .services
                    .get(name)
                    .and_then(|s| s.status.health_url.clone());
                let watch_port = self.services.get(name).and_then(|s| s.status.port);
                let watch_timeout = self
                    .services
                    .get(name)
                    .map_or(WATCH_PROBE_TIMEOUT, |s| s.probes.timeout);
                let log_driven = ready_re.is_some();
                let unanswered = self.services[name].sched.unanswered.clone();
                // This spawn's stop flag: the watcher bails out when it is set.
                let stopped = self
                    .services
                    .get(name)
                    .map(|s| Arc::clone(&s.stopped))
                    .unwrap_or_default();
                let min_uptime = self.min_uptime;
                // A foreign process held the port when this spawn started: an open port is then no proof that
                // OUR process bound it (the second worktree of a repository, an agent's `bun dev`).
                let foreign_holder = self
                    .services
                    .get(name)
                    .is_some_and(|s| s.sched.port_conflict.is_some());
                let holder = self.port_check(name, foreign_holder);
                tokio::spawn(async move {
                    let mut interval = WATCH_STARTUP_INTERVAL;
                    let mut last: Option<ServiceState> = None;
                    loop {
                        tokio::time::sleep(interval).await;
                        // Service was stopped intentionally — don't emit any state.
                        if stopped.load(std::sync::atomic::Ordering::Acquire) {
                            break;
                        }
                        if log_driven {
                            // `ready_log` is this service's readiness signal: the log
                            // reader emits Running; exit detection is check_health's job.
                            break;
                        }
                        let waiting = unanswered.as_deref().filter(|_| last.is_none());
                        let probed = startup_probe(
                            waiting,
                            health_url.as_deref(),
                            watch_port,
                            watch_timeout,
                        )
                        .await;
                        // Stopped while the probe waited.
                        if stopped.load(std::sync::atomic::Ordering::Acquire) {
                            break;
                        }
                        let Some(healthy) = probed else {
                            // No probe available: alive for MIN_UPTIME = running.
                            // A crash inside the window is decided by check_health,
                            // which also retires this watcher via `stopped`.
                            tokio::time::sleep(min_uptime).await;
                            if !stopped.load(std::sync::atomic::Ordering::Acquire) {
                                let _ = tx_watch.send(ManagerEvent::StateChanged {
                                    name: svc_name.clone(),
                                    state: ServiceState::Running,
                                });
                            }
                            break;
                        };
                        // A live service that stops answering is `unhealthy`, and that is
                        // `check_health`'s call (it owns the miss counter and the log context);
                        // this watcher only promotes Starting → Running and recovery.
                        if !healthy {
                            interval = WATCH_STARTUP_INTERVAL;
                            continue;
                        }
                        // An open port is not this service's until whoever else could have bound it is ruled out.
                        if last.is_none()
                            && let Some(port) = watch_port
                            && holder.taken(port).await
                        {
                            continue;
                        }
                        interval = WATCH_HEALTHY_INTERVAL;
                        let next_state = ServiceState::Running;
                        // Emit transitions only: re-sending Running every tick floods
                        // the runner log, subscribers and the desktop.
                        if last.as_ref() == Some(&next_state) {
                            continue;
                        }
                        last = Some(next_state.clone());
                        if tx_watch
                            .send(ManagerEvent::StateChanged {
                                name: svc_name.clone(),
                                state: next_state,
                            })
                            .is_err()
                        {
                            break; // channel closed, manager shut down
                        }
                    }
                });
                self.sync_pid_file();
            }
            Err(e) => {
                let wd = dir.as_deref().map_or(".".to_string(), str::to_string);
                self.fail_to_start(
                    name,
                    &Note::new(
                        "spawn.failed",
                        json!({"command": command, "dir": wd, "error": e.to_string()}),
                    ),
                );
            }
        }
    }

    /// The port check of the watcher of `name`; `foreign`: a stranger held the port when it started.
    fn port_check(&self, name: &str, foreign: bool) -> PortCheck {
        PortCheck {
            name: name.to_string(),
            root: self.root_dir.clone(),
            log_dir: self.log_dir.clone(),
            roots: Arc::clone(&self.roots),
            held: Arc::clone(&self.services[name].sched.held),
            foreign,
            tx: self.event_tx.clone(),
        }
    }

    /// A start that never produced a process: no pipe will ever carry a reason, so say it here: the
    /// card note (`fail_reason`), the service's log on disk and the live View logs buffer.
    pub(crate) fn fail_to_start(&mut self, name: &str, reason: &Note) {
        self.record_failure(&[name.to_string()], reason);
        self.set_state_if_changed(name, ServiceState::Failed);
    }

    pub(crate) async fn stop_service(&mut self, name: &str) {
        self.stop_services(&[name.to_string()]).await;
    }

    /// Stop a service and mark it Disabled so health checks skip it.
    pub async fn stop_service_disabled(&mut self, name: &str) {
        if self.off_loop {
            self.kill_off_loop(&[name.to_string()], super::offloop::After::Disable);
            return;
        }
        self.stop_service(name).await;
        self.set_state_if_changed(name, ServiceState::Disabled);
    }

    /// Kill any leftover processes from a previous atlas run.
    pub(crate) async fn kill_orphans(&mut self) {
        let locks: Vec<String> = self
            .services
            .values()
            .filter_map(|s| s.lock_file.clone())
            .collect();
        for lock in &locks {
            crate::runtime::envfile::cleanup_lock(&self.root_dir, lock).await;
        }
        let pid_path = crate::runtime::pid_file(&self.root_dir);
        if let Ok(contents) = tokio::fs::read_to_string(&pid_path).await {
            let our_pid = std::process::id() as i32;
            let our_ppid = atlas_core::sys::parent_pid() as i32;

            let pids: Vec<i32> = contents
                .lines()
                .filter_map(|l| l.trim().parse::<i32>().ok())
                // Never kill ourselves, our parent, or system processes
                .filter(|&pid| pid > 1 && pid != our_pid && pid != our_ppid)
                // Safety check: only kill processes that look like service
                // runtimes (bun, node, turbo, sh, python, deno …).
                // This prevents a recycled PID from wiping fish/OrbStack/etc.
                .filter(|&pid| crate::runtime::process::pid_is_service_runtime(pid))
                .collect();

            // Verified roots only; their descendants (turbo tasks in new process
            // groups) are collected from one process-table snapshot. Never by port.
            crate::runtime::process::kill_stale_tree(&pids, Duration::from_millis(300)).await;
            let _ = tokio::fs::remove_file(&pid_path).await;
        }
    }

    /// Rewrite .logs/.pids with every currently-running child PID.
    /// Called at the end of every start/stop so orphan cleanup is always current.
    pub(crate) fn sync_pid_file(&self) {
        let pid_path = crate::runtime::pid_file(&self.root_dir);
        let pids: Vec<String> = self
            .order
            .iter()
            .filter_map(|n| {
                self.services
                    .get(n)
                    .and_then(|s| s.status.pid)
                    .map(|p| p.to_string())
            })
            .collect();
        if let Ok(mut roots) = self.roots.lock() {
            *roots = self
                .order
                .iter()
                .filter_map(|n| Some((n.clone(), self.services.get(n)?.status.pid? as i32)))
                .collect();
        }
        let _ = crate::runtime::ensure_log_dir(&self.log_dir);
        if pids.is_empty() {
            let _ = std::fs::remove_file(&pid_path);
        } else {
            let _ = atlas_core::fs::write_atomic(
                &pid_path,
                pids.join("\n").as_bytes(),
                atlas_core::fs::Mode::Default,
            );
        }
    }
}

/// What a watcher needs to tell whose listener answered on the port.
struct PortCheck {
    name: String,
    root: std::path::PathBuf,
    log_dir: std::path::PathBuf,
    roots: Arc<std::sync::Mutex<Vec<(String, i32)>>>,
    held: Arc<std::sync::Mutex<Option<crate::runtime::port_conflict::PortConflict>>>,
    /// A stranger held the port when this spawn started.
    foreign: bool,
    tx: tokio::sync::mpsc::UnboundedSender<ManagerEvent>,
}

impl PortCheck {
    /// True while `port` is served by a sibling service (kept in `held`, said once in the log) or still by the
    /// stranger found at the start. A stranger's own exit is `check_health`'s call and ends the watcher.
    async fn taken(&self, port: u16) -> bool {
        use crate::runtime::port_conflict::{Holder, holder_of, sibling_holder};
        let roots = self.roots.lock().map(|r| r.clone()).unwrap_or_default();
        let (name, root, foreign) = (self.name.clone(), self.root.clone(), self.foreign);
        let found = tokio::task::spawn_blocking(move || {
            let sibling = sibling_holder(port, &name, &roots);
            let stranger = sibling.is_none()
                && foreign
                && matches!(holder_of(&root, port), Some(Holder::Foreign(_)));
            (sibling, stranger)
        })
        .await;
        let Ok((sibling, stranger)) = found else {
            return true;
        };
        let taken = stranger || sibling.is_some();
        let Ok(mut held) = self.held.lock() else {
            return taken;
        };
        if *held != sibling {
            if let Some(c) = &sibling {
                let line = c.describe(port);
                super::append_mark(&self.log_dir, &self.name, &line);
                let _ = self.tx.send(ManagerEvent::LogLine {
                    name: self.name.clone(),
                    line,
                    stream: LogStream::Stderr,
                });
            }
            *held = sibling;
            let _ = self.tx.send(ManagerEvent::StatusChanged);
        }
        taken
    }
}

/// The watcher's probe. `unanswered` is set for a web service that is not Running yet: it has to answer a request,
/// not only accept one, and the flag stands while a connection was accepted and no answer came.
async fn startup_probe(
    unanswered: Option<&std::sync::atomic::AtomicBool>,
    health_url: Option<&str>,
    port: Option<u16>,
    timeout: std::time::Duration,
) -> Option<bool> {
    use std::sync::atomic::Ordering;
    let (Some(flag), Some(port)) = (unanswered, port) else {
        return crate::runtime::health::probe(health_url, port, timeout).await;
    };
    let answered =
        crate::runtime::health::answers(port, timeout, || flag.store(true, Ordering::Release))
            .await;
    if answered != Some(false) {
        flag.store(false, Ordering::Release);
    }
    Some(answered == Some(true))
}

/// Mark `flag` and tell the manager once when `line` matches the service's `ready_log`.
fn detect_ready(
    re: &Option<regex::Regex>,
    flag: &std::sync::atomic::AtomicBool,
    line: &str,
    name: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<ManagerEvent>,
) {
    use std::sync::atomic::Ordering;
    if let Some(re) = re
        && !flag.load(Ordering::Acquire)
        && re.is_match(&crate::runtime::text::strip_ansi(line))
    {
        flag.store(true, Ordering::Release);
        let _ = tx.send(ManagerEvent::LogReady {
            name: name.to_string(),
        });
    }
}

/// Hand one output line to the service's health context (last lines, repeated errors, reloads).
fn feed_context(ctx: &crate::runtime::probe::SharedContext, line: &str) {
    let error =
        crate::runtime::logs::LogLevel::detect(line) == crate::runtime::logs::LogLevel::Error;
    if let Ok(mut c) = ctx.lock() {
        c.push(line, error, std::time::Instant::now());
        c.note_reload(line, crate::runtime::clock::now_secs());
    }
}
