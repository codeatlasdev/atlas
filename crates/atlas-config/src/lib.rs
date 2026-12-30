//! `atlas.yaml`: its types, loading, validation, migration and JSON Schema. No runtime, no UI: what reads the config
//! (the deploy CLI, the runtime, the desktop) depends on this crate only.

pub mod adhoc;
mod affected;
mod agents;
mod land;
mod loader;
pub mod migrate;
mod project;
pub mod refs;
mod selection;
mod size;
mod validate;
mod worktree_setup;

pub use affected::{AffectedCheck, AffectedConfig, AffectedRule, AnsweredCheck, answered_checks};
pub use agents::{AgentsPolicy, Mode as AgentMode, POLICY_TOOLS, SHARE as SHARE_POLICY, Verdict};
pub use land::{LandConfig, LandHow};
pub use loader::{
    ConfigSource, PORT_OFFSET_ENV, affected_of, apply_port_offset, detected_notice,
    detected_notice_in, find_root, land_of, load, load_checked, load_or_detect, load_or_detect_in,
};
pub use project::{
    ActionConfig, AndroidConfig, Autostart, Condition, DEFAULT_START_TIMEOUT_SECS, DependsOn,
    DeployConfig, DeployHooks, DeployKind, DeployService, DeployTarget, HostMode, InfraConfig,
    IosConfig, MobileConfig, OnMemoryMax, OnUnhealthy, PreCommandWhen, ProjectConfig, ReadyProbe,
    RestartPolicy, ServiceDef, SessionPlatform, TunnelConfig, grouped_actions,
};
pub use selection::{Selection, SelectionRequest, resolve as resolve_selection};
pub use size::parse_size;
pub use validate::{
    BUILTIN_KEYS, ConfigError, affected_check_problems, json_schema, land_problems, render_errors,
    render_errors_in, warnings,
};

#[cfg(test)]
mod tests;
