//! Bridge to `atlas hostd` instances: the local one plus one per SSH host
//! (`ssh:<alias>`, see `remote.rs`). Pushes from every host are re-emitted as
//! Tauri events; pty ids are UUIDs, so they never collide across hosts.
//!
//! Routing (`HostHub::call`): an explicit `host` arg wins; else a `pty` arg goes
//! to the host that created it; else a path arg (`cwd`/`path`/`from`) goes to the
//! host of the registry entry whose root contains it; else `local`.
//!
//! Events: `host://event` for `pty_title`/`pty_exit`/`fs_event`, `host://reconnected {host}` after a
//! reconnect (the frontend re-attaches its terminals). Terminal output is not an event: see `pty_stream.rs`.
//!
//! The local daemon outlives app updates, so on every (re)connect of it `reconcile` compares
//! it with this app (`atlas_host::upgrade::decide`) and acts: live `upgrade`, silent restart
//! of an empty host, or - when terminals run and features are missing - ask the user. The
//! result is a [`HostState`], kept in the hub and pushed as `host://status` (camelCase);
//! `host://prompt {ptys, reason}` asks once per daemon pid, `host://toast {kind, text, code, args}` reports
//! a finished upgrade (`warning`: the event stream lagged and the terminals were resynced), `host://error` carries
//! `{message, code?, args?}` (see [`HostFail`]). Commands: `host_status`, `host_restart`, `host_postpone`,
//! `host_restart_when_idle`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use atlas_core::progress::Coded;
use atlas_host::HostClient;
use atlas_host::upgrade::{Choice, Decision, caps_of, decide, live_ptys, missing_caps, skew};
use futures_util::FutureExt;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::RwLock;

pub use atlas_host::worktrees::registry::LOCAL;

/// How often an armed "restart when idle" looks at the terminals (pty exits also wake it).
const IDLE_POLL: Duration = Duration::from_secs(5);

/// A connection that lived this long was a healthy one; its end is an ordinary reconnect, not a crash loop.
const STABLE_AFTER: Duration = Duration::from_secs(30);
const RECONNECT_FAST: Duration = Duration::from_millis(300);
const RECONNECT_MAX: Duration = Duration::from_secs(10);

/// How long to wait before reconnecting after a session of `lived`, and the backoff to carry forward. A stable
/// session reconnects fast and resets the backoff; a short one (the host dropped the app right after the handshake)
/// waits `backoff` and doubles it up to [`RECONNECT_MAX`].
fn reconnect_pause(lived: Duration, backoff: Duration) -> (Duration, Duration) {
    if lived >= STABLE_AFTER {
        (RECONNECT_FAST, Duration::from_secs(1))
    } else {
        (backoff, (backoff * 2).min(RECONNECT_MAX))
    }
}

/// A running terminal, as listed in the restart prompt.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HostPty {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub argv: Vec<String>,
}

/// What the webview shows about the local terminal host (`host://status`, camelCase).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostState {
    /// `current | upgrading | upgraded | outdated | restarting`.
    pub status: &'static str,
    pub version: Option<String>,
    pub proto: Option<u64>,
    pub caps: Vec<String>,
    pub app_version: String,
    /// `none | upgradable | needsRestart`.
    pub skew: &'static str,
    /// Running terminals only.
    pub ptys: Vec<HostPty>,
    /// The English sentence of [`skew`]; empty when current. Old webviews show it as it is.
    pub reason: String,
    /// The code of that sentence (`hostd.older`) and the values behind it; both empty when current. A webview
    /// writes its own sentence from them and falls back to `reason`.
    pub reason_code: String,
    pub reason_args: Value,
    /// The user chose "Later" this session.
    pub deferred: bool,
    /// The user chose "Restart when idle"; the host restarts the moment no terminal runs.
    pub idle_armed: bool,
    pub missing: Vec<String>,
}

/// Everything `reconcile` and the commands share for the local daemon.
struct HostCtl {
    state: Option<HostState>,
    /// What the user said about a host that cannot be replaced without ending terminals.
    choice: Choice,
    /// Daemon pid the restart prompt was already raised for (once per daemon per session).
    prompted_pid: Option<u64>,
    /// A prompt was raised and no webview has taken it yet: the daemon is usually reconciled
    /// before the webview listens, so the event alone would be lost (`host_take_prompt`).
    prompt_pending: bool,
    /// A live upgrade / restart of the local daemon was already tried this session: the
    /// installed CLI is the only thing that can produce a new daemon, so when it is older than
    /// the app a second try would loop forever (see `plan`).
    attempted: bool,
    /// Why the last attempt to connect to or start the local daemon failed (redacted); cleared
    /// on connect. Part of the "not reachable" message and of the diagnostics.
    last_error: Option<String>,
    /// The local daemon the app last reconciled with, to tell its death from a clean handover (#276).
    served: Option<Served>,
}

/// The daemon behind the current (or last) local connection.
struct Served {
    pid: u64,
    /// The app asked it to end (upgrade, shutdown, the user's restart): its exit is no incident.
    clean: bool,
}

/// The pid of the daemon that ended without anyone asking it to, given the one the app was served by and the one it
/// is connected to now. Needs two known pids that differ: the same pid after a reconnect is a daemon that is alive
/// (the connection dropped, not the daemon), and a daemon that reports no pid (proto 1) cannot be compared.
fn lost_hostd(prev: Option<Served>, now: u64) -> Option<u64> {
    let p = prev?;
    (!p.clean && p.pid != 0 && now != 0 && p.pid != now).then_some(p.pid)
}

impl HostCtl {
    /// The app is connected to the daemon `pid`: the old pid when that replaced one that died unasked.
    fn connected(&mut self, pid: u64) -> Option<u64> {
        lost_hostd(self.served.replace(Served { pid, clean: false }), pid)
    }

    /// The app is about to end daemon `pid` (or hand over from it): its exit is expected.
    fn expect_exit(&mut self, pid: u64) {
        if let Some(s) = self.served.as_mut().filter(|s| s.pid == pid) {
            s.clean = true;
        }
    }

    /// The daemon did not leave after all (a failed upgrade): a later exit is a death again.
    fn withdraw_expected_exit(&mut self) {
        if let Some(s) = self.served.as_mut() {
            s.clean = false;
        }
    }
}

/// What the incident says: both pids, and the old daemon's crash report when it left one (its panic hook ran). Its
/// exit status is not known: the daemon is not a child of the app.
fn hostd_exit_detail(old: u64, new: u64, crash: Option<&str>) -> String {
    let mut d = format!(
        "terminal host pid {old} ended without a shutdown, upgrade or restart from the app; the app is now \
         connected to pid {new}."
    );
    if let Some(c) = crash {
        d.push_str(&format!(" Crash report: {c}."));
    }
    d
}

/// The newest `crash-<unix_ms>-<pid>[-n].toml` or `crash-native-<unix_ms>-<pid>[-n].toml` (a SIGSEGV, #318) in `dir`
/// written by `pid` (atlas-core's naming).
fn crash_report_of(dir: &Path, pid: u64) -> Option<String> {
    let mut found: Vec<(u128, u32, String)> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let rest = name.strip_prefix("crash-")?.strip_suffix(".toml")?;
            let rest = rest.strip_prefix("native-").unwrap_or(rest);
            let mut parts = rest.splitn(3, '-');
            let ms: u128 = parts.next()?.parse().ok()?;
            (parts.next()?.parse::<u64>().ok()? == pid).then_some(())?;
            let n = parts.next().map_or(Some(0), |n| n.parse().ok())?;
            Some((ms, n, name))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, _, name)| name)
}

impl Default for HostCtl {
    fn default() -> Self {
        Self {
            state: None,
            choice: Choice::Ask,
            prompted_pid: None,
            prompt_pending: false,
            attempted: false,
            last_error: None,
            served: None,
        }
    }
}

#[derive(Default)]
pub struct HostHub {
    clients: RwLock<HashMap<String, HostClient>>,
    pty_host: Mutex<HashMap<String, String>>,
    /// The reconciled state of the local daemon, kept so a webview that registers its
    /// listeners after startup still learns it (`host_status`).
    ctl: Mutex<HostCtl>,
    /// Woken by `set`, so a caller waiting for the local daemon continues the moment it connects.
    connected: tokio::sync::Notify,
    /// Woken when a pty exits, so an armed "restart when idle" reacts at once.
    ptys_changed: tokio::sync::Notify,
    /// Why each remote host is not connected (last reconnect error), so a call to it says what is wrong instead of
    /// pointing at Settings ("not connected" showed even when the ship was simply powered off).
    remote_errors: Mutex<HashMap<String, String>>,
    /// Remote hosts with a connection attempt under way (`remote::keep`): a call to one waits for the attempt's outcome
    /// instead of failing with "still connecting" (every first read of a crew server did, on every launch).
    connecting: Mutex<std::collections::HashSet<String>>,
    /// Hosts that left a call unanswered and have not answered since (`host://silent`, `host_silent`).
    silent: tokio::sync::watch::Sender<std::collections::BTreeSet<String>>,
    /// Debug only: `ATLAS_DEBUG_FAKE_HOST` is on and restarts only clear the fake state.
    #[cfg(debug_assertions)]
    fake: Mutex<Option<Fake>>,
}

/// The failures and notices of the terminal host that the webview shows, each as a stable `code` plus `args` and an
/// English `message` (`atlas_core::progress::Coded`): the webview renders its own sentence from its catalog
/// (`apps/desktop/src/lib/hostText.ts`) and shows `message` for a code it does not know. A new code is added here, to
/// [`CODES`], to the webview's table and to the fixture test in the same change.
///
/// | code | args | where |
/// |---|---|---|
/// | `hostd.older` | `version`, `app_version`, `missing` | `host://status` (`reasonCode`, `reasonArgs`) |
/// | `hostd.unreachable` | `why` (optional, the redacted last error) | `host://error`, a rejected `host_call` |
/// | `hostd.upgrade_failed` | `error` (the cause, English) | `host://error` |
/// | `hostd.unanswered` | none | a rejected `host_call`: the host did not answer in time (see `host://silent`) |
/// | `hostd.remote_unreachable` | `host`, `why` | a rejected `host_call` |
/// | `hostd.remote_connecting` | `host` | a rejected `host_call` |
/// | `hostd.upgraded`, `hostd.events_dropped` | none | `host://toast` |
/// | `hostd.closed`, `hostd.disconnected`, `hostd.start_failed`, `hostd.refused`, `hostd.cli_not_found` | see `atlas_host::client::CODES` | `host://error`, a rejected `host_call` |
pub const UNREACHABLE: &str = "hostd.unreachable";
pub const UNANSWERED: &str = "hostd.unanswered";
pub const UPGRADE_FAILED: &str = "hostd.upgrade_failed";
pub const REMOTE_UNREACHABLE: &str = "hostd.remote_unreachable";
pub const REMOTE_CONNECTING: &str = "hostd.remote_connecting";
pub const UPGRADED: &str = "hostd.upgraded";
pub const EVENTS_DROPPED: &str = "hostd.events_dropped";

/// Every code of this module, the skew's and the client's: what the webview must have a message for.
#[cfg(test)]
const CODES: &[&str] = &[
    UNREACHABLE,
    UNANSWERED,
    UPGRADE_FAILED,
    REMOTE_UNREACHABLE,
    REMOTE_CONNECTING,
    UPGRADED,
    EVENTS_DROPPED,
    atlas_host::upgrade::SKEW_CODE,
];

/// A call to a terminal host that failed, as the webview receives it from `host_call` and `host_pty_list`: a plain
/// string for an error of hostd or of the OS (shown as it is, what every rejection was before), an object
/// `{code, args, message}` for a failure the webview writes its own sentence for.
#[derive(Debug, Clone, PartialEq)]
pub enum HostFail {
    Text(String),
    Coded(Coded),
}

impl HostFail {
    fn coded(code: &'static str, args: Value, message: impl Into<String>) -> Self {
        Self::Coded(Coded::new(code, args, message))
    }

    /// The failure behind `e`: the first [`Coded`] of its chain gives code and args, the whole chain the English.
    fn from_error(e: &atlas_host::client::CallError) -> Self {
        if e.downcast_ref::<atlas_host::client::Unanswered>().is_some() {
            return unanswered();
        }
        match e.chain().find_map(|c| c.downcast_ref::<Coded>()) {
            Some(c) => Self::Coded(Coded {
                message: format!("{e:#}"),
                ..c.clone()
            }),
            None => Self::Text(format!("{e:#}")),
        }
    }

    /// The event payload of `host://error`: always an object, `code` and `args` only when coded.
    fn payload(&self) -> Value {
        match self {
            Self::Text(m) => json!({ "message": m }),
            Self::Coded(c) => c.wire(),
        }
    }
}

impl std::fmt::Display for HostFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(m) => f.write_str(m),
            Self::Coded(c) => f.write_str(&c.message),
        }
    }
}

impl serde::Serialize for HostFail {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text(m) => s.serialize_str(m),
            Self::Coded(c) => c.wire().serialize(s),
        }
    }
}

impl From<HostFail> for String {
    fn from(f: HostFail) -> String {
        f.to_string()
    }
}

impl From<String> for HostFail {
    fn from(m: String) -> Self {
        Self::Text(m)
    }
}

impl From<&str> for HostFail {
    fn from(m: &str) -> Self {
        Self::Text(m.to_string())
    }
}

/// A terminal host that did not answer a call in time (the client's deadline).
fn unanswered() -> HostFail {
    HostFail::coded(
        UNANSWERED,
        json!({}),
        "The terminal host did not answer in time. Try again, or restart the terminal host.",
    )
}

/// The local terminal host cannot be reached: what happened and what to do. `why` is the connect loop's last error
/// (already redacted); the log path stays out of it, "Report" carries the log tail instead.
fn unreachable(why: Option<&str>) -> HostFail {
    let why = why.filter(|w| !w.is_empty());
    let mut m = "Terminal host not reachable. Terminals cannot start or reconnect until it is back. Use Restart terminal host, or Report if it keeps happening.".to_string();
    if let Some(w) = why {
        m.push_str(&format!(" ({w})"));
    }
    let args = why.map_or_else(|| json!({}), |w| json!({ "why": w }));
    HostFail::coded(UNREACHABLE, args, m)
}

/// How long a call waits for a remote host whose connection is under way: an SSH tunnel and its hostd come up in a few
/// seconds; past this the call says "still connecting" and the client tries again.
const REMOTE_WAIT: Duration = Duration::from_secs(20);

/// Host of the registry entry whose root contains `path` (longest match).
pub fn host_for_path(path: &str) -> String {
    crate::registry::load()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| path == e.root || path.starts_with(&format!("{}/", e.root)))
        .max_by_key(|e| e.root.len())
        .and_then(|e| e.host)
        .unwrap_or_else(|| LOCAL.into())
}

/// The machine a routing key (`ssh:user@box`, `iroh:<node>`) names: what a person reads in a sentence. The scheme is
/// how this computer picks a transport, not a word of theirs.
fn machine_of(host: &str) -> &str {
    host.strip_prefix("ssh:")
        .or_else(|| host.strip_prefix("iroh:"))
        .unwrap_or(host)
}

impl HostHub {
    /// Connected client for `host`; the local one is waited for (startup), remote
    /// ones are connected on demand.
    pub async fn client(&self, host: &str) -> Result<HostClient, String> {
        self.client_coded(host).await.map_err(String::from)
    }

    /// [`client`](Self::client) with the failure's code, for the commands whose rejection the webview renders.
    pub async fn client_coded(&self, host: &str) -> Result<HostClient, HostFail> {
        if host != LOCAL {
            // A host being connected is waited for (up to REMOTE_WAIT): the call goes through the moment the tunnel is
            // up, or fails with the attempt's own reason. A host nobody is connecting is answered at once.
            let deadline = tokio::time::Instant::now() + REMOTE_WAIT;
            loop {
                let woken = self.connected.notified();
                tokio::pin!(woken);
                woken.as_mut().enable();
                if let Some(c) = self.clients.read().await.get(host).cloned() {
                    return Ok(c);
                }
                if let Some(why) = self.remote_errors.lock().get(host) {
                    let machine = machine_of(host);
                    return Err(HostFail::coded(
                        REMOTE_UNREACHABLE,
                        json!({"host": machine, "why": why}),
                        format!("{machine} is not reachable: {why}"),
                    ));
                }
                let pending = self.connecting.lock().contains(host);
                if !pending || tokio::time::timeout_at(deadline, woken).await.is_err() {
                    let machine = machine_of(host);
                    return Err(HostFail::coded(
                        REMOTE_CONNECTING,
                        json!({"host": machine}),
                        format!("{machine} is still connecting; try again in a few seconds"),
                    ));
                }
            }
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            // Register interest before checking, so a `set` in between is not missed. A
            // `Notified` only counts for `notify_waiters` once polled or enabled (#226).
            let woken = self.connected.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            if let Some(c) = self.clients.read().await.get(LOCAL).cloned() {
                return Ok(c);
            }
            if tokio::time::timeout_at(deadline, woken).await.is_err() {
                let why = self.ctl.lock().last_error.clone();
                return Err(unreachable(why.as_deref()));
            }
        }
    }

    pub async fn set(&self, host: &str, c: Option<HostClient>) {
        let mut m = self.clients.write().await;
        if c.is_some() {
            self.remote_errors.lock().remove(host);
            self.connecting.lock().remove(host);
        }
        match c {
            Some(c) => m.insert(host.to_string(), c),
            None => m.remove(host),
        };
        drop(m);
        self.connected.notify_waiters();
    }

    /// The last reason `host` could not be (re)connected, shown by `client()` instead of a generic "not connected".
    pub fn set_remote_error(&self, host: &str, why: &str) {
        self.remote_errors
            .lock()
            .insert(host.to_string(), why.to_string());
        self.connecting.lock().remove(host);
        // A call waiting for this host's connection learns at once that it failed, and why.
        self.connected.notify_waiters();
    }

    /// A connection attempt to `host` starts (`remote::keep`): calls to it wait for the outcome, which `set` (connected)
    /// or `set_remote_error` (failed) ends.
    pub fn remote_connecting(&self, host: &str) {
        // The previous attempt's failure is not this one's: a call now waits for the new outcome.
        self.remote_errors.lock().remove(host);
        self.connecting.lock().insert(host.to_string());
    }

    pub(crate) fn route(&self, args: &Value) -> String {
        if let Some(h) = args["host"].as_str() {
            return h.to_string();
        }
        if let Some(p) = args["pty"].as_str() {
            return self
                .pty_host
                .lock()
                .get(p)
                .cloned()
                .unwrap_or_else(|| LOCAL.into());
        }
        ["cwd", "path", "from"]
            .iter()
            .find_map(|k| args[*k].as_str())
            .map(host_for_path)
            .unwrap_or_else(|| LOCAL.into())
    }

    /// Run a hostd command on the routed host. Local `exec` gets the user's
    /// login-shell env (PATH for git/gh/atlas); remote hosts use their own.
    pub async fn call(&self, cmd: &str, args: Value) -> Result<Value, String> {
        self.call_coded(cmd, args).await.map_err(String::from)
    }

    /// [`call`](Self::call) with the failure's code, for `host_call`: the webview renders a coded rejection itself.
    pub async fn call_coded(&self, cmd: &str, mut args: Value) -> Result<Value, HostFail> {
        let host = self.route(&args);
        if let Some(o) = args.as_object_mut() {
            o.remove("host");
        }
        if cmd == "exec" && host == LOCAL {
            let mut env = crate::shell_env::vars_json_async().await;
            if let Some(own) = args["env"].as_object() {
                env.extend(own.clone());
            }
            args["env"] = Value::Object(env);
        }
        let client = self.client_coded(&host).await?;
        let res = client.call(cmd, args).await.map_err(|e| {
            if e.downcast_ref::<atlas_host::client::Unanswered>().is_some() {
                self.await_answer(&host, client.clone());
            }
            HostFail::from_error(&e)
        })?;
        // Whatever command made the pty (`pty_create`, `crew_engine_login`, `agent_launch`, a shell open): the host that
        // answered owns it, and `pty_stream`/`pty_write` must reach that host, not the local one.
        if let Some(p) = res["pty"].as_str() {
            self.pty_host.lock().insert(p.to_string(), host);
        }
        Ok(res)
    }

    /// Type into a pty. A host that is silent is waited for, not given up on: what it was sent reaches the program, in
    /// order, once it goes on, and what was typed behind it is as good. `say` hears it, as a `host://event`. An error
    /// when the host refused the input, or went away with the answer still due.
    pub async fn write_pty(&self, args: Value, say: impl Fn(Value)) -> Result<Value, HostFail> {
        let (host, pty) = (self.route(&args), args["pty"].clone());
        let client = self.client_coded(&host).await?;
        let silence = match self.call_coded("pty_write", args).await {
            Err(HostFail::Coded(c)) if c.code == UNANSWERED => HostFail::Coded(c),
            answer => return answer,
        };
        let waiting =
            |on: bool| say(json!({"ev": "pty_input", "pty": pty, "waiting": on, "host": true}));
        waiting(true);
        let mut silent = self.silent.subscribe();
        let _ = silent.wait_for(|s| !s.contains(&host)).await;
        waiting(false);
        match client.closed().now_or_never() {
            Some(()) => Err(silence),
            None => Ok(json!({})),
        }
    }

    /// `host` left a call unanswered: keep one `info` waiting until it answers (or the connection ends, which the
    /// reconnect loop reports) and say both in `silent`. Nothing polls: the request waiting when the host comes back
    /// is answered at once.
    fn await_answer(&self, host: &str, c: HostClient) {
        if !self.silent.send_if_modified(|s| s.insert(host.to_string())) {
            return;
        }
        let (silent, host) = (self.silent.clone(), host.to_string());
        tokio::spawn(async move {
            while c
                .call("info", json!({}))
                .await
                .is_err_and(|e| e.downcast_ref::<atlas_host::client::Unanswered>().is_some())
            {
            }
            silent.send_modify(|s| {
                s.remove(&host);
            });
        });
    }

    /// Re-learn what `host` runs (after (re)connecting, and after its events lagged): which host owns each existing
    /// pty and, for the local daemon, which terminals the restart state still lists as running. Returns the new
    /// state when it changed, for the caller to publish.
    async fn sync_ptys(
        &self,
        host: &str,
        c: &HostClient,
    ) -> Result<Option<HostState>, atlas_host::client::CallError> {
        let list = c.call("pty_list", json!({})).await?;
        {
            let mut m = self.pty_host.lock();
            for p in list["ptys"].as_array().into_iter().flatten() {
                if let Some(id) = p["pty"].as_str() {
                    m.insert(id.to_string(), host.to_string());
                }
            }
        }
        if host != LOCAL {
            return Ok(None);
        }
        let live = live_list(&list);
        let state = {
            let mut g = self.ctl.lock();
            g.state.as_mut().and_then(|s| {
                let before = s.ptys.len();
                s.ptys.retain(|p| live.iter().any(|l| l.id == p.id));
                (s.ptys.len() != before).then(|| s.clone())
            })
        };
        self.ptys_changed.notify_one();
        Ok(state)
    }

    /// Run `cmd` on every connected host; failures (e.g. an older host) are skipped.
    pub async fn call_all(&self, cmd: &str, args: Value) -> Vec<Value> {
        let clients: Vec<HostClient> = self.clients.read().await.values().cloned().collect();
        let mut out = Vec::new();
        for c in clients {
            if let Ok(v) = c.call(cmd, args.clone()).await {
                out.push(v);
            }
        }
        out
    }
}

/// Filesystem helpers over hostd, so local and SSH checkouts share one code path.
impl HostHub {
    pub async fn exists(&self, host: &str, path: &str) -> bool {
        self.call("fs_stat", json!({"host": host, "path": path}))
            .await
            .is_ok()
    }

    pub async fn mkdir(&self, host: &str, path: &str) -> Result<(), String> {
        self.call("fs_mkdir", json!({"host": host, "path": path}))
            .await
            .map(|_| ())
    }

    /// File contents, `None` when missing.
    pub async fn read_text(&self, host: &str, path: &str) -> Option<String> {
        use base64::Engine;
        let r = self
            .call("fs_read", json!({"host": host, "path": path}))
            .await
            .ok()?;
        let b = base64::engine::general_purpose::STANDARD
            .decode(r["data"].as_str()?)
            .ok()?;
        String::from_utf8(b).ok()
    }

    /// `$HOME` of the host's hostd user.
    pub async fn home(&self, host: &str) -> Result<String, String> {
        if host == LOCAL {
            return Ok(dirs::home_dir()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned());
        }
        let r = self
            .call(
                "exec",
                json!({"host": host, "cwd": "/", "argv": ["sh", "-c", "printf %s \"$HOME\""]}),
            )
            .await?;
        use base64::Engine;
        let b = base64::engine::general_purpose::STANDARD
            .decode(r["stdout"].as_str().unwrap_or(""))
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }

    /// atlas.yaml (+ atlas.local.yaml) of a checkout on any host, ports shifted
    /// by `offset`. Remote files are copied to a temp dir and parsed locally.
    pub async fn load_config(
        &self,
        host: &str,
        root: &str,
        offset: u16,
    ) -> Result<atlas_tui::config::ProjectConfig, String> {
        use atlas_tui::config;
        let mut cfg = if host == LOCAL {
            config::load(std::path::Path::new(root)).map_err(|e| format!("{e:#}"))?
        } else {
            let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
            for f in ["atlas.yaml", "atlas.local.yaml"] {
                if let Some(t) = self.read_text(host, &format!("{root}/{f}")).await {
                    std::fs::write(tmp.path().join(f), t).map_err(|e| e.to_string())?;
                }
            }
            config::load(tmp.path()).map_err(|e| format!("{e:#}"))?
        };
        if offset > 0 {
            config::apply_port_offset(&mut cfg, offset);
        }
        Ok(cfg)
    }
}

fn forward(app: &AppHandle, ev: &Value) {
    match ev["ev"].as_str() {
        // Terminal bytes never come this way: a view reads its own raw stream (`pty_stream.rs`), and the app's
        // connection attaches without output.
        Some("pty_output" | "pty_replay") => {}
        Some("agent_status") => {
            let _ = app.emit(
                "agent://status",
                json!({"pane_key": ev["pane_key"], "status": ev["status"]}),
            );
        }
        Some("disconnected") | None => {}
        Some(_) => {
            let _ = app.emit("host://event", ev);
        }
    }
}

/// The payload of `host://toast`: `kind` (`success` | `warning`), the English `text` (an old webview shows it as it
/// is), and the `code` and `args` a webview writes its own sentence from.
fn toast(kind: &str, code: &'static str, text: &str) -> Value {
    json!({"kind": kind, "text": text, "code": code, "args": {}})
}

/// The upgrade of the running daemon finished: the terminals are on the new host.
fn upgraded_toast() -> Value {
    toast("success", UPGRADED, "Terminal host updated")
}

/// The event stream of a host lagged and was resynced.
fn events_dropped_toast() -> Value {
    toast(
        "warning",
        EVENTS_DROPPED,
        "Terminal events were dropped under load. Terminals were resynced.",
    )
}

/// The live upgrade failed; `e` is hostd's answer. The old host keeps running.
fn upgrade_failed(e: &atlas_host::client::CallError) -> HostFail {
    HostFail::coded(
        UPGRADE_FAILED,
        json!({"error": format!("{e:#}")}),
        format!("Terminal host upgrade failed ({e:#}). Terminals keep running on the old host."),
    )
}

/// A host that is connected but does not answer (or whose events cannot be trusted any more): one incident per
/// outage, and the webview's "Terminal host not reachable" toast with its restart action. `why` is redacted here.
fn report_unreachable(app: &AppHandle, hub: &HostHub, host: &str, why: &str) {
    let why = crate::diag::redact(why);
    if host != LOCAL {
        hub.set_remote_error(host, &why);
        return;
    }
    let first = hub.ctl.lock().last_error.replace(why.clone()).is_none();
    if first {
        crate::diag::incident("unreachable", &why);
    }
    let _ = app.emit("host://error", unreachable(Some(&why)).payload());
}

/// What a (re)connect and a lag of the event stream both do: re-learn what the daemon runs (a `pty_exit` among
/// dropped events must not leave its terminal listed as running), tell the webview to re-read and re-attach.
/// `reattach` also rebuilds the native (GPU) terminals: right after a connect, never after a lag (it replays every
/// terminal, which is load on a host that just proved it cannot keep up; the webview's xterm re-attach is enough).
/// `false` when the daemon did not answer: it is reported and the caller drops the connection.
async fn resync(
    app: &AppHandle,
    hub: &HostHub,
    host: &str,
    c: &HostClient,
    reattach: bool,
) -> bool {
    match hub.sync_ptys(host, c).await {
        Ok(Some(state)) => {
            let _ = app.emit("host://status", state);
        }
        Ok(None) => {}
        Err(e) if e.downcast_ref::<atlas_host::client::Unanswered>().is_some() => {
            report_unreachable(app, hub, host, &format!("{e:#}"));
            return false;
        }
        // An older daemon without `pty_list`: nothing to learn.
        Err(_) => {}
    }
    let _ = app.emit("host://reconnected", json!({"host": host}));
    if host == LOCAL && reattach {
        crate::term::reattach_all().await;
    }
    true
}

/// One resync, one notice and one incident per this long, however many times the event stream lags: each resync
/// asks the host for more and makes the webview re-attach, which is exactly the load that causes the next lag.
const LAG_WINDOW: Duration = Duration::from_secs(5);

/// Coalesces lags: the first acts at once, later ones inside the window are counted and acted on together when it
/// closes (events lost in between may hold a `pty_exit`, so they are never just ignored).
struct LagGate {
    window: Duration,
    quiet_until: Option<std::time::Instant>,
    lost: u64,
    deferred: bool,
}

impl LagGate {
    fn new(window: Duration) -> Self {
        Self {
            window,
            quiet_until: None,
            lost: 0,
            deferred: false,
        }
    }

    /// `n` events were dropped at `now`: `Some(total dropped since the last action)` when to resync now.
    fn lagged(&mut self, now: std::time::Instant, n: u64) -> Option<u64> {
        self.lost += n;
        if self.quiet_until.is_none_or(|q| now >= q) {
            return Some(self.fire(now));
        }
        self.deferred = true;
        None
    }

    /// When the deferred resync is due, if one is waiting.
    fn due(&self) -> Option<std::time::Instant> {
        self.deferred.then_some(self.quiet_until).flatten()
    }

    /// The deferred resync, once its time came.
    fn flush(&mut self, now: std::time::Instant) -> Option<u64> {
        (self.deferred && self.due().is_some_and(|d| now >= d)).then(|| self.fire(now))
    }

    fn fire(&mut self, now: std::time::Instant) -> u64 {
        self.quiet_until = Some(now + self.window);
        self.deferred = false;
        std::mem::take(&mut self.lost)
    }
}

/// The event stream of `host` lagged by `lost` events: leave a trace the user can see and a report carries, and
/// resync as a reconnect does. `false` when the daemon did not answer.
async fn lag_resync(app: &AppHandle, hub: &HostHub, host: &str, c: &HostClient, lost: u64) -> bool {
    crate::diag::incident(
        "events-lagged",
        &format!("host {host}: {lost} events were dropped; terminals were resynced"),
    );
    let _ = app.emit("host://toast", events_dropped_toast());
    resync(app, hub, host, c, false).await
}

/// The pressure warning is about this computer: a crew server's memory is its own.
fn about_this_computer(host: &str, ev: &Value) -> bool {
    host == LOCAL || ev["ev"] != "machine_pressure"
}

/// Register a connected client and pump its events until it disconnects.
pub async fn serve_client(app: &AppHandle, host: &str, c: HostClient) {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let mut rx = c.events();
    // The typed run events and the attention list of a crew server (`crew_run`, `crew_attention`): subscribed first,
    // so none is missed. A hostd that has none refuses, and the Crew screens keep reading what they always read.
    // And the reply as it is written, with the cursor that says what changed (`crew_text`, `crew_sync`, #709).
    let _ = c
        .want(&[
            atlas_host::protocol::PUSH_RUN_EVENTS,
            atlas_host::protocol::PUSH_STREAM,
            atlas_host::protocol::PUSH_SYNC,
            // The chat of this computer's own agents (`chat_run`, `chat_text`, `chat_peek`).
            atlas_host::protocol::PUSH_CHAT,
        ])
        .await;
    hub.set(host, Some(c.clone())).await;
    if !resync(app, &hub, host, &c, true).await {
        hub.set(host, None).await;
        return;
    }
    let mut gate = LagGate::new(LAG_WINDOW);
    loop {
        let due = gate.due();
        // Events first: a closed connection must end the loop before a deferred resync runs against it.
        let received = tokio::select! {
            biased;
            r = rx.recv() => r,
            () = async {
                match due {
                    Some(t) => tokio::time::sleep_until(tokio::time::Instant::from_std(t)).await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(lost) = gate.flush(std::time::Instant::now())
                    && !lag_resync(app, &hub, host, &c, lost).await
                {
                    break;
                }
                continue;
            }
        };
        let ev = match received {
            Ok(ev) => ev,
            // A slow consumer lags; that is not a disconnect, but the dropped events may have held a `pty_exit`
            // (#299): resync as a reconnect does, at most once per window.
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                if let Some(lost) = gate.lagged(std::time::Instant::now(), n)
                    && !lag_resync(app, &hub, host, &c, lost).await
                {
                    break;
                }
                continue;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        };
        if ev["ev"] == "disconnected" {
            break;
        }
        if !about_this_computer(host, &ev) {
            continue;
        }
        if host == LOCAL && ev["ev"] == "pty_activity" {
            crate::term::activity(ev["pty"].as_str().unwrap_or_default());
        }
        if host == LOCAL && ev["ev"] == "pty_exit" {
            hub.drop_pty(app, ev["pty"].as_str().unwrap_or_default());
        }
        // Crew pushes name no server, and "it is being updated" means nothing without one.
        if ev["ev"] == "hostd_upgrading" {
            let mut named = Value::clone(&ev);
            named["host"] = json!(host);
            forward(app, &named);
        } else {
            forward(app, &ev);
        }
    }
    hub.set(host, None).await;
}

impl HostHub {
    /// A local terminal exited: it no longer counts in the restart prompt, and an armed
    /// "restart when idle" looks again.
    fn drop_pty(&self, app: &AppHandle, pty: &str) {
        let state = {
            let mut g = self.ctl.lock();
            let Some(s) = g.state.as_mut() else { return };
            let before = s.ptys.len();
            s.ptys.retain(|p| p.id != pty);
            (s.ptys.len() != before).then(|| s.clone())
        };
        if let Some(s) = state {
            let _ = app.emit("host://status", s);
        }
        self.ptys_changed.notify_one();
    }
}

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Running terminals out of a `pty_list` reply (exited ones are not at stake in a restart).
fn live_list(list: &Value) -> Vec<HostPty> {
    list["ptys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["exited"].is_null())
        .filter_map(|p| {
            Some(HostPty {
                id: p["pty"].as_str()?.to_string(),
                title: p["title"].as_str().unwrap_or_default().to_string(),
                cwd: p["cwd"].as_str().unwrap_or_default().to_string(),
                argv: p["argv"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_string))
                    .collect(),
            })
        })
        .collect()
}

/// `info` with the `upgrade` capability removed: what `decide` must see after a handoff failed
/// (or for a daemon an upgrade was already tried on).
fn without_upgrade(info: &Value) -> Value {
    let mut i = info.clone();
    let caps: Vec<&str> = caps_of(info)
        .into_iter()
        .filter(|c| *c != "upgrade")
        .collect();
    i["caps"] = json!(caps);
    i
}

/// The state to show for `info` after `decision`. Only the skew that matters is `needsRestart`
/// (the daemon cannot be brought current without ending terminals); `Passive` keeps the
/// status `current` so nothing nags, but still carries the reason for the calm chip.
fn state_for(info: &Value, ptys: Vec<HostPty>, decision: Decision, choice: Choice) -> HostState {
    let (status, drift) = match decision {
        Decision::Current => ("current", "none"),
        Decision::Upgrade => ("upgrading", "upgradable"),
        Decision::RestartNow => ("restarting", "needsRestart"),
        Decision::Passive => ("current", "needsRestart"),
        Decision::Prompt | Decision::WaitIdle | Decision::Deferred => ("outdated", "needsRestart"),
    };
    let older = skew(info, APP_VERSION);
    HostState {
        status,
        version: info["version"].as_str().map(str::to_string),
        proto: info
            .is_object()
            .then(|| info["proto"].as_u64().unwrap_or(1)),
        caps: caps_of(info).into_iter().map(str::to_string).collect(),
        app_version: APP_VERSION.to_string(),
        skew: drift,
        ptys,
        reason: older
            .as_ref()
            .map(|c| c.message.clone())
            .unwrap_or_default(),
        reason_code: older
            .as_ref()
            .map(|c| c.code.to_string())
            .unwrap_or_default(),
        reason_args: older.map_or_else(|| json!({}), |c| Value::Object(c.args)),
        deferred: choice == Choice::Later && decision == Decision::Deferred,
        idle_armed: decision == Decision::WaitIdle,
        missing: missing_caps(info).into_iter().map(str::to_string).collect(),
    }
}

/// The decision for a daemon, with the loop guard applied. A live upgrade or restart can only
/// ever produce the *installed CLI's* version, so once one was tried (`attempted` is cleared
/// only when a daemon reaches this app's version, or by the user's own restart) trying again
/// cannot converge: whatever is in front of us is the product of that attempt (new pid, the
/// CLI's version) or the same daemon, and it is only reported. Keyed on the old daemon's
/// `(pid, version)` this looped forever, since every handoff mints a new pid (1.5.0-alpha.5
/// incident, see `an_app_older_than_the_installed_cli_does_not_hand_over_forever`).
fn plan(info: &Value, live: usize, choice: Choice, attempted: bool) -> Decision {
    if !attempted {
        return decide(info, live, APP_VERSION, choice);
    }
    match decide(&without_upgrade(info), live, APP_VERSION, choice) {
        Decision::RestartNow => Decision::Passive,
        d => d,
    }
}

/// The restart prompt is shown at most once per daemon pid per session, and only for
/// `Decision::Prompt` (never after "Later", never when "when idle" is armed).
fn should_prompt(decision: Decision, prompted: Option<u64>, pid: u64) -> bool {
    decision == Decision::Prompt && prompted != Some(pid)
}

impl HostHub {
    fn publish(&self, app: &AppHandle, state: HostState) {
        self.ctl.lock().state = Some(state.clone());
        let _ = app.emit("host://status", state);
    }
}

/// What the connect loop does after `reconcile`.
enum Outcome {
    /// Keep this connection.
    Serve,
    /// The daemon was replaced or is going away: drop the connection and connect again.
    Reconnect,
    /// The daemon accepted the connection but did not answer `info` / `pty_list` (wedged): nothing to reconcile
    /// against. Carries why; the connect loop reports it and retries with backoff.
    Degraded(String),
}

/// Compare the daemon we connected to with this app and act (see the module docs). Runs on
/// every (re)connect of the local daemon.
async fn reconcile(app: &AppHandle, hub: &HostHub, c: &HostClient, bin: &Path) -> Outcome {
    let (info, list) = match probe(hub, c).await {
        Ok(p) => p,
        Err(e) => return Outcome::Degraded(format!("{e:#}")),
    };
    let ptys = live_list(&list);
    let pid = info["pid"].as_u64().unwrap_or(0);
    let (choice, attempted, lost) = {
        let mut g = hub.ctl.lock();
        (g.choice, g.attempted, g.connected(pid))
    };
    if let Some(old) = lost {
        let crash = crash_report_of(&atlas_core::crash::crash_dir(), old);
        crate::diag::incident(
            "hostd-exited",
            &hostd_exit_detail(old, pid, crash.as_deref()),
        );
    }
    let mut decision = plan(&info, ptys.len(), choice, attempted);

    if decision == Decision::Upgrade {
        hub.ctl.lock().attempted = true;
        hub.publish(app, state_for(&info, ptys.clone(), decision, choice));
        hub.ctl.lock().expect_exit(pid);
        match c
            .call("upgrade", json!({"exe": bin.to_string_lossy()}))
            .await
        {
            Ok(_) => return Outcome::Reconnect,
            Err(e) => {
                hub.ctl.lock().withdraw_expected_exit();
                crate::diag::incident("upgrade-failed", &format!("{e:#}"));
                let _ = app.emit("host://error", upgrade_failed(&e).payload());
                // The old host keeps running: decide again as for one that cannot hand over.
                decision = plan(&info, ptys.len(), choice, hub.ctl.lock().attempted);
            }
        }
    }

    if decision == Decision::RestartNow {
        hub.ctl.lock().attempted = true;
        hub.publish(app, state_for(&info, ptys, decision, choice));
        #[cfg(debug_assertions)]
        if hub.fake.lock().is_some() {
            return Outcome::Serve;
        }
        hub.ctl.lock().expect_exit(pid);
        let _ = c.call("shutdown", json!({})).await;
        return Outcome::Reconnect;
    }

    let prompt = {
        let mut g = hub.ctl.lock();
        let p = should_prompt(decision, g.prompted_pid, pid);
        if p {
            g.prompted_pid = Some(pid);
            g.prompt_pending = true;
        }
        p
    };
    let state = state_for(&info, ptys, decision, choice);
    let ask = json!({"ptys": state.ptys, "reason": state.reason});
    // Status first: the webview opens the dialog from its own state when the prompt arrives.
    hub.publish(app, state);
    if prompt {
        let _ = app.emit("host://prompt", ask);
    }
    Outcome::Serve
}

/// `info` + `pty_list` of the local daemon (the debug fake replaces both). A daemon that does not answer in time is
/// an error, never an empty list: no terminals listed would read as "nothing to lose" and restart it.
async fn probe(
    hub: &HostHub,
    c: &HostClient,
) -> Result<(Value, Value), atlas_host::client::CallError> {
    #[cfg(debug_assertions)]
    if let Some(f) = hub.fake.lock().as_ref() {
        return Ok((f.info(), f.list()));
    }
    #[cfg(not(debug_assertions))]
    let _ = hub;
    let info = c.call("info", json!({})).await?;
    // Always listed: the prompt names the terminals, and a proto 1 daemon has no `live_ptys`.
    let list = match c.call("pty_list", json!({})).await {
        Err(e) if e.downcast_ref::<atlas_host::client::Unanswered>().is_some() => return Err(e),
        r => r.unwrap_or(json!({})),
    };
    Ok((info, list))
}

/// After a reconnect that followed an `upgrade`: the new daemon is this app's version.
fn verify_upgrade(app: &AppHandle, hub: &HostHub) {
    let g = hub.ctl.lock();
    let done = g.attempted
        && g.state
            .as_ref()
            .is_some_and(|s| s.status == "current" && s.version.as_deref() == Some(APP_VERSION));
    drop(g);
    if done {
        hub.ctl.lock().attempted = false;
        let _ = app.emit("host://toast", upgraded_toast());
    }
}

/// Running terminals of the local daemon now (`None` when it cannot be asked).
async fn live_now(hub: &HostHub) -> Option<usize> {
    #[cfg(debug_assertions)]
    if let Some(f) = hub.fake.lock().as_ref() {
        return Some(f.ptys.len());
    }
    let c = hub.clients.read().await.get(LOCAL).cloned()?;
    let info = c.call("info", json!({})).await.ok()?;
    let from_list = if info["live_ptys"].is_null() {
        live_list(&c.call("pty_list", json!({})).await.ok()?).len()
    } else {
        0
    };
    Some(live_ptys(&info, from_list))
}

/// Ask the local daemon to exit (its terminals end); `start`'s loop reconnects to a fresh one
/// from the installed CLI. With the debug fake only the fake state is cleared.
async fn restart_local(app: &AppHandle, hub: &HostHub) {
    {
        let mut g = hub.ctl.lock();
        g.attempted = false;
        g.choice = Choice::Ask;
        g.prompt_pending = false;
    }
    #[cfg(debug_assertions)]
    if hub.fake.lock().take().is_some() {
        hub.publish(app, HostState::fake_current());
        let _ = app.emit("host://reconnected", json!({"host": LOCAL}));
        return;
    }
    let mut s = hub.ctl.lock().state.clone();
    if let Some(s) = s.as_mut() {
        s.status = "restarting";
        s.idle_armed = false;
    }
    if let Some(s) = s {
        hub.publish(app, s);
    }
    // Also when there is no client: a wedged daemon is retired by `host_restart_force`.
    {
        let mut g = hub.ctl.lock();
        if let Some(pid) = g.served.as_ref().map(|s| s.pid) {
            g.expect_exit(pid);
        }
    }
    if let Some(c) = hub.clients.read().await.get(LOCAL).cloned() {
        let _ = c.call("shutdown", json!({})).await;
    }
}

/// Armed "restart when idle": restart the moment no terminal runs. Polls every [`IDLE_POLL`]
/// and on every pty exit. Runs for the whole session.
fn spawn_idle_watch(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let hub = app.state::<Arc<HostHub>>().inner().clone();
        loop {
            let woken = hub.ptys_changed.notified();
            let _ = tokio::time::timeout(IDLE_POLL, woken).await;
            let armed = hub.ctl.lock().state.as_ref().is_some_and(|s| s.idle_armed);
            if armed && live_now(&hub).await == Some(0) {
                restart_local(&app, &hub).await;
            }
        }
    });
}

/// App is quitting: an armed "restart when idle" with no terminal left ends the old host now,
/// so the next launch starts a current one. Terminals are never ended here.
pub fn on_exit(app: &AppHandle) {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    if !hub.ctl.lock().state.as_ref().is_some_and(|s| s.idle_armed) {
        return;
    }
    #[cfg(debug_assertions)]
    if hub.fake.lock().is_some() {
        return;
    }
    tauri::async_runtime::block_on(async {
        if live_now(&hub).await == Some(0)
            && let Some(c) = hub.clients.read().await.get(LOCAL).cloned()
        {
            let _ =
                tokio::time::timeout(Duration::from_secs(2), c.call("shutdown", json!({}))).await;
        }
    });
}

/// Connect to the local hostd (starting it if needed) and keep it alive.
pub fn start(app: &AppHandle) {
    #[cfg(debug_assertions)]
    {
        let hub = app.state::<Arc<HostHub>>();
        *hub.fake.lock() = Fake::from_env();
    }
    spawn_idle_watch(app);
    let mut silent = app.state::<Arc<HostHub>>().silent.subscribe();
    let to = app.clone();
    tauri::async_runtime::spawn(async move {
        while silent.changed().await.is_ok() {
            let hosts = silent.borrow_and_update().clone();
            let _ = to.emit("host://silent", hosts);
        }
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let hub = app.state::<Arc<HostHub>>().inner().clone();
        let mut backoff = Duration::from_secs(1);
        loop {
            // The first call may wait for the login-shell probe (rc files): never on the async executor.
            let bin = match tauri::async_runtime::spawn_blocking(crate::cmds::atlas_bin_checked)
                .await
                .map_err(|e| atlas_host::client::CallError::msg(e.to_string()))
                .and_then(|r| r)
            {
                Ok(b) => b,
                Err(e) => {
                    let fail = HostFail::from_error(&e);
                    crate::diag::incident("start-failed", &fail.to_string());
                    let _ = app.emit("host://error", fail.payload());
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            };
            // A daemon that holds the lock but refuses this app is about to be replaced by
            // `ensure_local`: say so (its terminals end), so the report explains the loss.
            if let Some(pid) =
                atlas_host::client::unusable_hostd_pid(&atlas_host::paths::base()).await
            {
                // Said below as "restarted": not a second incident when the app connects to its replacement.
                hub.ctl.lock().expect_exit(u64::from(pid));
                crate::diag::incident(
                    "restarted",
                    &format!(
                        "terminal host pid {pid} did not accept this app; replaced it (its terminals ended)"
                    ),
                );
            }
            match atlas_host::client::ensure_local(&bin, "desktop").await {
                Ok(c) => {
                    // Every (re)connect is reconciled; the loop guard in `plan` keeps an
                    // installed CLI older than the app from looping.
                    match reconcile(&app, &hub, &c, &bin).await {
                        Outcome::Serve => {}
                        Outcome::Reconnect => {
                            // Replaced: drop this connection and connect to the new daemon
                            // (`serve_client` then emits `host://reconnected`).
                            drop(c);
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            continue;
                        }
                        Outcome::Degraded(why) => {
                            report_unreachable(&app, &hub, LOCAL, &why);
                            drop(c);
                            tokio::time::sleep(backoff).await;
                            backoff = (backoff * 2).min(Duration::from_secs(10));
                            continue;
                        }
                    }
                    hub.ctl.lock().last_error = None;
                    verify_upgrade(&app, &hub);
                    let since = tokio::time::Instant::now();
                    serve_client(&app, LOCAL, c).await;
                    // A host that drops the app right after the handshake must not be reconnected in a tight loop.
                    let (wait, next) = reconnect_pause(since.elapsed(), backoff);
                    backoff = next;
                    tokio::time::sleep(wait).await;
                }
                Err(e) => {
                    // One incident per outage, not one per retry.
                    report_unreachable(&app, &hub, LOCAL, &format!("{e:#}"));
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                }
            }
        }
    });
}

/// Debug only (`ATLAS_DEBUG_FAKE_HOST=proto1`, `ATLAS_DEBUG_FAKE_PTYS=<n>`): pretend the local
/// daemon is a 0.6.2 proto-1 host running `n` terminals, to exercise the prompt without
/// touching any real daemon. Restarting only clears this fake.
#[cfg(debug_assertions)]
struct Fake {
    ptys: Vec<HostPty>,
}

#[cfg(debug_assertions)]
impl Fake {
    fn from_env() -> Option<Self> {
        if std::env::var("ATLAS_DEBUG_FAKE_HOST").ok()?.is_empty() {
            return None;
        }
        let n: usize = std::env::var("ATLAS_DEBUG_FAKE_PTYS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        const SAMPLES: [(&str, &str, &str); 4] = [
            ("zsh", "/Users/me/Projetos/atlas", "zsh"),
            (
                "bun run dev",
                "/Users/me/Projetos/analisa-ai/apps/web",
                "bun",
            ),
            (
                "claude",
                "/Users/me/Projetos/atlas/.worktrees/amber-fox",
                "claude",
            ),
            ("cargo watch -x test", "/Users/me/Projetos/atlas", "cargo"),
        ];
        let ptys = (0..n)
            .map(|i| {
                let (title, cwd, argv0) = SAMPLES[i % SAMPLES.len()];
                HostPty {
                    id: format!("fake-{i}"),
                    title: title.into(),
                    cwd: cwd.into(),
                    argv: vec![argv0.into()],
                }
            })
            .collect();
        Some(Self { ptys })
    }

    fn info(&self) -> Value {
        json!({"version": "0.6.2"})
    }

    fn list(&self) -> Value {
        let ptys: Vec<Value> = self
            .ptys
            .iter()
            .map(|p| json!({"pty": p.id, "title": p.title, "cwd": p.cwd, "argv": p.argv, "exited": null}))
            .collect();
        json!({"ptys": ptys})
    }
}

#[cfg(debug_assertions)]
impl HostState {
    /// The state after the fake host was "restarted": a current daemon, same path as a real one.
    fn fake_current() -> Self {
        let info = json!({"version": APP_VERSION, "proto": atlas_host::protocol::PROTO,
                          "caps": ["pty_attach_raw", "upgrade", "lsp", "agents"]});
        state_for(&info, vec![], Decision::Current, Choice::Ask)
    }
}

/// Merge the `pty_list` replies of every host (`host` added to each item). `None` = the host
/// is not connected. The local host must answer: an empty list from a host that could not be
/// asked would read as "every terminal is gone" (1.5.0-alpha.5), so that is an error and the
/// frontend keeps what it knew. A remote that fails is skipped; its tabs stay as they were.
fn merge_pty_lists(
    replies: Vec<(String, Option<Result<Value, HostFail>>)>,
) -> Result<Vec<Value>, HostFail> {
    let mut out = Vec::new();
    let mut local_answered = false;
    for (h, reply) in replies {
        match reply {
            Some(Ok(v)) => {
                local_answered |= h == LOCAL;
                for mut p in v["ptys"].as_array().cloned().unwrap_or_default() {
                    p["host"] = json!(h);
                    out.push(p);
                }
            }
            Some(Err(e)) if h == LOCAL => return Err(e),
            _ => {}
        }
    }
    if local_answered {
        Ok(out)
    } else {
        Err(unreachable(None))
    }
}

/// `pty_list` of every connected host, merged (`host` added to each item).
#[tauri::command]
pub async fn host_pty_list(hub: tauri::State<'_, Arc<HostHub>>) -> Result<Vec<Value>, HostFail> {
    let mut hosts: Vec<(String, Option<HostClient>)> = hub
        .clients
        .read()
        .await
        .iter()
        .map(|(k, v)| (k.clone(), Some(v.clone())))
        .collect();
    if !hosts.iter().any(|(h, _)| h == LOCAL) {
        hosts.push((LOCAL.into(), None));
    }
    let mut replies = Vec::new();
    for (h, c) in hosts {
        let reply = match c {
            Some(c) => Some(
                c.call("pty_list", json!({}))
                    .await
                    .map_err(|e| HostFail::from_error(&e)),
            ),
            None => None,
        };
        replies.push((h, reply));
    }
    let list = merge_pty_lists(replies)?;
    for p in &list {
        if let (Some(id), Some(h)) = (p["pty"].as_str(), p["host"].as_str()) {
            hub.pty_host.lock().insert(id.to_string(), h.to_string());
        }
    }
    Ok(list)
}

/// The hosts that are not answering right now; changes arrive as `host://silent`.
#[tauri::command]
pub fn host_silent(hub: tauri::State<'_, Arc<HostHub>>) -> std::collections::BTreeSet<String> {
    hub.silent.borrow().clone()
}

/// The reconciled state of the local terminal host, `null` before the first reconcile.
#[tauri::command]
pub fn host_status(hub: tauri::State<'_, Arc<HostHub>>) -> Option<HostState> {
    hub.ctl.lock().state.clone()
}

/// The webview is ready to ask: `true` once per raised prompt (the daemon was reconciled before
/// it listened, or the event arrived while it was reloading). Cleared on read.
#[tauri::command]
pub fn host_take_prompt(hub: tauri::State<'_, Arc<HostHub>>) -> bool {
    std::mem::take(&mut hub.ctl.lock().prompt_pending)
}

/// "Restart now": the user agreed to end the terminals. The host exits; `start`'s loop
/// reconnects to a fresh one from the installed CLI (`restarting` then `current`).
#[tauri::command]
pub async fn host_restart(
    app: AppHandle,
    hub: tauri::State<'_, Arc<HostHub>>,
) -> Result<(), String> {
    restart_local(&app, &hub).await;
    Ok(())
}

/// "Restart terminal host" from an error: works when the daemon answers (graceful shutdown) and
/// when it does not (a wedged one): it is retired by its exact pid (`retire_hostd`). Ends the terminals it hosts; the frontend asked first.
#[tauri::command]
pub async fn host_restart_force(
    app: AppHandle,
    hub: tauri::State<'_, Arc<HostHub>>,
) -> Result<(), String> {
    crate::diag::incident("restarted", "restart requested from the error toast");
    restart_local(&app, &hub).await;
    // A daemon that did not act on `shutdown` (wedged) is ended by its exact pid, which `ensure_in` no longer does
    // for one that is only unresponsive: the user asked for this.
    atlas_host::client::retire_hostd(&atlas_host::paths::base(), Duration::from_secs(2)).await;
    // Drop the dead client so the next call waits for the new daemon instead of failing on it.
    hub.set(LOCAL, None).await;
    Ok(())
}

/// Everything a bug report needs: versions of the app, the installed CLI and the running
/// terminal host, the OS and the redacted tails of the logs (`diag.rs`).
#[tauri::command]
pub async fn host_diagnostics(
    hub: tauri::State<'_, Arc<HostHub>>,
) -> Result<atlas_host::bundle::Diagnostics, String> {
    let info = match hub.clients.read().await.get(LOCAL).cloned() {
        Some(c) => tokio::time::timeout(Duration::from_secs(2), c.call("info", json!({})))
            .await
            .ok()
            .and_then(Result::ok),
        None => None,
    };
    let cli = match crate::cmds::atlas_bin() {
        Ok(bin) => crate::updates::cli_version(&bin).await,
        Err(_) => None,
    };
    let versions = atlas_host::bundle::Versions::from_info(APP_VERSION, cli, info.as_ref());
    // The probe runs bounded subprocess queries (package manager, coredumpctl): not on the runtime.
    tokio::task::spawn_blocking(move || crate::diag::build(&atlas_host::paths::base(), versions))
        .await
        .map_err(|e| format!("diagnostics probe failed: {e}"))
}

/// "Later": no prompt for the rest of this session (a new launch asks again); the chip stays.
#[tauri::command]
pub fn host_postpone(app: AppHandle, hub: tauri::State<'_, Arc<HostHub>>) {
    choose(&app, &hub, Choice::Later);
}

/// "Restart when idle": the host restarts the moment no terminal runs (or when the app
/// quits with none running).
#[tauri::command]
pub fn host_restart_when_idle(app: AppHandle, hub: tauri::State<'_, Arc<HostHub>>) {
    choose(&app, &hub, Choice::WhenIdle);
    hub.ptys_changed.notify_one();
}

/// Remember the user's choice and reflect it in the state at once.
fn choose(app: &AppHandle, hub: &HostHub, choice: Choice) {
    let state = {
        let mut g = hub.ctl.lock();
        g.choice = choice;
        g.prompt_pending = false;
        let Some(s) = g.state.as_mut() else { return };
        // Only a host that is waiting on the user changes; a current one ignores the choice.
        if s.status == "outdated" {
            s.deferred = choice == Choice::Later;
            s.idle_armed = choice == Choice::WhenIdle;
        }
        s.clone()
    };
    let _ = app.emit("host://status", state);
}

/// Generic passthrough to hostd (`pty_*`, `exec`, `fs_*`, `info`), routed by host. A `pty_attach`
/// answer's title is also sent as `pty_title`: a title the program set before this attach (PowerShell
/// sets it once, at start) was pushed while the app was not listening to that pty yet.
#[tauri::command]
pub async fn host_call(
    app: AppHandle,
    hub: tauri::State<'_, Arc<HostHub>>,
    cmd: String,
    args: Option<Value>,
) -> Result<Value, HostFail> {
    if cmd == "shutdown" {
        return Err("shutdown is not allowed from the app".into());
    }
    let args = args.unwrap_or_else(|| json!({}));
    let pty = (cmd == "pty_attach")
        .then(|| args["pty"].as_str().map(str::to_owned))
        .flatten();
    let out = if cmd == "pty_write" {
        hub.write_pty(args, |ev| drop(app.emit("host://event", ev)))
            .await?
    } else {
        hub.call_coded(&cmd, args).await?
    };
    if let Some(ev) = pty.and_then(|p| atlas_host::protocol::title_event(&p, &out)) {
        let _ = app.emit("host://event", ev);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crew_servers_memory_pressure_is_not_passed_on() {
        let pressure = json!({"ev": "machine_pressure", "state": "over"});
        assert!(about_this_computer(LOCAL, &pressure));
        assert!(!about_this_computer("crew:srv", &pressure));
        assert!(about_this_computer("crew:srv", &json!({"ev": "pty_exit"})));
    }

    fn old() -> Value {
        json!({"version": "0.6.2", "pid": 7})
    }

    fn pty(id: &str, exited: bool) -> Value {
        json!({"pty": id, "title": "zsh", "cwd": "/w", "argv": ["zsh", "-l"],
               "exited": if exited { json!({"code": 0}) } else { Value::Null }})
    }

    /// A hostd that says hello, then on its first `info` pushes `flood` output events and a `pty_exit` for `p1`
    /// BEFORE replying (same stream, so a client whose `info` returned has broadcast them all), and lists `p1`
    /// as exited in `pty_list`.
    async fn hostd_that_floods(flood: usize) -> (tempfile::TempDir, HostClient) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("h.sock");
        let listener = atlas_core::ipc::Listener::bind(&sock).unwrap();
        tokio::spawn(async move {
            let (r, mut w) = atlas_core::ipc::split(listener.accept().await.unwrap());
            let mut r = BufReader::new(r).lines();
            r.next_line().await.unwrap();
            w.write_all(b"{\"ok\":true}\n").await.unwrap();
            while let Ok(Some(line)) = r.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                let data = match v["cmd"].as_str() {
                    Some("info") => {
                        let mut out = String::new();
                        for _ in 0..flood {
                            out.push_str(
                                "{\"ev\":\"pty_output\",\"pty\":\"p1\",\"data\":\"eA==\"}\n",
                            );
                        }
                        out.push_str("{\"ev\":\"pty_exit\",\"pty\":\"p1\",\"code\":0}\n");
                        w.write_all(out.as_bytes()).await.unwrap();
                        json!({})
                    }
                    Some("pty_list") => json!({"ptys": [pty("p1", true)]}),
                    Some("crew_engine_login") => json!({"engine": "omp", "pty": "login1"}),
                    _ => json!({}),
                };
                let reply = json!({"id": v["id"], "ok": true, "data": data});
                w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            }
        });
        let c = HostClient::connect(&sock, "t", "test").await.unwrap();
        (tmp, c)
    }

    /// A hostd that stops answering after its hello: nothing until `awake` is set.
    async fn hostd_that_stalls(
        awake: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> (tempfile::TempDir, HostClient) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("h.sock");
        let listener = atlas_core::ipc::Listener::bind(&sock).unwrap();
        tokio::spawn(async move {
            let (r, mut w) = atlas_core::ipc::split(listener.accept().await.unwrap());
            let mut r = BufReader::new(r).lines();
            r.next_line().await.unwrap();
            w.write_all(b"{\"ok\":true}\n").await.unwrap();
            while let Ok(Some(line)) = r.next_line().await {
                if !awake.load(std::sync::atomic::Ordering::SeqCst) {
                    continue;
                }
                let v: Value = serde_json::from_str(&line).unwrap();
                let reply = json!({"id": v["id"], "ok": true, "data": {}});
                w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            }
        });
        let c = HostClient::connect(&sock, "t", "test").await.unwrap();
        (tmp, c)
    }

    // #1447: the editor showed hostd's English "did not answer" in every language (it had no code), and nothing told
    // the screens when the host answered again.
    #[tokio::test]
    async fn a_silent_host_is_said_with_a_code_and_the_app_hears_when_it_answers() {
        let awake = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (_tmp, c) = hostd_that_stalls(awake.clone()).await;
        let hub = HostHub::default();
        hub.clients.write().await.insert(LOCAL.into(), c);
        let mut silent = hub.silent.subscribe();
        tokio::time::pause(); // the call deadlines pass at once
        let e = hub
            .call_coded("fs_stat", json!({"path": "/x"}))
            .await
            .unwrap_err();
        assert!(
            matches!(&e, HostFail::Coded(c) if c.code == "hostd.unanswered"),
            "{e:?}"
        );
        assert!(silent.borrow_and_update().contains(LOCAL));
        awake.store(true, std::sync::atomic::Ordering::SeqCst);
        silent.wait_for(|s| s.is_empty()).await.unwrap();
    }

    /// A hostd frozen after its hello: it reads nothing until `awake`, then answers and hands on what was typed.
    /// `hang_up`: it dies instead.
    async fn hostd_that_freezes(
        mut awake: tokio::sync::watch::Receiver<bool>,
        hang_up: bool,
    ) -> (
        tempfile::TempDir,
        HostHub,
        tokio::sync::mpsc::UnboundedReceiver<String>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("h.sock");
        let listener = atlas_core::ipc::Listener::bind(&sock).unwrap();
        let (tx, typed) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let (r, mut w) = atlas_core::ipc::split(listener.accept().await.unwrap());
            let mut r = BufReader::new(r).lines();
            r.next_line().await.unwrap();
            w.write_all(b"{\"ok\":true}\n").await.unwrap();
            awake.wait_for(|on| *on).await.unwrap();
            if hang_up {
                return;
            }
            while let Ok(Some(line)) = r.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                if v["cmd"] == "pty_write" {
                    let _ = tx.send(v["args"]["data"].as_str().unwrap().to_string());
                }
                let reply = json!({"id": v["id"], "ok": true, "data": {}});
                w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            }
        });
        let c = HostClient::connect(&sock, "t", "test").await.unwrap();
        let hub = HostHub::default();
        hub.clients.write().await.insert(LOCAL.into(), c);
        (tmp, hub, typed)
    }

    // Seen in the real app: hostd stood still for 40 s, "b", "c" and "d" were typed, and only "b" reached the program:
    // the first key had no answer after 10 s, which counted as refused, and what waited behind it was thrown away.
    #[tokio::test]
    async fn keys_typed_while_the_host_stands_still_all_arrive_in_order_and_it_is_said() {
        let (wake, awake) = tokio::sync::watch::channel(false);
        let (_tmp, hub, mut typed) = hostd_that_freezes(awake, false).await;
        tokio::time::pause(); // the call deadlines pass at once
        let said = parking_lot::Mutex::new(Vec::new());
        for key in ["b", "c", "d"] {
            hub.write_pty(json!({"pty": "p", "data": key}), |ev| {
                assert_eq!(ev["pty"], "p");
                said.lock().push(ev["waiting"] == true);
                let _ = wake.send(true);
            })
            .await
            .unwrap();
            assert_eq!(typed.recv().await.as_deref(), Some(key));
        }
        assert_eq!(*said.lock(), [true, false]);
    }

    #[tokio::test]
    async fn keys_a_host_died_with_are_an_error() {
        let (wake, awake) = tokio::sync::watch::channel(false);
        let (_tmp, hub, _typed) = hostd_that_freezes(awake, true).await;
        tokio::time::pause();
        let e = hub
            .write_pty(json!({"pty": "p", "data": "b"}), |_| {
                let _ = wake.send(true);
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&e, HostFail::Coded(c) if c.code == UNANSWERED),
            "{e:?}"
        );
    }

    // The Connect terminal of a crew server's engine was blank and dead: `crew_engine_login` makes the pty on hostd, so the
    // hub never learned its host and routed `pty_stream`/`pty_write` to the local daemon ("unknown pty").
    #[tokio::test]
    async fn a_pty_handed_back_by_any_command_routes_to_the_host_that_made_it() {
        let hub = HostHub::default();
        let (_tmp, c) = hostd_that_floods(0).await;
        hub.set("ssh:box", Some(c)).await;
        let r = hub
            .call(
                "crew_engine_login",
                json!({"host": "ssh:box", "engine": "omp"}),
            )
            .await
            .unwrap();
        assert_eq!(r["pty"], "login1");
        assert_eq!(hub.route(&json!({"pty": "login1"})), "ssh:box");
        // A reply without a pty teaches nothing.
        hub.call("info", json!({"host": "ssh:box"})).await.unwrap();
        assert_eq!(hub.pty_host.lock().len(), 1);
    }

    // Opening the Crew while a crew server's tunnel was still coming up failed every first read with "still connecting;
    // try again", and the sidebar showed it with a Retry button on every launch. A call to a host that is connecting now
    // waits for that connection's outcome: served once it connects, or told the real reason when it fails.
    #[tokio::test]
    async fn a_call_to_a_connecting_remote_waits_for_it_and_is_served() {
        let hub = std::sync::Arc::new(HostHub::default());
        hub.remote_connecting("ssh:box");
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.client_coded("ssh:box").await.map(|_| ()) }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !waiting.is_finished(),
            "the call gave up while the host was connecting"
        );
        let (_tmp, c) = hostd_that_floods(0).await;
        hub.set("ssh:box", Some(c)).await;
        let got = tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("the waiting call was not woken by the connection")
            .unwrap();
        assert!(got.is_ok(), "{:?}", got.err());
    }

    #[tokio::test]
    async fn a_call_to_a_connecting_remote_that_fails_says_why() {
        let hub = std::sync::Arc::new(HostHub::default());
        hub.remote_connecting("ssh:box");
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.client_coded("ssh:box").await.err() }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        hub.set_remote_error("ssh:box", "connection refused");
        let err = tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("the waiting call was not woken by the failure")
            .unwrap()
            .expect("a failed connection must fail the call");
        let v = serde_json::to_value(err).unwrap();
        assert_eq!(v["code"], REMOTE_UNREACHABLE, "{v}");
        assert_eq!(v["args"]["why"], "connection refused", "{v}");
        // The sentence names the machine, not the routing key the registry files it under.
        assert_eq!(v["args"]["host"], "box", "{v}");
        assert_eq!(
            v["message"], "box is not reachable: connection refused",
            "{v}"
        );
    }

    #[tokio::test]
    async fn a_call_during_a_new_attempt_waits_instead_of_repeating_the_last_failure() {
        let hub = std::sync::Arc::new(HostHub::default());
        hub.remote_connecting("ssh:box");
        hub.set_remote_error("ssh:box", "connection refused");
        // The keep loop tries again after its backoff.
        hub.remote_connecting("ssh:box");
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.client_coded("ssh:box").await.map(|_| ()) }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !waiting.is_finished(),
            "the call was answered with the previous attempt's failure"
        );
        let (_tmp, c) = hostd_that_floods(0).await;
        hub.set("ssh:box", Some(c)).await;
        let got = tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(got.is_ok(), "{:?}", got.err());
    }

    #[tokio::test]
    async fn a_call_to_a_remote_nobody_is_connecting_is_refused_at_once() {
        let hub = HostHub::default();
        let started = std::time::Instant::now();
        let v = serde_json::to_value(hub.client_coded("ssh:other").await.err().unwrap()).unwrap();
        assert_eq!(v["code"], REMOTE_CONNECTING, "{v}");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "an unknown host must not be waited for"
        );
    }

    // Regression: #299. `serve_client` answered `RecvError::Lagged` with an `eprintln!` and went on: a
    // `pty_exit` among the dropped events left the terminal in the restart prompt (and the pty index) as
    // running until the next reconnect. The resync every lag now runs is the reconnect's own.
    #[tokio::test]
    async fn a_pty_exit_lost_to_event_lag_is_found_by_the_resync() {
        let (_tmp, c) = hostd_that_floods(5000).await;
        let mut rx = c.events();
        c.call("info", json!({})).await.unwrap();
        // 5000 events + the exit overflowed the 4096 slots: the receiver learns it lagged, not what it missed.
        assert!(matches!(
            rx.recv().await,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_))
        ));
        let hub = HostHub::default();
        let running = HostPty {
            id: "p1".into(),
            title: "zsh".into(),
            cwd: "/w".into(),
            argv: vec![],
        };
        hub.ctl.lock().state = Some(state_for(
            &json!({"version": APP_VERSION, "pid": 7}),
            vec![running],
            Decision::Current,
            Choice::Ask,
        ));

        let state = hub
            .sync_ptys(LOCAL, &c)
            .await
            .unwrap()
            .expect("the state changed: p1 is no longer running");
        assert!(state.ptys.is_empty());
        assert!(hub.ctl.lock().state.as_ref().unwrap().ptys.is_empty());
        // The pty is still routed to its host (it exists, exited): attach and reads keep working.
        assert_eq!(
            hub.pty_host.lock().get("p1").map(String::as_str),
            Some(LOCAL)
        );
    }

    // #299 review: every lag used to toast, record an incident, resync and rebuild the GPU terminals, which is the
    // load that causes the next lag. One action per window, the dropped events counted, the tail never lost.
    #[test]
    fn a_lag_storm_acts_once_per_window_and_never_loses_the_tail() {
        let t0 = std::time::Instant::now();
        let s = Duration::from_secs;
        let mut g = LagGate::new(s(5));
        assert_eq!(g.lagged(t0, 100), Some(100));
        assert_eq!(g.lagged(t0 + s(1), 50), None);
        assert_eq!(g.lagged(t0 + s(2), 25), None);
        // The deferred resync is due when the window closes, and carries what was lost since.
        assert_eq!(g.due(), Some(t0 + s(5)));
        assert_eq!(g.flush(t0 + s(4)), None);
        assert_eq!(g.flush(t0 + s(5)), Some(75));
        assert_eq!(g.due(), None);
        assert_eq!(g.flush(t0 + s(6)), None, "nothing deferred: nothing to do");
        // That action opened a new window.
        assert_eq!(g.lagged(t0 + s(7), 10), None);
        assert_eq!(g.lagged(t0 + s(10), 5), Some(15));
        // A lag long after the last one acts at once.
        assert_eq!(g.lagged(t0 + s(60), 1), Some(1));
    }

    #[test]
    fn only_running_terminals_are_listed_with_their_shape() {
        let l = live_list(&json!({"ptys": [pty("a", false), pty("b", true), {"title": "no id"}]}));
        assert_eq!(
            l,
            vec![HostPty {
                id: "a".into(),
                title: "zsh".into(),
                cwd: "/w".into(),
                argv: vec!["zsh".into(), "-l".into()],
            }]
        );
        assert!(live_list(&json!({})).is_empty());
    }

    #[test]
    fn state_serializes_camel_case_per_the_contract() {
        let s = state_for(&old(), vec![], Decision::Prompt, Choice::Ask);
        let v = serde_json::to_value(&s).unwrap();
        for k in [
            "status",
            "version",
            "proto",
            "caps",
            "appVersion",
            "skew",
            "ptys",
            "reason",
            "deferred",
            "idleArmed",
            "missing",
        ] {
            assert!(v.get(k).is_some(), "missing {k}");
        }
        assert_eq!(
            (v["status"].as_str(), v["skew"].as_str()),
            (Some("outdated"), Some("needsRestart"))
        );
        assert_eq!(v["proto"], 1, "a daemon that reports no proto is proto 1");
        assert_eq!(v["missing"], json!(atlas_host::upgrade::NEEDED));
        assert!(
            v["reason"]
                .as_str()
                .unwrap()
                .starts_with("Terminal host 0.6.2 is older than Atlas")
        );
    }

    #[test]
    fn status_and_skew_per_decision() {
        let t = |d, c| {
            let s = state_for(&old(), vec![], d, c);
            (s.status, s.skew, s.deferred, s.idle_armed)
        };
        assert_eq!(
            t(Decision::Upgrade, Choice::Ask),
            ("upgrading", "upgradable", false, false)
        );
        assert_eq!(
            t(Decision::RestartNow, Choice::Ask),
            ("restarting", "needsRestart", false, false)
        );
        assert_eq!(
            t(Decision::Prompt, Choice::Ask),
            ("outdated", "needsRestart", false, false)
        );
        assert_eq!(
            t(Decision::WaitIdle, Choice::WhenIdle),
            ("outdated", "needsRestart", false, true)
        );
        assert_eq!(
            t(Decision::Deferred, Choice::Later),
            ("outdated", "needsRestart", true, false)
        );
        // Only the version differs: calm, no nag, but the skew is still visible.
        assert_eq!(
            t(Decision::Passive, Choice::Ask),
            ("current", "needsRestart", false, false)
        );
    }

    #[test]
    fn a_current_host_has_no_reason_and_nothing_missing() {
        let info = json!({"version": APP_VERSION, "pid": 1, "proto": 2,
                          "caps": ["pty_attach_raw", "upgrade", "lsp", "agents"]});
        let s = state_for(&info, vec![], Decision::Current, Choice::Ask);
        assert_eq!((s.status, s.skew), ("current", "none"));
        assert!(s.reason.is_empty() && s.missing.is_empty());
        assert_eq!(s.proto, Some(2));
    }

    #[test]
    fn the_prompt_is_shown_once_per_daemon_and_only_when_asking() {
        assert!(should_prompt(Decision::Prompt, None, 7));
        assert!(!should_prompt(Decision::Prompt, Some(7), 7));
        assert!(
            should_prompt(Decision::Prompt, Some(7), 8),
            "a new daemon asks again"
        );
        for d in [
            Decision::WaitIdle,
            Decision::Deferred,
            Decision::Passive,
            Decision::Current,
        ] {
            assert!(!should_prompt(d, None, 7));
        }
    }

    #[test]
    fn a_replacement_is_tried_once_per_session() {
        let upgradeable = json!({"version": "0.6.2", "pid": 7,
                                 "caps": ["pty_attach_raw", "upgrade", "lsp", "agents"]});
        assert_eq!(plan(&upgradeable, 3, Choice::Ask, false), Decision::Upgrade);
        // Same daemon still there: the CLI cannot make it current, so it is only reported.
        assert_eq!(plan(&upgradeable, 3, Choice::Ask, true), Decision::Passive);
        // An empty host the restart did not replace must not be restarted in a loop either.
        assert_eq!(plan(&old(), 0, Choice::Ask, false), Decision::RestartNow);
        assert_eq!(plan(&old(), 0, Choice::Ask, true), Decision::Passive);
        // The daemon a handoff produced has a NEW pid and the CLI's version: still only reported.
        let product = json!({"version": "0.6.3", "pid": 8,
                             "caps": ["pty_attach_raw", "upgrade", "lsp", "agents"]});
        assert_eq!(plan(&product, 3, Choice::Ask, true), Decision::Passive);
    }

    #[test]
    fn a_failed_handoff_falls_back_to_the_user_path() {
        let info = json!({"version": "0.9.0", "pid": 7, "caps": ["pty_attach_raw", "upgrade"]});
        let stripped = without_upgrade(&info);
        assert_eq!(caps_of(&stripped), vec!["pty_attach_raw"]);
        assert_eq!(
            decide(&stripped, 2, APP_VERSION, Choice::Ask),
            Decision::Prompt
        );
    }

    #[test]
    fn choices_decide_what_a_blocked_host_does() {
        let d = |c| plan(&old(), 2, c, false);
        assert_eq!(d(Choice::Ask), Decision::Prompt);
        assert_eq!(d(Choice::WhenIdle), Decision::WaitIdle);
        assert_eq!(d(Choice::Later), Decision::Deferred);
    }

    /// Incident 1.5.0-alpha.5 (maintainer's `~/.atlas/hostd.log`: 11 consecutive
    /// `1.5.0-alpha.5 ... took over 2 pty(s)` lines within seconds of `atlas update`).
    /// The running app was still alpha.4 while the freshly installed CLI was alpha.5: every
    /// handoff produced a daemon at the CLI's version with a NEW pid, which `plan` (keyed on
    /// `(pid, version)`) treated as an unseen daemon, so it handed over again, forever; each
    /// handoff drops the connection, which is what the user saw as "hostd is not reachable"
    /// toasts and "Terminal is gone".
    ///
    /// Models the loop of `start()`: connect -> `plan` -> `upgrade` (new pid, CLI version) ->
    /// reconnect. A sane guard hands over at most once per app run for a given target version.
    #[test]
    fn an_app_older_than_the_installed_cli_does_not_hand_over_forever() {
        let cli_version = "9.9.9"; // the installed CLI; this app is APP_VERSION (older)
        assert_ne!(cli_version, APP_VERSION);
        let mut attempted = false;
        let mut pid = 100;
        let mut info = json!({"version": "0.0.1", "pid": pid,
                              "caps": ["pty_attach_raw", "upgrade", "lsp", "agents"], "live_ptys": 2});
        let mut handoffs = 0;
        for _ in 0..50 {
            match plan(&info, 2, Choice::Ask, attempted) {
                Decision::Upgrade => {
                    handoffs += 1;
                    attempted = true;
                    pid += 1;
                    info = json!({"version": cli_version, "pid": pid,
                                  "caps": ["pty_attach_raw", "upgrade", "lsp", "agents"], "live_ptys": 2});
                }
                _ => break,
            }
        }
        assert!(
            handoffs <= 1,
            "{handoffs} handoffs in a row: the daemon is replaced in a loop"
        );
    }

    /// Incident 1.5.0-alpha.5, "Terminal is gone": `host_pty_list` returned `[]` (no error) while
    /// the local client was absent (between a handoff's disconnect and the reconnect) or its
    /// `pty_list` failed, so the frontend replaced its terminal map with `{}` and showed every
    /// tab as gone, with a Restart that then called the same absent host.
    #[test]
    fn an_unreachable_local_host_is_an_error_not_an_empty_list() {
        let ok = |ptys: Value| Some(Ok(json!({"ptys": ptys})));
        // Local answered with nothing: a true empty list.
        assert_eq!(
            merge_pty_lists(vec![(LOCAL.into(), ok(json!([])))])
                .unwrap()
                .len(),
            0
        );
        // Local not connected at all.
        let e = merge_pty_lists(vec![]).unwrap_err();
        assert!(e.to_string().contains("not reachable"), "{e}");
        assert!(
            matches!(&e, HostFail::Coded(c) if c.code == UNREACHABLE),
            "{e:?}"
        );
        // Local connected but the call failed.
        let failed: Option<Result<Value, HostFail>> =
            Some(Err(HostFail::Text("hostd disconnected".into())));
        let e = merge_pty_lists(vec![(LOCAL.into(), failed)]).unwrap_err();
        assert!(e.to_string().contains("hostd disconnected"), "{e}");
    }

    #[test]
    fn a_remote_that_fails_does_not_hide_the_local_terminals() {
        let local = Some(Ok(json!({"ptys": [{"pty": "a"}]})));
        let remote: Option<Result<Value, HostFail>> = Some(Err(HostFail::Text("timeout".into())));
        let out = merge_pty_lists(vec![(LOCAL.into(), local), ("ssh:box".into(), remote)]).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["host"], LOCAL);
        assert_eq!(out[0]["pty"], "a");
    }

    /// The text of the toast: what happened and what to do, never a path to a log.
    #[test]
    fn the_unreachable_message_says_what_to_do_and_names_no_log_path() {
        let m = unreachable(None).to_string();
        assert!(m.contains("Restart terminal host"), "{m}");
        assert!(!m.contains("hostd.log") && !m.contains('~'), "{m}");
        let m = unreachable(Some("socket in use")).to_string();
        assert!(m.contains("socket in use"), "{m}");
    }

    /// A rejection of `host_call` is a plain string for what every rejection was before (hostd's or the OS's own
    /// text) and an object `{code, args, message}` only for a failure the webview writes its own sentence for.
    #[test]
    fn a_rejection_is_a_string_unless_it_has_a_code() {
        let text = serde_json::to_value(HostFail::Text("no such file".into())).unwrap();
        assert_eq!(text, json!("no such file"));
        let coded = serde_json::to_value(unreachable(Some("socket in use"))).unwrap();
        assert_eq!(coded["code"], UNREACHABLE);
        assert_eq!(coded["args"], json!({"why": "socket in use"}));
        assert!(
            coded["message"]
                .as_str()
                .unwrap()
                .contains("(socket in use)")
        );
        // `?` into a command that returns `String` keeps the English every caller printed.
        let s: String = unreachable(None).into();
        assert!(s.starts_with("Terminal host not reachable."), "{s}");
    }

    /// A client error carries its code through the chain `hub.call` wraps it in; one without a code stays text.
    #[test]
    fn a_coded_client_error_keeps_its_code_and_the_whole_english_chain() {
        let e = atlas_host::client::CallError::new(Coded::new(
            atlas_host::client::DISCONNECTED,
            json!({}),
            "hostd disconnected",
        ))
        .context("while listing");
        let f = HostFail::from_error(&e);
        assert!(
            matches!(&f, HostFail::Coded(c) if c.code == "hostd.disconnected"),
            "{f:?}"
        );
        assert_eq!(f.to_string(), "while listing: hostd disconnected");
        let plain = HostFail::from_error(&atlas_host::client::CallError::msg("boom"));
        assert_eq!(plain, HostFail::Text("boom".into()));
    }

    fn older_host() -> Value {
        json!({"version": "0.6.2"})
    }

    /// The keys a webview from before the codes reads from `host://status`, `host://toast` and a rejection are all
    /// still there with the same types: the codes only add keys.
    #[test]
    fn the_new_keys_are_additive_to_what_an_older_webview_reads() {
        let s = state_for(&older_host(), vec![], Decision::Prompt, Choice::Ask);
        let v = serde_json::to_value(&s).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let before = [
            "appVersion",
            "caps",
            "deferred",
            "idleArmed",
            "missing",
            "proto",
            "ptys",
            "reason",
            "skew",
            "status",
            "version",
        ];
        let mut expected: Vec<&str> = before.to_vec();
        expected.extend(["reasonArgs", "reasonCode"]);
        expected.sort_unstable();
        assert_eq!(keys, expected);
        assert!(
            v["reason"]
                .as_str()
                .unwrap()
                .starts_with("Terminal host 0.6.2 is older")
        );
        let t = events_dropped_toast();
        assert!(t["kind"].is_string() && t["text"].is_string());
    }

    /// Swaps the build's own version for a fixed one, so a release does not change the fixture.
    fn without_the_build_version(v: &Value) -> Value {
        serde_json::from_str(&v.to_string().replace(APP_VERSION, "9.9.9")).unwrap()
    }

    /// Contract with the webview: `apps/desktop/src/lib/__fixtures__/hostd-wire.json` is the REAL payload of every
    /// event and rejection this module sends that carries a `code` (each built by the function the module uses),
    /// next to the list of its codes, which `apps/desktop/src/lib/hostText.test.ts` renders from the catalog: one
    /// message per code, or the test fails. `UPDATE_FIXTURES=1` regenerates it.
    #[tokio::test]
    async fn hostd_wire_json_contract() {
        let full = ["pty_attach_raw", "upgrade", "lsp", "agents"];
        let status = [
            state_for(&older_host(), vec![], Decision::Prompt, Choice::Ask),
            state_for(
                &json!({"version": "1.0.0", "proto": 2, "caps": full}),
                vec![],
                Decision::Passive,
                Choice::Ask,
            ),
            state_for(
                &json!({"version": APP_VERSION, "proto": 2, "caps": full}),
                vec![],
                Decision::Current,
                Choice::Ask,
            ),
        ];
        let toasts = [upgraded_toast(), events_dropped_toast()];
        let errors = [
            unreachable(None).payload(),
            unreachable(Some("socket in use")).payload(),
            unanswered()
            .payload(),
            upgrade_failed(&atlas_host::client::CallError::msg(
                "takeover failed; the old host keeps running: the new hostd did not connect in time",
            ))
            .payload(),
            HostFail::Text("some other failure".into()).payload(),
        ];
        let hub = HostHub::default();
        hub.set_remote_error("ssh:box", "connection refused");
        let rejections = [
            serde_json::to_value(unreachable(Some("socket in use"))).unwrap(),
            serde_json::to_value(hub.client_coded("ssh:box").await.err().unwrap()).unwrap(),
            serde_json::to_value(hub.client_coded("ssh:other").await.err().unwrap()).unwrap(),
            serde_json::to_value(HostFail::Text("no such file".into())).unwrap(),
        ];

        // Every code this module declares has a sample in the fixture.
        let seen: Vec<&str> = status
            .iter()
            .filter_map(|s| (!s.reason_code.is_empty()).then_some(s.reason_code.as_str()))
            .chain(toasts.iter().filter_map(|t| t["code"].as_str()))
            .chain(
                errors
                    .iter()
                    .chain(rejections.iter())
                    .filter_map(|e| e["code"].as_str()),
            )
            .collect();
        for c in CODES {
            assert!(seen.contains(c), "no sample for the code {c}");
        }

        let value = without_the_build_version(&json!({
            "codes": CODES,
            "status": status,
            "toasts": toasts,
            "errors": errors,
            "rejections": rejections,
        }));
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/hostd-wire.json");
        let mut buf = Vec::new();
        let mut ser = serde_json::Serializer::with_formatter(
            &mut buf,
            serde_json::ser::PrettyFormatter::with_indent(b"\t"),
        );
        serde::Serialize::serialize(&value, &mut ser).unwrap();
        let fresh = String::from_utf8(buf).unwrap() + "\n";
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &fresh).unwrap();
        }
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("fixture missing: UPDATE_FIXTURES=1"),
        )
        .unwrap();
        assert_eq!(
            committed, value,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }

    /// Incident class: after `serve_client` returned, `start` went straight back to `ensure_local` with no pause and
    /// with the backoff reset by the connect. A daemon that accepts the app and then dies (or refuses it right after
    /// the handshake) made the app spawn, connect and drop in a tight loop: a core pinned, `host://reconnected` and
    /// `reattach_all` firing at the UI as fast as the machine allowed.
    #[test]
    fn a_connection_that_drops_at_once_backs_off_instead_of_spinning() {
        let one = Duration::from_secs(1);
        let mut b = one;
        let mut waits = vec![];
        for _ in 0..6 {
            let (wait, next) = reconnect_pause(Duration::from_millis(40), b);
            waits.push(wait);
            b = next;
        }
        assert_eq!(waits[0], one, "the very first drop already waits");
        assert!(waits.windows(2).all(|w| w[1] >= w[0]), "{waits:?}");
        assert_eq!(
            *waits.last().unwrap(),
            Duration::from_secs(10),
            "capped, never beyond"
        );
    }

    /// A session that lived for a while was a healthy one: its end is an ordinary reconnect (an update's handoff, a
    /// daemon restart), not part of a crash loop, so it comes back fast and the backoff starts over.
    #[test]
    fn a_long_session_that_ends_reconnects_quickly_and_resets_the_backoff() {
        let (wait, next) = reconnect_pause(Duration::from_secs(120), Duration::from_secs(10));
        assert!(wait <= Duration::from_millis(300), "{wait:?}");
        assert_eq!(next, Duration::from_secs(1));
    }

    /// The edge: exactly at the stability threshold counts as stable; one tick under does not.
    #[test]
    fn the_stability_threshold_is_a_clean_edge() {
        let b = Duration::from_secs(4);
        assert!(reconnect_pause(STABLE_AFTER, b).0 < b);
        assert!(reconnect_pause(STABLE_AFTER - Duration::from_millis(1), b).0 >= b);
    }

    fn served(pid: u64, clean: bool) -> Option<Served> {
        Some(Served { pid, clean })
    }

    // Regression: #276. A hostd that aborted and was respawned by `ensure_local` left nothing in app.log or the
    // report, so "my terminals vanished" had no trace. A daemon that ended without anyone asking is one incident.
    #[test]
    fn a_daemon_replaced_without_being_asked_to_leave_is_a_death() {
        assert_eq!(lost_hostd(served(10, false), 11), Some(10));
    }

    #[test]
    fn a_shutdown_an_upgrade_or_a_user_restart_is_not_a_death() {
        assert_eq!(lost_hostd(served(10, true), 11), None);
    }

    /// The same pid after a reconnect is a daemon that is alive (the connection dropped, not the daemon), the first
    /// connect has nothing to compare, and a daemon that reports no pid (proto 1, the debug fake) cannot be compared.
    #[test]
    fn nothing_is_reported_without_two_known_pids_that_differ() {
        assert_eq!(lost_hostd(served(10, false), 10), None);
        assert_eq!(lost_hostd(None, 10), None);
        assert_eq!(lost_hostd(served(0, false), 10), None);
        assert_eq!(lost_hostd(served(10, false), 0), None);
    }

    /// A crash loop is one incident per death, not per reconnect: reconnecting to the same pid says nothing, every
    /// new pid says one thing, and a clean restart in the middle costs none.
    #[test]
    fn a_reconnect_loop_reports_each_death_once() {
        let mut ctl = HostCtl::default();
        let mut deaths = vec![];
        for pid in [10, 10, 10, 11, 11, 12] {
            deaths.extend(ctl.connected(pid));
        }
        assert_eq!(deaths, [10, 11]);
        ctl.expect_exit(12);
        assert_eq!(ctl.connected(13), None, "the user's restart");
        assert_eq!(
            ctl.connected(14),
            Some(13),
            "and the next death counts again"
        );
    }

    /// `expect_exit` names the daemon being asked to leave: a restart of one daemon must not excuse the death of
    /// another, and a failed upgrade (the daemon keeps running) must not excuse its later death.
    #[test]
    fn an_expected_exit_excuses_only_that_daemon_and_only_until_it_is_withdrawn() {
        let mut ctl = HostCtl::default();
        ctl.connected(10);
        ctl.expect_exit(99);
        assert_eq!(ctl.connected(11), Some(10));
        ctl.expect_exit(11);
        ctl.withdraw_expected_exit();
        assert_eq!(ctl.connected(12), Some(11));
    }

    /// The silence itself, through the state `reconcile` and the restart commands drive: the daemon the app asked to
    /// leave (an upgrade, a shutdown, the user's Restart) is replaced without an incident, and a daemon that stayed
    /// after being asked (the restart did nothing) is not excused for the death after it.
    #[test]
    fn the_daemon_the_app_asked_to_leave_is_replaced_without_an_incident() {
        let mut ctl = HostCtl::default();
        ctl.connected(10);
        ctl.expect_exit(10);
        assert_eq!(ctl.connected(11), None, "handover or restart");
        ctl.expect_exit(11);
        assert_eq!(ctl.connected(11), None, "asked, but it stayed");
        assert_eq!(
            ctl.connected(12),
            Some(11),
            "its later death is not excused"
        );
    }

    #[test]
    fn the_incident_names_both_pids_and_the_crash_report_of_the_old_one() {
        let d = hostd_exit_detail(10, 11, Some("crash-1-10.toml"));
        assert!(d.contains("pid 10") && d.contains("pid 11"), "{d}");
        assert!(d.contains("crash-1-10.toml"), "{d}");
        assert!(
            !hostd_exit_detail(10, 11, None).contains("crash"),
            "no report, no mention"
        );
    }

    /// `crash-<unix_ms>-<pid>[-n].toml` (atlas-core): the pid is the old daemon's, never a longer pid that ends
    /// the same way, and the newest report wins.
    #[test]
    fn the_crash_report_is_found_by_the_exact_pid() {
        let tmp = tempfile::tempdir().unwrap();
        for f in [
            "crash-100-10.toml",
            "crash-200-10-1.toml",
            "crash-300-110.toml",
            "crash-400-7.toml",
            "notes.txt",
        ] {
            std::fs::write(tmp.path().join(f), "").unwrap();
        }
        assert_eq!(
            crash_report_of(tmp.path(), 10).as_deref(),
            Some("crash-200-10-1.toml")
        );
        assert_eq!(crash_report_of(tmp.path(), 1), None);
        assert_eq!(crash_report_of(&tmp.path().join("missing"), 10), None);
    }

    /// #318: a hostd that died of SIGSEGV leaves `crash-native-<ms>-<pid>.toml`; the exit incident must name it like
    /// a panic report (the newest of both wins).
    #[test]
    fn a_native_crash_report_of_the_old_daemon_is_found_too() {
        let tmp = tempfile::tempdir().unwrap();
        for f in [
            "crash-100-10.toml",
            "crash-native-200-10.toml",
            "crash-native-300-11.toml",
        ] {
            std::fs::write(tmp.path().join(f), "").unwrap();
        }
        assert_eq!(
            crash_report_of(tmp.path(), 10).as_deref(),
            Some("crash-native-200-10.toml")
        );
    }

    /// A real client against a real socket whose daemon is killed mid-session (it vanishes without a goodbye),
    /// then a new daemon with another pid: exactly the sequence `start` goes through, one death reported.
    #[tokio::test]
    async fn killing_the_daemon_mid_session_yields_one_death_on_the_next_connect() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        async fn daemon(pid: u64) -> (tempfile::TempDir, tokio::task::JoinHandle<()>, HostClient) {
            let tmp = tempfile::tempdir().unwrap();
            let sock = tmp.path().join("h.sock");
            let listener = atlas_core::ipc::Listener::bind(&sock).unwrap();
            let task = tokio::spawn(async move {
                let (r, mut w) = atlas_core::ipc::split(listener.accept().await.unwrap());
                let mut r = BufReader::new(r).lines();
                r.next_line().await.unwrap();
                w.write_all(b"{\"ok\":true}\n").await.unwrap();
                while let Ok(Some(line)) = r.next_line().await {
                    let v: Value = serde_json::from_str(&line).unwrap();
                    let reply = json!({"id": v["id"], "ok": true, "data": {"pid": pid}});
                    w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                }
            });
            let c = HostClient::connect(&sock, "t", "test").await.unwrap();
            (tmp, task, c)
        }
        let mut ctl = HostCtl::default();
        let (_a, killed, first) = daemon(4242).await;
        let pid = first.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap();
        assert_eq!(ctl.connected(pid), None);
        // SIGKILL: the socket closes, nothing was said.
        killed.abort();
        let _ = killed.await;
        tokio::time::timeout(atlas_core::scaling::HANG, first.closed())
            .await
            .unwrap();
        let (_b, _task, second) = daemon(4243).await;
        let pid = second.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap();
        assert_eq!(ctl.connected(pid), Some(4242));
        assert_eq!(ctl.connected(pid), None, "once");
    }
}
