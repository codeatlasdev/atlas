use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use atlas_i18n::t_in;
use schemars::JsonSchema;
use serde::Deserialize;

use super::project::{
    ActionConfig, AndroidConfig, InfraConfig, IosConfig, PreCommandWhen, ProjectConfig, ServiceDef,
    TunnelConfig,
};
use super::validate;

pub(crate) const CONFIG_FILE: &str = "atlas.yaml";
const LOCAL_CONFIG_FILE: &str = "atlas.local.yaml";

pub fn load(root_dir: &Path) -> anyhow::Result<ProjectConfig> {
    load_in(root_dir, atlas_i18n::lang())
}

fn load_in(root_dir: &Path, tag: &str) -> anyhow::Result<ProjectConfig> {
    let (config, errors) = load_checked_in(root_dir, tag)?;
    if !errors.is_empty() {
        bail!("{}", validate::render_errors_in(tag, &errors, CONFIG_FILE));
    }
    Ok(config)
}

/// The one line printed whenever a run uses a detected config: what was found, how to keep it.
pub fn detected_notice(config: &ProjectConfig) -> String {
    detected_notice_in(config, atlas_i18n::lang())
}

/// [`detected_notice`] in `tag`: `--ci` prints it in English whatever the display language, because pipelines and
/// agents read that output.
pub fn detected_notice_in(config: &ProjectConfig, tag: &str) -> String {
    if config.services.is_empty() {
        atlas_i18n::t_in!(tag, "tui_runtime_config_detected_none")
    } else {
        let mut names: Vec<&str> = config.services.keys().map(String::as_str).collect();
        names.sort_unstable();
        atlas_i18n::t_in!(tag, "tui_runtime_config_detected", names = names.join(", "))
    }
}

/// Where a loaded config came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// The `atlas.yaml` at this path.
    File(PathBuf),
    /// No `atlas.yaml`: built in memory by `atlas_core::domain::project::initial_config`
    /// (nothing is written; `atlas init` saves it).
    Detected,
}

/// Like [`load`], but a folder without `atlas.yaml` gets the config atlas would write for it
/// (`initial_config`), parsed in memory. A folder where nothing is detected loads with no
/// services: the caller says so and the user can still add ad-hoc ones (`atlas -- <cmd>`).
/// Failures are worded in the display language.
pub fn load_or_detect(root_dir: &Path) -> anyhow::Result<(ProjectConfig, ConfigSource)> {
    load_or_detect_in(root_dir, atlas_i18n::lang())
}

/// [`load_or_detect`] with the failures worded in `tag`. What a program reads (`atlas dev --ci`, MCP, the
/// hostd) passes `atlas_core::lang::DEFAULT`: the error text of a config is never translated for a machine.
pub fn load_or_detect_in(
    root_dir: &Path,
    tag: &str,
) -> anyhow::Result<(ProjectConfig, ConfigSource)> {
    let path = root_dir.join(CONFIG_FILE);
    if path.is_file() {
        return Ok((load_in(root_dir, tag)?, ConfigSource::File(path)));
    }
    let (yaml, _) = atlas_core::domain::project::initial_config(root_dir);
    let (config, errors) = parse_checked(root_dir, &yaml, CONFIG_FILE, tag)?;
    if !errors.is_empty() {
        bail!(
            "{}\n{}",
            t_in!(
                tag,
                "tui_runtime_config_detected_errors",
                path = root_dir.display().to_string()
            ),
            validate::render_errors_in(tag, &errors, CONFIG_FILE)
        );
    }
    Ok((config, ConfigSource::Detected))
}

/// Parse atlas.yaml (+ atlas.local.yaml) and run every validation pass.
/// Hard failures (missing/unreadable file, malformed YAML, wrong types) are
/// `Err`; semantic problems (unknown keys, bad dependencies, duplicate ports…)
/// come back as the error list so `atlas config check` can print all of them.
pub fn load_checked(
    root_dir: &Path,
) -> anyhow::Result<(ProjectConfig, Vec<validate::ConfigError>)> {
    load_checked_in(root_dir, atlas_i18n::lang())
}

fn load_checked_in(
    root_dir: &Path,
    tag: &str,
) -> anyhow::Result<(ProjectConfig, Vec<validate::ConfigError>)> {
    let config_path = root_dir.join(CONFIG_FILE);
    if !config_path.exists() {
        bail!(
            "{}",
            t_in!(
                tag,
                "tui_runtime_config_missing",
                dir = root_dir.display().to_string()
            )
        );
    }
    let base_content = std::fs::read_to_string(&config_path)
        .with_context(|| t_in!(tag, "tui_runtime_config_read_failed", file = CONFIG_FILE))?;
    parse_checked(root_dir, &base_content, CONFIG_FILE, tag)
}

/// The shared body of [`load_checked`] and [`load_or_detect`]: `base_content` is the project
/// YAML (a file's text or the detected one); `atlas.local.yaml` still layers on top. `tag` words
/// the hard failures.
fn parse_checked(
    root_dir: &Path,
    base_content: &str,
    base_name: &str,
    tag: &str,
) -> anyhow::Result<(ProjectConfig, Vec<validate::ConfigError>)> {
    let mut errors = Vec::new();

    let base_value: serde_norway::Value = serde_norway::from_str(base_content)
        .with_context(|| t_in!(tag, "tui_runtime_config_parse_failed", file = CONFIG_FILE))?;
    errors.extend(validate::unknown_keys(
        &base_value,
        validate::Target::Project,
        base_name,
    ));
    // `atlas.local.yaml` first: its service blocks merge into the project YAML before it is read, so a machine can
    // override any field of a service (`env:` per variable), with the same types and checks as `atlas.yaml`.
    let mut base_value = base_value;
    let local_path = root_dir.join(LOCAL_CONFIG_FILE);
    let mut local = None;
    if local_path.exists() {
        let local_content = std::fs::read_to_string(&local_path).with_context(|| {
            t_in!(
                tag,
                "tui_runtime_config_read_failed",
                file = LOCAL_CONFIG_FILE
            )
        })?;
        let local_value: serde_norway::Value = serde_norway::from_str(&local_content)
            .with_context(|| {
                t_in!(
                    tag,
                    "tui_runtime_config_parse_failed",
                    file = LOCAL_CONFIG_FILE
                )
            })?;
        errors.extend(validate::unknown_keys(
            &local_value,
            validate::Target::Local,
            LOCAL_CONFIG_FILE,
        ));
        merge_local_services(&mut base_value, &local_value);
        let parsed: LocalOverride = serde_norway::from_value(local_value)
            .map_err(|e| anyhow::anyhow!("{LOCAL_CONFIG_FILE}: {e}"))?;
        local = Some(parsed);
    }
    let mut config: ProjectConfig =
        serde_norway::from_value(base_value).map_err(|e| anyhow::anyhow!("{base_name}: {e}"))?;
    if let Some(local) = local {
        merge_local(&mut config, local);
    }
    lease_auto_ports(&mut config, root_dir, tag)?;

    apply_defaults(&mut config);
    config.worktree_label = atlas_core::address::worktree_label(root_dir);
    errors.extend(validate::semantic(&config));
    // The variable wins; without it (an agent's shell in an Atlas worktree) the registry says what this checkout got.
    let offset = std::env::var(PORT_OFFSET_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or_else(|| {
            atlas_core::hygiene::port_offset_in(&atlas_core::paths::atlas_home(), root_dir)
        });
    if offset > 0 {
        apply_port_offset(&mut config, offset);
    }
    expand_url_references(&mut config);
    Ok((config, errors))
}

/// The `affected:` block of an `atlas.yaml` text and nothing else: no `atlas.local.yaml` (it cannot set `affected`),
/// no detection, no path. For a caller that read the text itself, because the folder is not its own to open
/// (a crewmate's checkout on a crew server).
pub fn affected_of(yaml: &str) -> anyhow::Result<Option<super::AffectedConfig>> {
    #[derive(Deserialize)]
    struct Only {
        affected: Option<super::AffectedConfig>,
    }
    serde_norway::from_str::<Only>(yaml)
        .map(|o| o.affected)
        .map_err(|e| anyhow::anyhow!("{CONFIG_FILE}: {e}"))
}

/// The `land:` block of an `atlas.yaml` text and nothing else, as [`affected_of`] reads `affected:`.
pub fn land_of(yaml: &str) -> anyhow::Result<super::LandConfig> {
    #[derive(Deserialize)]
    struct Only {
        #[serde(default)]
        land: Option<super::LandConfig>,
    }
    serde_norway::from_str::<Option<Only>>(yaml)
        .map(|o| o.and_then(|o| o.land).unwrap_or_default())
        .map_err(|e| anyhow::anyhow!("{CONFIG_FILE}: {e}"))
}

/// Env var set by Atlas Desktop for a worktree's stack (`100`, `200`, …).
pub const PORT_OFFSET_ENV: &str = "ATLAS_PORT_OFFSET";

/// Shift every port by `n`: service ports, tunnel local port, `env` values equal
/// to some service's original port, and `:<port>` in `open_url`/`health`.
pub fn apply_port_offset(config: &mut ProjectConfig, n: u16) {
    // Once: a load already shifted a registered worktree, and the desktop applies the same entry's offset.
    if config.port_offset > 0 {
        return;
    }
    let auto_ports = config.auto_ports.clone();
    let ports: Vec<u16> = config
        .services
        .iter()
        .filter(|(name, _)| !auto_ports.contains(*name))
        .filter_map(|(_, s)| s.port)
        .collect();
    let shift = |p: u16| p.saturating_add(n);
    for (name, svc) in config.services.iter_mut() {
        if !auto_ports.contains(name) {
            svc.port = svc.port.map(shift);
        }
        for v in svc.env.values_mut() {
            if let Ok(p) = v.trim().parse::<u16>()
                && ports.contains(&p)
            {
                *v = shift(p).to_string();
            }
        }
        for url in [svc.open_url.as_mut(), svc.health.as_mut()]
            .into_iter()
            .flatten()
        {
            for p in &ports {
                let from = format!(":{p}");
                if let Some(i) = url.find(&from) {
                    let end = i + from.len();
                    if !url[end..].starts_with(|c: char| c.is_ascii_digit()) {
                        url.replace_range(i..end, &format!(":{}", shift(*p)));
                        break;
                    }
                }
            }
        }
    }
    if let Some(t) = config.tunnel.as_mut() {
        t.local_port = shift(t.local_port);
    }
    config.port_offset = n;
}

/// `${api.port}` and friends in `health:` and `open_url:`, filled once the ports are final: with `port: auto` a
/// reference is the only way to name one.
fn expand_url_references(config: &mut ProjectConfig) {
    let addresses = config.addresses();
    for (name, svc) in config.services.iter_mut() {
        for url in [svc.health.as_mut(), svc.open_url.as_mut()]
            .into_iter()
            .flatten()
        {
            *url = super::refs::expand(url, Some(name), &addresses);
        }
    }
}

/// Replace every `port: auto` with the port this checkout holds for that service in the machine-wide table
/// (`atlas_core::ports`), leasing one the first time. Done at load, so the runner, the TUI, MCP and `atlas config
/// check` all see the same number.
fn lease_auto_ports(config: &mut ProjectConfig, root_dir: &Path, tag: &str) -> anyhow::Result<()> {
    let mut leases = None;
    for (name, svc) in config.services.iter_mut() {
        if svc.port != Some(super::project::AUTO_PORT) {
            continue;
        }
        let leases = leases.get_or_insert_with(atlas_core::ports::Leases::machine);
        let port = leases
            .port(root_dir, name, atlas_core::ports::listening)
            .with_context(|| {
                t_in!(
                    tag,
                    "tui_runtime_config_port_lease_failed",
                    service = name.as_str()
                )
            })?;
        svc.port = Some(port);
        config.auto_ports.insert(name.clone());
    }
    Ok(())
}

pub fn find_root(start: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        if current.join(CONFIG_FILE).exists() {
            return Some(current);
        }
        if !current.pop() {
            return None;
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub(super) struct LocalOverride {
    name: Option<String>,
    tunnel: Option<LocalTunnelOverride>,
    /// Any field of a service already in atlas.yaml (merged as YAML before it is read: [`merge_local_services`]);
    /// typed here so a wrong type or an unknown field is reported against atlas.local.yaml.
    #[allow(
        dead_code,
        reason = "parsed only to type-check atlas.local.yaml's service blocks; the merge reads the YAML"
    )]
    services: Option<std::collections::HashMap<String, ServiceDef>>,
    infra: Option<InfraConfig>,
    pre_command: Option<String>,
    pre_command_when: Option<PreCommandWhen>,
    actions: Option<Vec<ActionConfig>>,
    mobile: Option<LocalMobileOverride>,
    profiles: Option<std::collections::BTreeMap<String, Vec<String>>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
struct LocalMobileOverride {
    ios: Option<IosConfig>,
    android: Option<AndroidConfig>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
struct LocalTunnelOverride {
    enabled: Option<bool>,
    local_port: Option<u16>,
    remote_host: Option<String>,
    remote_port: Option<u16>,
    ssh_host: Option<String>,
    keepalive_interval: Option<u16>,
    keepalive_max: Option<u8>,
    reconnect_cooldown: Option<u16>,
}

fn merge_local(config: &mut ProjectConfig, local: LocalOverride) {
    if let Some(name) = local.name {
        config.name = name;
    }

    if let Some(tunnel_override) = local.tunnel
        && let Some(tunnel) = &mut config.tunnel
    {
        merge_tunnel(tunnel, tunnel_override);
    }

    if let Some(infra) = local.infra {
        config.infra = Some(infra);
    }

    // pre_command: empty string disables it, non-empty overrides, None keeps base
    match &local.pre_command {
        Some(s) if s.is_empty() => config.pre_command = None,
        Some(s) => config.pre_command = Some(s.clone()),
        None => {}
    }
    if let Some(when) = local.pre_command_when {
        config.pre_command_when = Some(when);
    }

    // actions: merge by key — new keys appended, matching keys overridden
    if let Some(overrides) = local.actions {
        for action in overrides {
            if let Some(existing) = config.actions.iter_mut().find(|a| a.key == action.key) {
                *existing = action;
            } else {
                config.actions.push(action);
            }
        }
    }

    // profiles: merge by name — same name replaces the list, new name is added
    if let Some(profiles) = local.profiles {
        config.profiles.extend(profiles);
    }

    // mobile: merge ios/android sections from atlas.local.yaml
    if let Some(mobile) = local.mobile {
        if let Some(ios) = mobile.ios {
            config.mobile.ios = Some(ios);
        }
        if let Some(android) = mobile.android {
            config.mobile.android = Some(android);
        }
    }
}

fn merge_tunnel(tunnel: &mut TunnelConfig, o: LocalTunnelOverride) {
    if let Some(v) = o.enabled {
        tunnel.enabled = Some(v);
    }
    if let Some(v) = o.local_port {
        tunnel.local_port = v;
    }
    if let Some(v) = o.remote_host {
        tunnel.remote_host = v;
    }
    if let Some(v) = o.remote_port {
        tunnel.remote_port = v;
    }
    if let Some(v) = o.ssh_host {
        tunnel.ssh_host = v;
    }
    if let Some(v) = o.keepalive_interval {
        tunnel.keepalive_interval = v;
    }
    if let Some(v) = o.keepalive_max {
        tunnel.keepalive_max = v;
    }
    if let Some(v) = o.reconnect_cooldown {
        tunnel.reconnect_cooldown = v;
    }
}

/// Merge `atlas.local.yaml`'s `services:` into the project YAML: for a service atlas.yaml has, each key replaces the
/// project's, except `env:`, which merges per variable. A service atlas.yaml does not have is ignored (a local file
/// cannot add services; ad-hoc ones are `atlas -- <cmd>`).
fn merge_local_services(base: &mut serde_norway::Value, local: &serde_norway::Value) {
    use serde_norway::Value;
    let (Some(Value::Mapping(local_services)), Some(Value::Mapping(base_services))) =
        (local.get("services"), base.get_mut("services"))
    else {
        return;
    };
    for (name, over) in local_services {
        let (Some(Value::Mapping(svc)), Value::Mapping(over)) = (base_services.get_mut(name), over)
        else {
            continue;
        };
        for (key, value) in over {
            match (key.as_str(), svc.get_mut(key), value) {
                (Some("env"), Some(Value::Mapping(env)), Value::Mapping(more)) => {
                    for (k, v) in more {
                        env.insert(k.clone(), v.clone());
                    }
                }
                _ => {
                    svc.insert(key.clone(), value.clone());
                }
            }
        }
    }
}

fn apply_defaults(config: &mut ProjectConfig) {
    if let Some(ref mut tunnel) = config.tunnel {
        if tunnel.keepalive_interval == 0 {
            tunnel.keepalive_interval = 15;
        }
        if tunnel.keepalive_max == 0 {
            tunnel.keepalive_max = 3;
        }
        if tunnel.reconnect_cooldown == 0 {
            tunnel.reconnect_cooldown = 30;
        }
    }
}
