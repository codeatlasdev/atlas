//! Live config reload: apply a freshly loaded `ProjectConfig` to a running manager.
//!
//! Only what a service block says is applied: a service whose block changed is restarted, a
//! new one is started, a removed one is stopped and forgotten, every other one is not touched
//! (same process, same pid). Actions and `env_files` are taken from the new config for what
//! starts next. Tunnel, infra and `agents:` are fixed for the run; the report names them when
//! they differ so nobody waits for an effect that needs `atlas down` and `atlas dev`.

use serde::Serialize;

use super::ServiceManager;
use super::graph::{managed_service, resolve_order};
use crate::config::ProjectConfig;
use crate::runtime::service::ServiceState;

/// What [`ServiceManager::apply_config`] did, by service name.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct ReloadReport {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Block changed: stopped and started again from the new definition.
    pub restarted: Vec<String>,
    pub unchanged: Vec<String>,
    /// Parts of the config that only take effect on the next `atlas dev`.
    pub needs_restart: Vec<String>,
}

impl ServiceManager {
    /// Apply `new` (a valid config) over what runs now, which was built from `old`.
    pub async fn apply_config(&mut self, old: &ProjectConfig, new: &ProjectConfig) -> ReloadReport {
        let mut report = ReloadReport::default();
        fn enabled<'a>(c: &'a ProjectConfig, n: &str) -> Option<&'a crate::config::ServiceDef> {
            c.services.get(n).filter(|d| d.is_enabled())
        }

        // Ad-hoc services (`atlas -- <cmd>`) are not in the file: they stay as they are.
        let names: Vec<String> = self.order.clone();
        for name in names {
            if self.adhoc.contains(&name) {
                continue;
            }
            match (enabled(old, &name), enabled(new, &name)) {
                (_, None) => {
                    self.stop_service(&name).await;
                    self.services.remove(&name);
                    self.order.retain(|n| n != &name);
                    report.removed.push(name);
                }
                (Some(o), Some(n)) if o == n => report.unchanged.push(name),
                (_, Some(def)) => {
                    let prior = self.services.get(&name);
                    let deselected = prior.is_some_and(|s| s.deselected);
                    // Switched off by a user or an agent: the new block applies, the switch stays.
                    let off = deselected
                        || prior.is_some_and(|s| s.status.state == ServiceState::Disabled);
                    self.stop_service(&name).await;
                    let mut fresh = managed_service(&name, def, !deselected, false);
                    if off {
                        fresh.status.state = ServiceState::Disabled;
                    }
                    self.services.insert(name.clone(), fresh);
                    if !off {
                        self.start_service(&name).await;
                    }
                    report.restarted.push(name);
                }
            }
        }

        let mut added: Vec<String> = new
            .services
            .iter()
            .filter(|(n, d)| d.is_enabled() && !self.services.contains_key(*n))
            .map(|(n, _)| n.clone())
            .collect();
        added.sort();
        for name in &added {
            self.services.insert(
                name.clone(),
                managed_service(name, &new.services[name], true, false),
            );
        }

        // Dependency order of the new file; ad-hoc services keep their place at the end.
        let mut order: Vec<String> = resolve_order(new)
            .into_iter()
            .filter(|n| self.services.contains_key(n))
            .collect();
        let rest: Vec<String> = self
            .order
            .iter()
            .filter(|n| !order.contains(n))
            .cloned()
            .collect();
        order.extend(rest);
        self.order = order;
        super::graph::mark_awaited_oneshots(&mut self.services, new);

        // New services wait for their dependencies like at boot.
        for name in &added {
            if self.services[name].autostart {
                self.queue_start(name);
            }
        }
        if !added.is_empty() {
            self.schedule().await;
        }
        report.added = added;

        self.actions = new.actions.clone();
        self.config_mobile = new.mobile.clone();
        self.file_env = crate::runtime::envfile::load_env_files(&self.root_dir, &new.env_files);

        for (what, changed) in [
            ("agents", old.agents != new.agents),
            (
                "infra",
                format!("{:?}", old.infra) != format!("{:?}", new.infra),
            ),
            (
                "tunnel",
                format!("{:?}", old.tunnel) != format!("{:?}", new.tunnel),
            ),
        ] {
            if changed {
                report.needs_restart.push(what.to_string());
            }
        }

        self.addresses = super::graph::addresses_of(new);
        self.auto_ports = new.auto_ports.clone();
        self.sync_pid_file();
        self.write_status_file();
        let _ = self.event_tx.send(super::ManagerEvent::StatusChanged);
        report
    }
}
