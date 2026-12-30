//! The headless run itself: singleton lock, signals, dependency step, the
//! single loop that owns the manager, and what it prints per event.

use std::path::Path;
use std::time::Duration;

use crate::sig::Signal;
use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out, Tone};
use tokio::signal;
use tokio::sync::mpsc;

use super::{Hub, RunKind};
use crate::control::{ControlRequest, ControlServer, Guard};
use crate::runtime::SingletonLock;
use crate::runtime::deps::{DepsOutcome, ensure_deps};
use crate::runtime::manager::{ManagerEvent, ServiceManager};
use crate::runtime::service::ServiceState;
use atlas_config::ProjectConfig;

/// Refuse to start when another atlas owns the project (the CLI prints the error and exits 1).
pub(crate) fn lock_or_err(root_dir: &Path) -> Result<SingletonLock> {
    let log_dir = crate::runtime::log_dir(root_dir);
    let lock_path = log_dir.join(".tui.lock");
    crate::runtime::ensure_log_dir(&log_dir).map_err(|e| {
        anyhow::anyhow!(t!(
            "tui_runtime_lock_log_dir",
            path = log_dir.display().to_string(),
            reason = e.to_string()
        ))
    })?;
    SingletonLock::acquire(&lock_path).map_err(|_| match SingletonLock::existing_pid(&lock_path) {
        Some(pid) => anyhow::anyhow!(t!("tui_runtime_lock_running_pid", pid = pid)),
        None => anyhow::anyhow!(t!("tui_runtime_lock_running")),
    })
}

pub(crate) fn term_signals() -> Result<(Signal, Signal)> {
    Ok((crate::sig::terminate()?, crate::sig::hangup()?))
}

/// Same `pre_command` staleness logic as the TUI, but before any service starts.
async fn run_deps(root_dir: &Path, cfg: &ProjectConfig) {
    match ensure_deps(
        root_dir,
        cfg.pre_command.as_deref(),
        cfg.pre_command_when,
        false,
    )
    .await
    {
        DepsOutcome::UpToDate => {}
        DepsOutcome::Installed => {
            eprintln!(
                "  {} {}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Done),
                t!("tui_runtime_deps_installed")
            )
        }
        DepsOutcome::Failed(reason) => {
            eprintln!(
                "  {} {}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Failed),
                t!("tui_runtime_deps_failed", reason = reason.render())
            )
        }
    }
}

/// The headless engine's state: services, health, control socket, status heartbeat,
/// disk logs, and the attach stream. Built by `RunnerLoop::start`, consumed by `run`.
struct RunnerLoop {
    cfg: ProjectConfig,
    foreground: bool,
    manager: ServiceManager,
    hub: Hub,
    event_rx: mpsc::UnboundedReceiver<ManagerEvent>,
    control_rx: Option<mpsc::Receiver<ControlRequest>>,
    sigterm: Signal,
    sighup: Signal,
    /// Watches the docker daemon and alerts when it dies or recovers; aborted on shutdown.
    watchdog: tokio::task::JoinHandle<()>,
}

impl RunnerLoop {
    /// Print the banner, build the manager and start every selected service.
    async fn start(
        root_dir: &Path,
        cfg: ProjectConfig,
        selection: &atlas_config::Selection,
        adhoc_names: Vec<String>,
        foreground: bool,
        control_rx: Option<mpsc::Receiver<ControlRequest>>,
        guard: Option<Guard>,
    ) -> Result<Self> {
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
            t!(
                "tui_runtime_run_banner",
                mode = if foreground { "headless" } else { "runner" }
            )
        );
        println!(
            "  {}",
            t!("tui_runtime_run_project", name = cfg.name.as_str())
        );
        match selection.names() {
            Some(names) => println!(
                "  {}",
                t!(
                    "tui_runtime_run_services_of",
                    count = names.len(),
                    total = cfg.services.len(),
                    names = names
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            ),
            None => println!(
                "  {}",
                t!("tui_runtime_run_services", count = cfg.services.len())
            ),
        }
        println!();

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let mut manager =
            ServiceManager::with_selection(root_dir.to_path_buf(), &cfg, event_tx, selection);
        manager.set_mode("runner");
        manager.mark_adhoc(adhoc_names);
        let mut hub = Hub::new(&cfg.name);
        if let Some(guard) = guard {
            hub.set_guard(guard);
        }
        let (sigterm, sighup) = term_signals()?;

        run_deps(root_dir, &cfg).await;

        manager.start_all().await;

        let watchdog = tokio::spawn(crate::runtime::docker::watch_daemon(
            manager.event_tx.clone(),
        ));

        if foreground {
            println!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!(
                    "tui_runtime_run_started_foreground",
                    key = atlas_i18n::shortcut_for("ctrl-c", "linux", atlas_i18n::lang())
                )
            );
        } else {
            println!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!("tui_runtime_run_started_detached", command = "atlas down")
            );
        }
        println!();

        Ok(Self {
            cfg,
            foreground,
            manager,
            hub,
            event_rx,
            control_rx,
            sigterm,
            sighup,
            watchdog,
        })
    }

    /// Single loop owns the manager: forwards logs and, on InfraReady, starts
    /// the app services exactly like the TUI effect loop does. The 1s tick runs
    /// check_health (heartbeat for `--status`, reaping of exited children).
    async fn run(mut self) -> Result<()> {
        use atlas_core::sys::StopSignal;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        // Why the loop ends, for `last_exit` in the status file (`atlas_status` reads it afterwards).
        let cause = loop {
            tokio::select! {
                _ = signal::ctrl_c(), if self.foreground => break crate::sig::cause(StopSignal::Interrupt),
                _ = self.sigterm.recv() => break crate::sig::cause(StopSignal::Terminate),
                _ = self.sighup.recv() => break crate::sig::cause(StopSignal::Hangup),
                Some(req) = async { self.control_rx.as_mut().unwrap().recv().await }, if self.control_rx.is_some() => {
                    if self.hub.handle(&mut self.manager, &mut self.cfg, req).await {
                        break crate::runtime::last_exit::SHUTDOWN_REQUEST.to_string();
                    }
                }
                _ = tick.tick() => {
                    self.manager.check_health().await;
                    self.hub.tick(&mut self.manager);
                }
                Some(event) = self.event_rx.recv() => {
                    self.hub.on_event(&self.manager, &event);
                    handle_event(&mut self.manager, event, self.foreground).await;
                }
            }
        };

        println!();
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Needs),
            t!("tui_runtime_run_stopping")
        );

        self.watchdog.abort();
        self.hub.bye();
        self.manager.stop_all().await;
        // After the last status write of the stop: the final states stay, with the cause beside them.
        crate::runtime::last_exit::record(self.manager.log_dir(), &cause);

        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!("tui_runtime_run_done")
        );
        Ok(())
    }
}

/// The headless engine: services, health, control socket, status heartbeat, disk
/// logs, and the attach stream. Runs until SIGTERM/SIGHUP/Ctrl-C or `shutdown`.
pub async fn run(
    root_dir: &Path,
    select: &atlas_config::SelectionRequest,
    adhoc: &[String],
    kind: RunKind,
) -> Result<()> {
    // The detached runner writes to `.logs/runner.log`: English there, the display language on a terminal.
    let tag = match kind {
        RunKind::Foreground => atlas_i18n::lang(),
        RunKind::Background => atlas_core::lang::DEFAULT,
    };
    let (mut cfg, source) = atlas_config::load_or_detect_in(root_dir, tag)?;
    let adhoc_names = atlas_config::adhoc::add_all(&mut cfg, adhoc);
    // An ad-hoc service is always wanted, even when the user narrowed the selection.
    let mut select = select.clone();
    if select.is_narrowed() {
        select.services.extend(adhoc_names.iter().cloned());
    }
    let selection =
        atlas_config::resolve_selection(&cfg, &select).map_err(|e| anyhow::anyhow!(e))?;
    if source == atlas_config::ConfigSource::Detected {
        println!("{}", atlas_config::detected_notice(&cfg));
    }
    // Held for the whole run: the singleton lock and the control socket.
    let _lock = lock_or_err(root_dir)?;
    // After the singleton lock: one runner per checkout owns its names. Before `RunnerLoop` takes `cfg`, so the
    // status file and MCP see the proxied URLs from the first write.
    let _published = crate::runtime::proxy::Published::start(&mut cfg, root_dir);
    crate::runtime::last_exit::install_panic_hook(crate::runtime::log_dir(root_dir));
    let guard = Guard::new(&cfg, root_dir);
    let (_control, control_rx) = match ControlServer::bind(root_dir, guard.clone()) {
        Ok((s, rx)) => (Some(s), Some(rx)),
        Err(e) => {
            // The services still run, and nothing can reach them: say it where the person looks (`runner.log`).
            eprintln!(
                "{}",
                t!(
                    "tui_runtime_control_failed",
                    path = crate::control::socket_path(root_dir).display().to_string(),
                    reason = e.to_string()
                )
            );
            (None, None)
        }
    };
    RunnerLoop::start(
        root_dir,
        cfg,
        &selection,
        adhoc_names,
        kind == RunKind::Foreground,
        control_rx,
        Some(guard),
    )
    .await?
    .run()
    .await
}

/// What the runner does with one manager event (printing + the scheduler hooks the
/// TUI effect loop would otherwise run).
async fn handle_event(manager: &mut ServiceManager, event: ManagerEvent, foreground: bool) {
    match event {
        ManagerEvent::InfraReady { app_names } => {
            manager.start_app_services(&app_names).await;
        }
        // Action output is printed from ActionProgress below.
        ManagerEvent::LogLine { name, .. } if name.starts_with("action:") => {}
        // Service output has its own disk log; only a foreground run echoes it.
        ManagerEvent::LogLine { name, line, .. } => {
            if foreground {
                let prefix: String = name.chars().take(5).collect();
                println!("[{prefix:<5}] {line}");
            }
        }
        ManagerEvent::StateChanged { name, state } => {
            let out = Out::stderr();
            let icon = match state {
                ServiceState::Running => out.mark(Mark::Live),
                ServiceState::Starting => out.paint(Tone::Warn, "◌"),
                ServiceState::Failed => out.mark(Mark::Failed),
                ServiceState::Stopped => out.mark(Mark::Off),
                ServiceState::Disabled => out.paint(Tone::Dim, "⊘"),
                ServiceState::Suspended => out.paint(Tone::Dim, "⏸"),
                ServiceState::Unhealthy => out.paint(Tone::Bad, "‼"),
                ServiceState::Degraded => out.paint(Tone::Warn, "◐"),
            };
            eprintln!("{icon} {name}: {}", state.label());
            manager.update_state(&name, state);
        }
        ManagerEvent::CriticalAlert { note, .. } => {
            eprintln!("  [!] {}", note.render());
        }
        ManagerEvent::ServiceNote { name, note } => {
            eprintln!(
                "  {} {name}: {}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
                note.render()
            );
        }
        ManagerEvent::Offloop(finished) => {
            manager.settle(finished).await;
        }
        ManagerEvent::DockerSeen { seen } => manager.docker_seen(seen),
        ManagerEvent::LogReady { name } => manager.mark_log_ready(&name),
        ManagerEvent::TunnelState { state } => {
            eprintln!(
                "  {} {}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
                t!("tui_runtime_run_tunnel", state = state.label())
            );
            manager.write_status_file();
        }
        ManagerEvent::ActionProgress { label, line } => {
            println!(
                "{}",
                t!(
                    "tui_runtime_run_action_line",
                    label = label.as_str(),
                    line = line.as_str()
                )
            );
        }
        ManagerEvent::ActionCompleted { label, ok, resume } => {
            let (icon, line) = if ok {
                (
                    Out::stderr().mark(Mark::Done),
                    t!("tui_runtime_run_action_done", label = label.as_str()),
                )
            } else {
                (
                    Out::stderr().mark(Mark::Failed),
                    t!("tui_runtime_run_action_failed", label = label.as_str()),
                )
            };
            eprintln!("{icon} {line}");
            // Same as the TUI: services paused for the action come back afterwards.
            for name in resume {
                manager.restart_service(&name).await;
            }
        }
        _ => {}
    }
}
