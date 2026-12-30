use std::collections::{BTreeMap, HashMap};

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};

/// `port: auto` parses as this (the OS's own "pick a port for me"); the loader replaces it with the port leased to
/// the checkout (`atlas_core::ports`), so nothing after the loader sees it.
pub const AUTO_PORT: u16 = 0;

/// `port:` is a number or `auto`.
pub(crate) fn port_or_auto<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Option<u16>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a port number (1-65535) or `auto`")
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
            match u16::try_from(v) {
                Ok(p) if p != AUTO_PORT => Ok(Some(p)),
                _ => Err(E::invalid_value(serde::de::Unexpected::Unsigned(v), &self)),
            }
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
            match u64::try_from(v) {
                Ok(u) => self.visit_u64(u),
                Err(_) => Err(E::invalid_value(serde::de::Unexpected::Signed(v), &self)),
            }
        }
        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
            if v == "auto" {
                Ok(Some(AUTO_PORT))
            } else {
                Err(E::invalid_value(serde::de::Unexpected::Str(v), &self))
            }
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(V)
        }
    }
    d.deserialize_option(V)
}

/// The schema of `port:` (a number or `auto`), for `atlas config schema`.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(
    dead_code,
    reason = "only read by schemars through `with`; never built"
)]
pub(crate) enum PortSchema {
    Number(#[schemars(range(min = 1, max = 65535))] u16),
    Auto(AutoWord),
}

#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
#[allow(
    dead_code,
    reason = "only read by schemars through `with`; never built"
)]
pub(crate) enum AutoWord {
    Auto,
}

/// `autostart:` of a service: `true` (the default), `false`, or `on_request`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Autostart {
    /// Started with the run.
    Yes,
    /// Only by hand: the service menu, the command palette, `atlas_start_service`.
    No,
    /// Not started with the run: the first request to its name through the local proxy starts it, and the request
    /// waits for it (#877).
    OnRequest,
}

impl<'de> Deserialize<'de> for Autostart {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = Autostart;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("true, false or `on_request`")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(if v { Autostart::Yes } else { Autostart::No })
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                if v == "on_request" {
                    Ok(Autostart::OnRequest)
                } else {
                    Err(E::invalid_value(serde::de::Unexpected::Str(v), &self))
                }
            }
        }
        d.deserialize_any(V)
    }
}

/// The schema of `autostart:` (a boolean or `on_request`), for `atlas config schema`.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(
    dead_code,
    reason = "only read by schemars through `with`; never built"
)]
pub(crate) enum AutostartSchema {
    Bool(bool),
    Word(OnRequestWord),
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(
    dead_code,
    reason = "only read by schemars through `with`; never built"
)]
pub(crate) enum OnRequestWord {
    OnRequest,
}

/// Platform hint for session actions — drives the device picker in the TUI.
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionPlatform {
    Ios,
    Android,
}

/// How the mobile dev server exposes itself to the device.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum HostMode {
    /// LAN address for a physical device, loopback for a simulator/emulator.
    #[default]
    Auto,
    /// Always advertise the machine's LAN IPv4.
    Lan,
    /// Always advertise `127.0.0.1`.
    Simulator,
}

/// When the `pre_command` (dependency install) runs.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PreCommandWhen {
    /// Every start (default when `pre_command` is set).
    Always,
    /// Only when `node_modules` is missing or a lockfile is newer than it.
    Lockfile,
}

/// Actions in display order for the help overlay and command palette:
/// ungrouped first (config order), then each `group` in order of first
/// appearance, members in config order. An empty group string counts as
/// ungrouped.
pub fn grouped_actions(actions: &[ActionConfig]) -> Vec<(Option<&str>, Vec<&ActionConfig>)> {
    fn group_of(a: &ActionConfig) -> Option<&str> {
        a.group.as_deref().filter(|g| !g.is_empty())
    }
    let mut out: Vec<(Option<&str>, Vec<&ActionConfig>)> = vec![(None, Vec::new())];
    for a in actions {
        match group_of(a) {
            None => out[0].1.push(a),
            Some(g) => match out.iter_mut().find(|(k, _)| *k == Some(g)) {
                Some((_, v)) => v.push(a),
                None => out.push((Some(g), vec![a])),
            },
        }
    }
    out.retain(|(_, v)| !v.is_empty());
    out
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ActionConfig {
    pub key: char,
    pub label: String,
    pub command: String,
    #[serde(default)]
    pub pause_services: Vec<String>,
    #[serde(default)]
    pub open_tunnel: bool,
    /// When true, opens a dedicated log tab with stdout/stderr streamed in real time.
    #[serde(default)]
    pub session: bool,
    /// Key→stdin string mapping for interactive sessions.
    #[serde(default)]
    pub input_map: HashMap<String, String>,
    /// Platform hint — when set, atlas shows a device picker before spawning and
    /// injects mobile config (team ID, bundle ID) from atlas.local.yaml automatically.
    pub platform: Option<SessionPlatform>,
    /// Pin to a specific simulator name or ADB device serial.
    /// When set, skips the interactive device picker.
    /// Example: `device_id: "iPhone 16 Pro"` or `device_id: "emulator-5554"`
    pub device_id: Option<String>,
    /// Host the dev server advertises to the device, exported to the session as
    /// `TAURI_DEV_HOST` and `ATLAS_DEV_HOST` (never overriding a user-set value).
    /// `auto` (default): physical device → LAN IPv4, simulator/emulator → `127.0.0.1`.
    /// `lan`: always the LAN IPv4. `simulator`: always `127.0.0.1`.
    #[serde(default)]
    pub host_mode: HostMode,
    /// Groups actions: help (`?`) and the command palette list ungrouped
    /// actions first, then each group in order of first appearance.
    /// Example: `group: "iOS"` or `group: "Android"`
    pub group: Option<String>,
    /// When set, triggering this action first shows a confirmation modal with
    /// this text (title = action label). Enter/`y` runs it, Esc/`n` cancels.
    /// Example: `confirm: "This wipes the local database. Continue?"`
    pub confirm: Option<String>,
    /// Route the command through the machine-wide heavy-job queue (`atlas run --heavy`): at most N
    /// heavy jobs run at once on this machine (default `min(cores / 2, GB of memory / 8)`), first come first served.
    /// Use it for actions that build, run test suites or benches.
    #[serde(default)]
    pub heavy: bool,
    /// Cache the action's result machine-wide (`atlas run --cache`): an identical run (same command,
    /// same bytes in `inputs`, same `env` values and `tools` versions) restores `outputs`, replays
    /// the log and runs nothing. Only a successful run is stored.
    pub cache: Option<ActionCache>,
}

/// The `cache:` block of an action: what its result depends on and what it produces.
#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct ActionCache {
    /// Globs of the files the command reads, relative to the project root (`.gitignore` respected;
    /// uncommitted edits count). Omit: every file git would not ignore.
    #[serde(default)]
    pub inputs: Vec<String>,
    /// Files or folders inside the project the command produces: stored on a miss, restored on a hit.
    #[serde(default)]
    pub outputs: Vec<String>,
    /// Names of environment variables the command reads; their values are part of the key.
    #[serde(default)]
    pub env: Vec<String>,
    /// Programs whose `--version` is part of the key (a toolchain upgrade misses).
    #[serde(default)]
    pub tools: Vec<String>,
}

impl ActionConfig {
    /// The command to spawn: `command`, through the task cache when there is a `cache:` block, and
    /// through the heavy-job queue when `heavy: true`.
    pub fn spawn_command(&self) -> std::borrow::Cow<'_, str> {
        if let Some(c) = &self.cache {
            atlas_core::taskcache::wrap::cached(
                &self.label,
                &self.command,
                self.heavy,
                atlas_core::taskcache::wrap::Declared {
                    inputs: &c.inputs,
                    outputs: &c.outputs,
                    env: &c.env,
                    tools: &c.tools,
                },
            )
            .into()
        } else if self.heavy {
            atlas_core::heavy::queued(&self.label, &self.command).into()
        } else {
            (&self.command).into()
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct MobileConfig {
    pub ios: Option<IosConfig>,
    pub android: Option<AndroidConfig>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct IosConfig {
    /// Apple Developer Team ID (e.g. A6FCTW4KP6). Set in atlas.local.yaml — never commit.
    pub team_id: Option<String>,
    /// Override bundle identifier. Defaults to the one in tauri.conf.json.
    pub bundle_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct AndroidConfig {
    /// Path to keystore file for signing. Defaults to ~/.android/debug.keystore.
    pub keystore: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ProjectConfig {
    pub name: String,
    pub tunnel: Option<TunnelConfig>,
    pub services: HashMap<String, ServiceDef>,
    /// The service that gets the project's bare hostname (`shop.localhost`); every other service is
    /// `<service>.shop.localhost`. Absent: the only service with a `port`, when there is exactly one.
    #[serde(default)]
    pub primary: Option<String>,
    /// HTTP backends Atlas does not run but should name (#881): `mailpit: 8025` makes `mailpit.shop.localhost`, a
    /// `${mailpit.url}` reference and `ATLAS_URL_MAILPIT`, like a service with that port. A compose container, a
    /// tool someone starts by hand, a Docker Desktop app.
    #[serde(default)]
    pub routes: BTreeMap<String, u16>,
    /// `false` keeps this project off the local proxy: no names are published and URLs stay
    /// `http://localhost:<port>`. Default: on (`ATLAS_PROXY=0` turns it off for one run).
    pub proxy: Option<bool>,
    pub infra: Option<InfraConfig>,
    #[serde(default)]
    pub pre_command: Option<String>,
    /// `always` (default with an explicit `pre_command`) re-runs it on every
    /// start; `lockfile` only when `node_modules` is missing/stale. The
    /// auto-detected installer (no `pre_command`) always uses `lockfile`.
    #[serde(default)]
    pub pre_command_when: Option<PreCommandWhen>,
    #[serde(default)]
    pub actions: Vec<ActionConfig>,
    /// Mobile-specific config — lives in atlas.local.yaml, never committed.
    #[serde(default)]
    pub mobile: MobileConfig,
    /// Dotenv-style files (paths relative to the project root) loaded in order
    /// (later wins) and injected into every spawned service/action. Missing
    /// files are skipped silently. Precedence for child env, lowest→highest:
    /// inherited env < env_files < per-service `env:` < atlas-injected vars.
    #[serde(default)]
    pub env_files: Vec<String>,
    /// Named service groups for `atlas dev --profile NAME` (repeatable, union):
    /// `profiles: { backend: [server, worker], front: [web] }`. Selecting
    /// services pulls in their transitive `depends_on` too.
    #[serde(default)]
    pub profiles: BTreeMap<String, Vec<String>>,
    /// Release engine for `atlas deploy` (not overridable from atlas.local.yaml).
    #[serde(default)]
    pub deploy: Option<DeployConfig>,
    /// Atlas Desktop worktrees: setup/teardown hooks and files shared with the main checkout.
    #[serde(default)]
    pub worktree: Option<WorktreeConfig>,
    /// What AI agents may do through MCP control tools (restart/stop/start service, run
    /// action). Absent = everything allowed. `agents: { control: deny }` makes them read-only.
    /// Project-level only: `atlas.local.yaml` cannot loosen it.
    #[serde(default)]
    pub agents: super::agents::AgentsPolicy,
    /// What a change affects, for the MCP tool `atlas_affected`: a plugin `command` or declared
    /// `rules`. Absent: the actions whose `cache.inputs` match the changed files.
    #[serde(default)]
    pub affected: Option<super::affected::AffectedConfig>,
    /// How `atlas work land` ends a proven change: leave it ready (default), push it or merge it.
    #[serde(default)]
    pub land: Option<super::land::LandConfig>,
    /// Added to every port by `ATLAS_PORT_OFFSET` (parallel worktrees); 0 = none.
    #[serde(skip)]
    #[schemars(skip)]
    pub port_offset: u16,
    /// The checkout's worktree label (`atlas_core::address::worktree_label`), set by the loader; it goes into
    /// every hostname (`api.shop--coral.localhost`). `None` in a main checkout.
    #[serde(skip)]
    #[schemars(skip)]
    pub worktree_label: Option<String>,
    /// Services written `port: auto`: their port came from the machine-wide lease, so `ATLAS_PORT_OFFSET` leaves it
    /// alone (another worktree already gets another lease).
    #[serde(skip)]
    #[schemars(skip)]
    pub auto_ports: std::collections::BTreeSet<String>,
    /// The proxy that serves this checkout's names, set by the run that published them (`runtime::proxy`), or by a
    /// reader that found them live (`runtime::proxy::adopt`). `None`: URLs point at the ports. Never set by the
    /// loader: a proxy that runs for another project serves none of this one's names.
    #[serde(skip)]
    #[schemars(skip)]
    pub proxy_state: Option<atlas_core::proxy::State>,
}

impl ProjectConfig {
    /// `primary`, or the only service with a port when there is exactly one.
    pub fn primary_service(&self) -> Option<&str> {
        if let Some(p) = &self.primary {
            return Some(p);
        }
        let mut with_port = self.services.iter().filter(|(_, s)| s.port.is_some());
        match (with_port.next(), with_port.next()) {
            (Some((name, _)), None) => Some(name),
            _ => None,
        }
    }

    /// How this checkout names its services (#870).
    pub fn address_scope(&self) -> atlas_core::address::Scope {
        atlas_core::address::Scope::new(
            &self.name,
            self.worktree_label.as_deref(),
            self.primary_service(),
            self.services
                .iter()
                .map(|(name, def)| (name.as_str(), def.host.as_deref()))
                .chain(self.routes.keys().map(|name| (name.as_str(), None))),
        )
        .via_proxy(self.proxy_state.clone())
    }

    /// Whether this project uses the local proxy: not `proxy: false` and not `ATLAS_PROXY=0`.
    pub fn proxy_enabled(&self) -> bool {
        self.proxy != Some(false) && std::env::var("ATLAS_PROXY").map_or(true, |v| v.trim() != "0")
    }

    /// `service`'s hostname, port and URL; the one place every surface gets them. A `routes:` entry answers too.
    /// `None` for an unknown name.
    pub fn address(&self, service: &str) -> Option<atlas_core::address::ServiceAddress> {
        let port = match self.services.get(service) {
            Some(def) => def.port,
            None => Some(*self.routes.get(service)?),
        };
        Some(self.address_scope().address(service, port))
    }

    /// Where every service and `routes:` entry answers, by name.
    pub fn addresses(&self) -> HashMap<String, atlas_core::address::ServiceAddress> {
        let scope = self.address_scope();
        self.services
            .iter()
            .map(|(name, def)| (name.clone(), scope.address(name, def.port)))
            .chain(
                self.routes
                    .iter()
                    .map(|(name, port)| (name.clone(), scope.address(name, Some(*port)))),
            )
            .collect()
    }

    /// Every name with an address, services and `routes:` together, sorted: what `atlas url` accepts.
    pub fn addressable(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .services
            .keys()
            .chain(self.routes.keys())
            .cloned()
            .collect();
        names.sort();
        names
    }
}

/// `worktree:` — used by Atlas Desktop when it creates/deletes a git worktree.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WorktreeConfig {
    /// Run (`sh -c`, cwd = new worktree) after creation. Env: ATLAS_ROOT_PATH,
    /// ATLAS_WORKTREE_PATH, ATLAS_WORKSPACE_NAME, ATLAS_PORT_OFFSET. A `{{action: <label or
    /// key>}}` step is replaced by that action's command, through the task cache when the action
    /// has a `cache:` block: a worktree with the same input bytes restores the outputs instead
    /// of rebuilding. Quote the value in YAML (`: ` starts a mapping in a plain scalar).
    pub setup: Option<String>,
    /// Run before the worktree is deleted.
    pub archive: Option<String>,
    /// Gitignored paths (relative) taken from the main checkout: directories are
    /// symlinked, files copied (e.g. `.env`, `node_modules`).
    #[serde(default)]
    pub shared: Vec<String>,
    /// Heavy gitignored directories (relative) cloned copy-on-write from the main checkout
    /// before `setup` runs, so `bun install` / `cargo build` only do the difference. Omitted:
    /// detected (`node_modules` with a `package.json`, `target` with a `Cargo.toml`); `[]`
    /// turns it off. A Python virtualenv is refused (not relocatable: it keeps running the main
    /// checkout's interpreter), so recreate it in `setup`. A file system that cannot clone is
    /// skipped, never copied in full.
    #[serde(default)]
    pub seed: Option<Vec<String>>,
    /// Point bun (`BUN_INSTALL_CACHE_DIR`) or pnpm (`store-dir`) at one machine-wide store under
    /// `~/.atlas/pkgstore` while `setup` runs, so every worktree installs by clone/hardlink from
    /// it instead of downloading again. Detected from `bun.lock`/`bun.lockb`/`pnpm-lock.yaml`;
    /// npm and yarn are left alone, and a store variable you already set wins. Default `true`;
    /// `false` turns it off.
    #[serde(default = "default_true")]
    pub package_store: bool,
    /// Seconds before `setup` is considered hung (default 600).
    #[serde(default = "default_setup_timeout")]
    pub setup_timeout: u64,
}

fn default_true() -> bool {
    true
}

/// The values an absent field gets from serde, so a project with no `worktree:` block behaves
/// like one with an empty block.
impl Default for WorktreeConfig {
    fn default() -> Self {
        Self {
            setup: None,
            archive: None,
            shared: Vec::new(),
            seed: None,
            package_store: true,
            setup_timeout: default_setup_timeout(),
        }
    }
}

fn default_setup_timeout() -> u64 {
    600
}

/// `deploy:` — build locally, ship an artifact, swap atomically on the host.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeployConfig {
    /// App name ([a-z0-9-]+). Defaults to the project `name`.
    pub app: Option<String>,
    /// Local build command (`sh -c`, cwd = project root).
    pub build: Option<String>,
    /// Run `build` through the machine-wide heavy-job queue (`atlas run --heavy`).
    #[serde(default)]
    pub build_heavy: bool,
    /// Root-relative paths to ship. Omitted: `git archive HEAD`.
    pub artifact: Option<Vec<String>>,
    pub targets: HashMap<String, DeployTarget>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeployTarget {
    /// ssh host/alias, or `local`.
    pub host: String,
    /// Absolute deploy dir. Default `/opt/<app>`.
    pub dir: Option<String>,
    /// Releases kept on the host (>= 2). Default 5.
    pub keep: Option<u32>,
    /// Release-relative path -> absolute shared path (symlinked into each release).
    pub link: Option<HashMap<String, String>>,
    /// Run in the new release before the swap.
    pub install: Option<String>,
    /// Run in the new release before the swap (expand-only migrations).
    pub migrate: Option<String>,
    pub hooks: Option<DeployHooks>,
    /// Absolute path touched every 30s while the deploy runs, removed at the end.
    pub pause_marker: Option<String>,
    /// Seconds per service to become healthy. Default 60.
    pub health_timeout: Option<u64>,
    /// Consecutive passing probes required. Default 3.
    pub health_passes: Option<u32>,
    /// Seconds a service must stay up without restarting. Default 15.
    pub soak: Option<u64>,
    /// Minimum free disk on the host, MB. Default 1024.
    pub min_free_mb: Option<u64>,
    /// Restarted strictly in order.
    pub services: Vec<DeployService>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct DeployHooks {
    pub pre_swap: Option<String>,
    pub post_swap: Option<String>,
    pub post_deploy: Option<String>,
    pub on_failure: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DeployKind {
    Systemd,
    Compose,
    Command,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeployService {
    pub name: String,
    pub kind: DeployKind,
    /// http(s) URL probed with curl on the host.
    pub health: Option<String>,
    /// Compose only; release-relative. Default `compose.yml`.
    pub compose_file: Option<String>,
    /// Command only (required).
    pub restart: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TunnelConfig {
    pub enabled: Option<bool>,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub ssh_host: String,
    #[serde(default = "default_keepalive_interval")]
    pub keepalive_interval: u16,
    #[serde(default = "default_keepalive_max")]
    pub keepalive_max: u8,
    #[serde(default = "default_reconnect_cooldown")]
    pub reconnect_cooldown: u16,
}

impl TunnelConfig {
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }
}

fn default_keepalive_interval() -> u16 {
    15
}

fn default_keepalive_max() -> u8 {
    3
}

fn default_reconnect_cooldown() -> u16 {
    30
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default, PartialEq, Eq)]
#[schemars(deny_unknown_fields)]
pub struct ServiceDef {
    pub command: Option<String>,
    /// Working directory for this service, relative to project root.
    /// Defaults to project root when absent.
    pub dir: Option<String>,
    /// The port the service listens on, injected as `PORT`. `auto`: Atlas leases this checkout a stable port of
    /// its own (20000-29999) the first time and keeps it, so worktrees never collide and nothing is picked by hand.
    #[serde(default, deserialize_with = "port_or_auto")]
    #[schemars(with = "Option<PortSchema>")]
    pub port: Option<u16>,
    /// Another variable that also carries the port, for servers that do not read `PORT` (`SERVER_PORT` for Laravel).
    pub port_env: Option<String>,
    /// http(s) URL used as the health probe instead of the port. Without it, a service with a web address (`open_url`
    /// on http(s), or `open_key`) is `running` only once its port answered a request: any status, or the server
    /// closing the connection (HTTPS, database, gRPC). One that accepts and stays silent stays `starting`.
    pub health: Option<String>,
    pub critical: Option<bool>,
    /// Services this one waits for. List form (`[db, redis]`) = wait until each
    /// is up (port/health Running, or simply spawned when it has no probe).
    /// Map form picks a condition per dependency:
    /// `{ db: healthy, migrate: completed_successfully, api: log_ready }`.
    pub depends_on: Option<DependsOn>,
    pub enabled: Option<bool>,
    /// Single key to open this service's URL in the browser (e.g. `open_key: w`).
    pub open_key: Option<char>,
    /// Extra environment variables injected only for this service.
    /// Use instead of hardcoding variable names in the TUI.
    /// Example: `env: { PDF_SERVICE_PORT: "3873" }`
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    /// `true`: no dedicated log tab, and its lines are left out of the All tab.
    /// Unset: a service with a command has a tab; one without (a container) gets
    /// a tab only once it has failed, to show why.
    #[serde(default)]
    pub hide_logs: Option<bool>,
    /// JSON lock file (path relative to project root) holding `{"pid": N}`.
    /// Before the service starts, a live process from a previous run that
    /// still owns the lock (and lives inside the project root) is terminated
    /// and the file removed. Example: `lock_file: apps/ai/.mastra/dev.lock`
    pub lock_file: Option<String>,
    /// URL opened by `open_key` instead of `http://localhost:<port>`.
    /// Example: `open_url: http://localhost:3001/api-reference`
    pub open_url: Option<String>,
    /// Replaces the service name in its hostname: `host: www` makes `www.shop.localhost`.
    pub host: Option<String>,
    /// Hard memory ceiling for the whole process tree (`512M`, `3G`). Over it for two samples in
    /// a row (~10s), Atlas acts per `on_memory_max`: `restart` (default: restart with an alert, 3
    /// times per run, then stop and mark failed) or `notify` (state `degraded` and an alert, the
    /// process is left running). A guard against dev servers that leak. Example: `max_memory: 4G`
    pub max_memory: Option<String>,
    /// Soft memory budget (`1.5GB`, `512M`). Over it for two samples in a row the service is
    /// `degraded` with the reason (`using 2.1 GB, over memory_warn 1.5 GB`); nothing is killed.
    /// Must be below `max_memory`. Example: `memory_warn: 1.5GB`
    pub memory_warn: Option<String>,
    /// What Atlas does when the tree stays over `max_memory`: `restart` (default) or `notify`.
    #[serde(default)]
    pub on_memory_max: OnMemoryMax,
    /// Hint shown under this service's critical-failure alert in the sidebar.
    /// Only relevant with `critical: true`.
    /// Example: `critical_help: "Run `bun run db:up` and retry"`
    pub critical_help: Option<String>,
    /// Restart policy when atlas-spawned child exits on its own:
    /// `no` (default), `on_failure` (non-zero exit / crash), `always`.
    #[serde(default)]
    pub restart: RestartPolicy,
    /// Max consecutive restarts before giving up (Failed). Default 5; `0` = unlimited.
    /// The counter resets after the service stays Running for 60s.
    pub max_restarts: Option<u32>,
    /// Regex matched against each stdout/stderr line. First match marks the
    /// service ready (for `log_ready` dependents, and as its own readiness
    /// signal instead of the port/health probe).
    pub ready_log: Option<String>,
    /// One-shot task (migration, seed): exiting 0 is success, not a failure.
    /// Dependents can wait with `completed_successfully`. Implied when a
    /// dependent uses that condition.
    #[serde(default)]
    pub oneshot: bool,
    /// Seconds a service may stay `starting` (port/health/`ready_log` not yet
    /// satisfied) before atlas warns; with `critical: true` the critical alert
    /// fires too. Default 60. The service is not killed.
    pub start_timeout: Option<u64>,
    /// `false` = not started at boot; start it from the service menu, command
    /// palette or MCP (`atlas_start_service`). `on_request` = not started at boot either, and the first request
    /// to its name through the local proxy starts it (the request waits for it). Default `true`.
    #[schemars(with = "Option<AutostartSchema>")]
    pub autostart: Option<Autostart>,
    /// With `autostart: on_request`: seconds without a request through the local proxy after which the service is
    /// stopped again; the next request starts it. Never while a running service depends on it.
    #[schemars(range(min = 1))]
    pub idle_stop: Option<u64>,
    /// Seconds one liveness probe (`health` URL or `port`) may take before it
    /// counts as a miss. Default 2.
    pub health_timeout: Option<u64>,
    /// Liveness misses in a row (child still alive) before a service that was
    /// healthy turns `unhealthy`. Default 3.
    pub failure_threshold: Option<u32>,
    /// Readiness probe, separate from liveness: while `health`/`port` answer but
    /// this fails, the service is `degraded` with the probe's error. Services
    /// without it behave as before.
    pub ready: Option<ReadyProbe>,
    /// What atlas does when the service turns `unhealthy`: `notify` (default:
    /// state, alert and captured log context) or `restart`.
    #[serde(default)]
    pub on_unhealthy: OnUnhealthy,
    /// The service runs on another machine: atlas runs no local copy and forwards the
    /// service's local `port` there over SSH, so it shows up (state, port probe, logs, restarts)
    /// like a local one. Needs `port`, excludes `command`. Example:
    /// `remote: { ssh: dev-box, port: 5432 }`.
    pub remote: Option<RemoteService>,
}

/// `remote:` of a service: where the real service listens.
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[schemars(deny_unknown_fields)]
pub struct RemoteService {
    /// SSH destination (a `~/.ssh/config` host or `user@host`). Key auth only: atlas never
    /// prompts (`BatchMode`).
    pub ssh: String,
    /// Port the service listens on, as seen from the SSH host.
    pub port: u16,
    /// Host the service listens on, as seen from the SSH host. Default `localhost`.
    pub host: Option<String>,
}

impl RemoteService {
    /// `ssh -N -L <local>:<host>:<port> <dest>` with the tunnel's options: never prompts,
    /// exits when the local port is taken, notices a dead link within ~45 s. `ssh` is the
    /// binary (`$ATLAS_SSH_BIN` in tests).
    pub fn forward_command(&self, ssh: &str, local_port: u16) -> String {
        let ssh = if ssh.contains(char::is_whitespace) {
            format!("\"{ssh}\"")
        } else {
            ssh.to_string()
        };
        let host = self.host.as_deref().unwrap_or("localhost");
        format!(
            "{ssh} -N -o ExitOnForwardFailure=yes -o BatchMode=yes -o ServerAliveInterval=15 \
             -o ServerAliveCountMax=3 -L {local_port}:{host}:{} {}",
            self.port, self.ssh
        )
    }
}

impl ServiceDef {
    /// What atlas runs for this service: its `command`, or for a `remote:` service the SSH
    /// forward of its `port` (resolved when the run starts, so a port offset applied after
    /// loading, as Atlas Desktop does per worktree, is the port forwarded).
    pub fn run_command(&self) -> Option<String> {
        if self.command.is_some() {
            return self.command.clone();
        }
        let (r, port) = (self.remote.as_ref()?, self.port?);
        Some(r.forward_command(&atlas_core::ssh::ssh_bin(), port))
    }

    /// The restart policy in effect: a `remote:` forward without an explicit one restarts
    /// always (a dropped SSH connection is the normal way a forward ends).
    pub fn restart_policy(&self) -> RestartPolicy {
        if self.remote.is_some() && self.restart == RestartPolicy::No {
            RestartPolicy::Always
        } else {
            self.restart
        }
    }
}

/// `ready:` — HTTP (`http` path or URL, expected `status`) or a `command`
/// (exit 0 = ready). Exactly one of `http` / `command`.
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[schemars(deny_unknown_fields)]
pub struct ReadyProbe {
    /// Path (`/ready`, resolved against the service `port` on 127.0.0.1) or a full
    /// `http(s)://` URL. Ready on `status` (default: any 2xx).
    pub http: Option<String>,
    /// Exact status code expected from `http`. Default: any 2xx.
    pub status: Option<u16>,
    /// Shell command run in the service `dir`; exit 0 = ready.
    pub command: Option<String>,
    /// Seconds one readiness probe may take. Default 5.
    pub timeout: Option<u64>,
}

/// What happens when a running service stops answering its liveness probe.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnUnhealthy {
    /// Show `unhealthy` with the captured context and raise an alert (default).
    #[default]
    Notify,
    /// Also restart the service (same budget and delays as `max_restarts`).
    Restart,
}

/// What happens when a service's process tree stays over `max_memory`.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnMemoryMax {
    /// Restart the service with an alert; after 3 restarts in a run, stop it and mark it failed
    /// (the behavior `max_memory` always had).
    #[default]
    Restart,
    /// Mark the service `degraded` and raise an alert; the process keeps running.
    Notify,
}

/// Default `start_timeout` in seconds.
pub const DEFAULT_START_TIMEOUT_SECS: u64 = 60;

/// Default liveness probe timeout in seconds.
pub const DEFAULT_HEALTH_TIMEOUT_SECS: u64 = 2;
/// Default liveness misses before `unhealthy`.
pub const DEFAULT_FAILURE_THRESHOLD: u32 = 3;
/// Default readiness probe timeout in seconds.
pub const DEFAULT_READY_TIMEOUT_SECS: u64 = 5;

impl ServiceDef {
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// Started at boot (default); `autostart: false` waits for a manual start.
    pub fn is_autostart(&self) -> bool {
        matches!(self.autostart, None | Some(Autostart::Yes))
    }

    /// `autostart: on_request`: the local proxy starts it on the first request to its name.
    pub fn starts_on_request(&self) -> bool {
        self.autostart == Some(Autostart::OnRequest)
    }

    /// Seconds a service may stay `starting` before the start-timeout warning.
    pub fn start_timeout_secs(&self) -> u64 {
        self.start_timeout.unwrap_or(DEFAULT_START_TIMEOUT_SECS)
    }

    /// True when atlas has nothing to probe: no port, health URL or `ready_log`.
    pub fn has_no_probe(&self) -> bool {
        self.port.is_none()
            && self.health.as_deref().is_none_or(str::is_empty)
            && self.ready_log.is_none()
    }

    /// Liveness probe timeout.
    pub fn health_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.health_timeout.unwrap_or(DEFAULT_HEALTH_TIMEOUT_SECS))
    }

    /// Consecutive liveness misses before `unhealthy` (at least 1).
    pub fn failure_threshold(&self) -> u32 {
        self.failure_threshold
            .unwrap_or(DEFAULT_FAILURE_THRESHOLD)
            .max(1)
    }

    /// `(dependency, condition)` pairs in declaration order (map form sorted by name).
    pub fn deps(&self) -> Vec<(String, Condition)> {
        self.depends_on
            .as_ref()
            .map(DependsOn::pairs)
            .unwrap_or_default()
    }
}

impl ReadyProbe {
    /// One probe may take this long.
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.timeout.unwrap_or(DEFAULT_READY_TIMEOUT_SECS))
    }
}

/// What a dependent waits for before it is spawned.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// Dependency process has been spawned.
    Started,
    /// Dependency is Running (port/health probe, or `ready_log`). Default for list form.
    #[default]
    Healthy,
    /// Dependency exited with status 0.
    CompletedSuccessfully,
    /// A line matching the dependency's `ready_log` appeared.
    LogReady,
}

impl Condition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Healthy => "healthy",
            Self::CompletedSuccessfully => "completed_successfully",
            Self::LogReady => "log_ready",
        }
    }
}

/// `depends_on:` — list form or `{ service: condition }` map form.
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(untagged)]
pub enum DependsOn {
    List(Vec<String>),
    Map(BTreeMap<String, Condition>),
}

impl DependsOn {
    pub fn pairs(&self) -> Vec<(String, Condition)> {
        match self {
            Self::List(v) => v.iter().map(|n| (n.clone(), Condition::Healthy)).collect(),
            Self::Map(m) => m.iter().map(|(n, c)| (n.clone(), *c)).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RestartPolicy {
    /// Never restart (default).
    #[default]
    No,
    /// Restart when the process exits non-zero or is killed.
    OnFailure,
    /// Restart on any exit.
    Always,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InfraConfig {
    pub compose_file: String,
}
