use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc;

use super::types::{self, ManagedService};
use super::{ManagerEvent, ServiceManager};
use crate::config::{ProjectConfig, Selection};
use crate::runtime::service::{ServiceState, ServiceStatus};

impl ServiceManager {
    /// Like `new`, but only services in `selection` start at boot. The rest
    /// are tracked as `Disabled` (`off`): visible and startable by hand.
    pub fn with_selection(
        root_dir: PathBuf,
        config: &ProjectConfig,
        event_tx: mpsc::UnboundedSender<ManagerEvent>,
        selection: &Selection,
    ) -> Self {
        let log_dir = crate::runtime::log_dir(&root_dir);
        let started_at = crate::runtime::clock::now_secs();
        let session = format!("{}-{}", std::process::id(), started_at);
        let order = resolve_order(config);

        let mut services = HashMap::new();
        for name in &order {
            if let Some(def) = config.services.get(name) {
                if !def.is_enabled() {
                    continue;
                }
                services.insert(
                    name.clone(),
                    managed_service(
                        name,
                        def,
                        selection.contains(name),
                        selection.requested(name),
                    ),
                );
            }
        }
        mark_awaited_oneshots(&mut services, config);
        Self {
            root_dir: root_dir.clone(),
            log_dir,
            hygiene_run: format!(
                "{session}-{}",
                RUN_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ),
            session,
            started_at,
            min_uptime: super::types::MIN_UPTIME,
            services,
            order,
            event_tx,
            actions: config.actions.clone(),
            tunnel_cfg: config.tunnel.clone(),
            tunnel: None,
            tunnel_leases: Arc::default(),
            tunnel_kill_on_exit: true,
            docker_down: false,
            composing: Vec::new(),
            compose_whole: None,
            abandoned: Default::default(),
            docker: config.infra.as_ref().map(|infra| {
                crate::runtime::docker::DockerManager::new(&infra.compose_file, &root_dir)
            }),
            sessions: HashMap::new(),
            config_mobile: config.mobile.clone(),
            file_env: crate::runtime::envfile::load_env_files(&root_dir, &config.env_files),
            actions_in_flight: Arc::default(),
            mirror: None,
            mode: "tui",
            clients: 0,
            adhoc: HashSet::new(),
            sampled_at: None,
            tracked_at: None,
            hygiene: run_registry(),
            roots: Default::default(),
            usage_every: super::types::USAGE_EVERY,
            addresses: addresses_of(config),
            auto_ports: config.auto_ports.clone(),
            action_procs: Default::default(),
            off_loop: false,
            kills: Vec::new(),
            starting_sessions: HashMap::new(),
            session_seq: 0,
            sampling: false,
            checking_holder: Default::default(),
        }
    }

    /// Register `def` as a new service of this live run and queue it to start (ad-hoc
    /// services: `atlas -- <cmd>`). `false` when the name is taken.
    pub async fn add_service(&mut self, name: &str, def: &crate::config::ServiceDef) -> bool {
        if self.services.contains_key(name) {
            return false;
        }
        self.services
            .insert(name.to_string(), managed_service(name, def, true, true));
        self.order.push(name.to_string());
        self.adhoc.insert(name.to_string());
        self.queue_start(name);
        self.schedule().await;
        self.write_status_file();
        let _ = self.event_tx.send(ManagerEvent::StatusChanged);
        true
    }

    /// Mark boot-time services as ad-hoc (the runner started with `--adhoc`).
    pub fn mark_adhoc(&mut self, names: impl IntoIterator<Item = String>) {
        self.adhoc.extend(names);
    }

    /// The command of an ad-hoc service (`atlas -- <cmd>`), `None` for configured ones.
    pub fn adhoc_command(&self, name: &str) -> Option<String> {
        if !self.adhoc.contains(name) {
            return None;
        }
        self.services.get(name)?.command.clone()
    }
}

/// A service some dependent waits on with `completed_successfully` is a one-shot by
/// definition, even without an explicit `oneshot: true`.
pub(super) fn mark_awaited_oneshots(
    services: &mut HashMap<String, ManagedService>,
    config: &ProjectConfig,
) {
    let awaited_to_completion: HashSet<String> = config
        .services
        .values()
        .filter(|d| d.is_enabled())
        .flat_map(|d| d.deps())
        .filter(|(_, c)| *c == crate::config::Condition::CompletedSuccessfully)
        .map(|(n, _)| n)
        .collect();
    for (name, svc) in services.iter_mut() {
        if awaited_to_completion.contains(name) {
            svc.sched.oneshot = true;
        }
    }
}

/// Every service's address, by name, and every `routes:` entry's (#881): references and `ATLAS_URL_<NAME>` reach both.
pub(crate) fn addresses_of(
    config: &ProjectConfig,
) -> HashMap<String, atlas_core::address::ServiceAddress> {
    let scope = config.address_scope();
    config
        .services
        .iter()
        .map(|(name, def)| (name.clone(), scope.address(name, def.port)))
        .chain(
            config
                .routes
                .iter()
                .map(|(name, port)| (name.clone(), scope.address(name, Some(*port)))),
        )
        .collect()
}

/// The service's `env:`, plus its port under `port_env` when it names one (the spawner still sets `PORT` too).
fn service_env(def: &crate::config::ServiceDef) -> std::collections::HashMap<String, String> {
    let mut env = def.env.clone();
    if let (Some(var), Some(port)) = (&def.port_env, def.port) {
        env.insert(var.clone(), port.to_string());
    }
    env
}

/// The runtime record of one configured service. `selected`: part of this run's selection
/// (else it starts `Disabled`); `requested`: named explicitly, so it starts even with
/// `autostart: false`.
pub(super) fn managed_service(
    name: &str,
    def: &crate::config::ServiceDef,
    selected: bool,
    requested: bool,
) -> ManagedService {
    ManagedService {
        epoch: 0,
        killing: None,
        probing: None,
        // Services without a command are externally managed (docker-compose, etc.).
        // We track their port for health display but never spawn a child.
        command: def.run_command(),
        dir: def.dir.clone(),
        env: service_env(def),
        lock_file: def.lock_file.clone(),
        status: ServiceStatus {
            name: name.to_string(),
            state: if selected {
                ServiceState::Stopped
            } else {
                ServiceState::Disabled
            },
            port: def.port,
            health_url: def.health.clone().filter(|h| !h.is_empty()),
            pid: None,
        },
        child: None,
        critical: def.critical.unwrap_or(false),
        open_key: def.open_key,
        last_log: std::sync::Arc::new(std::sync::Mutex::new(String::new())),
        hide_logs: def.hide_logs == Some(true),
        tab_on_failure: def.hide_logs.is_none() && def.run_command().is_none(),
        stopped: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        compose: None,
        pumps: Vec::new(),
        exited_ok: false,
        probes: types::Probes::from_def(def),
        usage: None,
        mem: types::MemWatch::from_def(def),
        exit_code: None,
        autostart: def.is_autostart() || requested,
        deselected: !selected,
        sched: types::Sched::from_def(def),
    }
}

/// Topological sort of services based on depends_on.
pub(super) fn resolve_order(config: &ProjectConfig) -> Vec<String> {
    let mut order = Vec::new();
    let mut visited = std::collections::HashSet::new();

    fn visit(
        name: &str,
        config: &ProjectConfig,
        order: &mut Vec<String>,
        visited: &mut std::collections::HashSet<String>,
    ) {
        if visited.contains(name) {
            return;
        }
        visited.insert(name.to_string());
        if let Some(def) = config.services.get(name) {
            for (dep, _) in def.deps() {
                visit(&dep, config, order, visited);
            }
        }
        order.push(name.to_string());
    }

    // HashMap iteration is random per run; sort the roots so tab order, digit
    // jump keys and the sidebar are identical on every start. Dependencies are
    // still emitted before their dependents.
    let mut roots: Vec<&String> = config.services.keys().collect();
    roots.sort();
    for name in roots {
        visit(name, config, &mut order, &mut visited);
    }

    order
}

/// Distinguishes the managers of one process: the status `session` is `pid-epoch seconds`, which
/// two managers created in the same second share, and a shared hygiene tag would let one
/// manager's stop reap the other's services (a reap is by session).
static RUN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The registry of a run: the user's.
#[cfg(not(test))]
fn run_registry() -> atlas_core::hygiene::Registry {
    atlas_core::hygiene::Registry::open()
}

/// Unit tests run real processes under real managers, concurrently: every manager gets its OWN
/// throwaway registry (never `~/.atlas`, never one shared with another test), so a test's track,
/// reap or sweep can only ever see what that test's manager recorded.
#[cfg(test)]
fn run_registry() -> atlas_core::hygiene::Registry {
    static BASE: std::sync::LazyLock<tempfile::TempDir> =
        std::sync::LazyLock::new(|| tempfile::tempdir().expect("tempdir"));
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    atlas_core::hygiene::Registry::at(&BASE.path().join(n.to_string()))
}
