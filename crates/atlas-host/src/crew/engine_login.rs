//! Signing the engines in on a crew server, from a phone: `crew_engine_login` and `crew_engine_status`.
//!
//! A crewmate's engine (claude, codex, omp, opencode) is the crew user's own CLI login. When it expires the
//! crew server cannot work, and with no PC on nobody could sign it in again. [`login`] opens a terminal as the
//! crew user that runs ONLY the engine's login command (the phone attaches with its terminal screen), and
//! [`status`] says per engine whether it is signed in. A task that fails with the engine's own auth error
//! flips it to `needs_signin` at once ([`note_task_failure`]) and a `crew_engine_auth` push tells the clients.
//!
//! [`ENGINES`] is the one table: the allowlist (the security boundary, a phone with the `Act` scope can start
//! nothing else), the login and status argv, and the strings each CLI prints when its sign-in is gone.
//! Sources (read 2026-11-14):
//! - claude: `claude auth login`, `claude auth status --json` (exit 1 when logged out): code.claude.com/docs/en/cli-reference;
//!   errors: code.claude.com/docs/en/errors ("Not logged in · Please run /login", "Login expired · Please run /login",
//!   "OAuth token has expired", "Invalid API key").
//! - codex: `codex login --device-auth` (no browser on the server: a code to enter on the phone) and
//!   `codex login status` (`Not logged in` on stderr): openai/codex codex-rs/cli/src/main.rs and login.rs;
//!   errors: codex-rs/login/src/auth/manager.rs ("Your access token could not be refreshed ... Please log out and
//!   sign in again.").
//! - omp: `omp login` (the terminal counterpart of `/login`, a provider picker) and `omp models --json`
//!   (the models usable now, so an env-key setup counts; `omp auth export` listed stored credentials only): omp.sh/docs, can1357/oh-my-pi docs/providers.md; errors: packages/ai `NoApiKeyError`
//!   ("No API key for provider: X") and its auth-failure pattern.
//! - opencode: `opencode auth login` and `opencode auth list`: opencode.ai/docs/cli/providers; errors:
//!   `ProviderAuthError` (packages/schema/src/v1/session.ts).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::protocol::{Mode, PtyCreate, Scope};
use crate::pty::Session;
use crate::server::Hub;

use atlas_core::sys::CommandExt;

use super::engine_accounts::{Account, DEFAULT, Kind};
use super::proc::run_bounded;

/// One engine CLI the crew can sign in.
pub(crate) struct Engine {
    pub id: &'static str,
    /// The terminal command of the sign-in (the whole argv, never extended by a client).
    pub login: &'static [&'static str],
    /// Exit 0 = signed in. omp and opencode have no such exit code: see [`signed_in_output`].
    pub status: &'static [&'static str],
    /// Case-insensitive fragments of what the engine says when its sign-in is gone.
    signatures: &'static [&'static str],
    /// Case-insensitive fragments of the interactive screen an engine opens, in a terminal, when it is not signed in
    /// (its first-run wizard or its login picker): it then waits for keys and never sends an event ([`on_login_screen`]).
    prompts: &'static [&'static str],
    /// How the CLI is pointed at one account's credentials (`engine_accounts`, #1266); `None`: it takes one sign-in only
    /// (omp and opencode take a key for any of many providers, which is what their own `login` picks).
    pub accounts: Option<AccountSupport>,
}

/// How an engine CLI is pointed at the credentials of one account (`engine_accounts`).
pub(crate) struct AccountSupport {
    /// The variable that moves the CLI's configuration and sign-in to a directory of its own.
    pub config_env: &'static str,
    /// The directory's name inside an account's folder.
    pub folder: &'static str,
    /// The variables an API key is given in.
    pub key_env: &'static [&'static str],
    /// Which provider checks an API key when it is added.
    pub key_check: super::engine_accounts::KeyCheck,
}

pub(crate) const ENGINES: &[Engine] = &[
    Engine {
        id: "claude",
        login: &["claude", "auth", "login"],
        status: &["claude", "auth", "status", "--json"],
        signatures: &[
            "please run /login",
            "not logged in",
            "login expired",
            "oauth token has expired",
            "oauth token revoked",
            "invalid api key",
            "invalid authentication credentials",
        ],
        prompts: &[
            "select login method",
            "choose the text style",
            "please run /login",
        ],
        accounts: Some(AccountSupport {
            config_env: "CLAUDE_CONFIG_DIR",
            folder: "claude",
            key_env: &["ANTHROPIC_API_KEY"],
            key_check: super::engine_accounts::KeyCheck::Anthropic,
        }),
    },
    Engine {
        id: "codex",
        login: &["codex", "login", "--device-auth"],
        status: &["codex", "login", "status"],
        signatures: &[
            "please log out and sign in again",
            "please sign in again",
            "not logged in",
            "refresh token",
        ],
        prompts: &["sign in with chatgpt"],
        accounts: Some(AccountSupport {
            config_env: "CODEX_HOME",
            folder: "codex",
            key_env: &["CODEX_API_KEY", "OPENAI_API_KEY"],
            key_check: super::engine_accounts::KeyCheck::OpenAi,
        }),
    },
    Engine {
        id: "omp",
        login: &["omp", "login"],
        status: &["omp", "models", "--json"],
        signatures: &[
            "no api key for provider",
            "no api key available",
            "run /login",
        ],
        // omp's first-run wizard ("Setup step 1 of 6 / Sign in to your providers / Select provider to login").
        prompts: &["sign in to your providers", "select provider to login"],
        accounts: None,
    },
    Engine {
        id: "opencode",
        login: &["opencode", "auth", "login"],
        status: &["opencode", "auth", "list"],
        signatures: &["providerautherror", "unauthorized", "api key is missing"],
        prompts: &[],
        accounts: None,
    },
];

pub(crate) fn find(id: &str) -> Option<&'static Engine> {
    ENGINES.iter().find(|e| e.id == id)
}

/// Whether `text` (a failed task's error) is `engine` saying its sign-in is gone. Only that engine's own
/// signatures count: another failure never flips a sign-in, and one engine's text says nothing of another's.
pub(crate) fn is_auth_error(engine: &str, text: &str) -> bool {
    let Some(e) = find(engine) else { return false };
    let low = text.to_lowercase();
    // The engine module prefixes its failures with its own name (`claude: agent error: ...`).
    if let Some((who, _)) = low.split_once(':')
        && ENGINES.iter().any(|o| o.id == who)
        && who != engine
    {
        return false;
    }
    e.signatures.iter().any(|s| low.contains(s))
}

/// Whether `screen` (the text of an engine's terminal) is `engine` waiting for its sign-in: its first-run wizard or its
/// login picker. Only that engine's own screens count.
///
/// Compared without whitespace on both sides: a TUI draws its words with cursor moves instead of spaces, so the text read off
/// the pty can be "choosethetextstyle…".
pub(crate) fn on_login_screen(engine: &str, screen: &str) -> bool {
    let Some(e) = find(engine) else { return false };
    let squash = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let low = squash(screen);
    e.prompts.iter().any(|p| low.contains(&squash(p)))
}

/// `Task::error_code` of a task that did not start because its engine is not signed in on this server.
pub(crate) const NEEDS_SIGNIN: &str = "crew.engine.needs_signin";
/// `Task::error_code` of a task that did not start because its engine is not installed on this server.
pub(crate) const NOT_INSTALLED: &str = "crew.engine.not_installed";

/// How long a positive answer of the pre-start check is trusted: every task would otherwise run the engine's status
/// command (up to 20 s) before it starts. A task that fails with the engine's own auth error drops it at once
/// ([`EngineAuth::flip`]), and a negative answer is never kept.
const READY_TTL: Duration = Duration::from_secs(60);

/// Whether the status command's output says signed in, for the engines whose exit code does not.
pub(crate) fn signed_in_output(engine: &str, stdout: &str) -> bool {
    match engine {
        // `omp models --json` lists the models the omp can use right now: the ones of a provider it has a key for, stored
        // (OAuth, `omp login`) or in the environment (`OPENROUTER_API_KEY`). `apple/on-device` is listed with no key at all
        // (macOS), so it is not a sign-in.
        "omp" => serde_json::from_str::<Value>(stdout).is_ok_and(|v| {
            v["models"].as_array().is_some_and(|ms| {
                ms.iter()
                    .any(|m| m["provider"].as_str().is_some_and(|p| p != "apple"))
            })
        }),
        // `opencode auth list` ends with "N credentials" (0 when none).
        "opencode" => {
            let t = stdout.trim();
            !t.is_empty() && !t.contains("0 credentials")
        }
        _ => true,
    }
}

/// Whose sign-in: the crew user's (`None`), or one crewmate's when crewmates run as their own Linux users
/// (each has its own `$HOME`, so its own sign-in). Every map below is keyed by it and the engine.
type Subject<'a> = Option<&'a str>;

/// Which account of the engine: the default sign-in (`engine_accounts::DEFAULT`), or an added account's id.
type AccountId<'a> = &'a str;

fn key(subject: Subject<'_>, engine: &str, account: AccountId<'_>) -> String {
    // Crewmate ids, engine ids and account ids never contain a unit separator, so the triple is unambiguous.
    format!("{}\u{1f}{engine}\u{1f}{account}", subject.unwrap_or(""))
}

/// What the crew knows of each engine's sign-in. `reason` is the failure that flipped it, for the settings row.
#[derive(Default)]
pub(crate) struct EngineAuth {
    flipped: parking_lot::Mutex<BTreeMap<String, String>>,
    /// When each engine last answered `signed_in` to the pre-start check ([`gate`]).
    ready: parking_lot::Mutex<BTreeMap<String, std::time::Instant>>,
}

impl EngineAuth {
    fn flip(
        &self,
        subject: Subject<'_>,
        engine: &str,
        account: AccountId<'_>,
        reason: &str,
    ) -> bool {
        self.ready.lock().remove(&key(subject, engine, account));
        self.flipped
            .lock()
            .insert(
                key(subject, engine, account),
                reason.chars().take(300).collect(),
            )
            .is_none()
    }

    fn clear(&self, subject: Subject<'_>, engine: &str, account: AccountId<'_>) {
        self.flipped.lock().remove(&key(subject, engine, account));
    }

    fn reason(&self, subject: Subject<'_>, engine: &str, account: AccountId<'_>) -> Option<String> {
        self.flipped
            .lock()
            .get(&key(subject, engine, account))
            .cloned()
    }
}

/// How a sign-in of `subject` is reached: where its terminal and its status command run. The crew user's
/// run as hostd's own user; a crewmate's on an isolated server run as that crewmate through the helper.
struct Reach {
    /// `None` for the crew user.
    ctx: Option<crate::crew::runner::isolation::Ctx>,
}

impl Reach {
    /// `crewmate` names a crewmate whose sign-in is meant. It must run as its own Linux user: on any other
    /// server there is one sign-in (the crew user's) and answering for a "crewmate" with it would sign the
    /// wrong account in.
    fn of(hub: &Hub, crewmate: Option<&str>) -> Result<Self, String> {
        let Some(id) = crewmate else {
            return Ok(Self { ctx: None });
        };
        if hub.crew.store.isolation().is_none() {
            return Err(
                "engines are signed in per crewmate only on a server where crewmates run as their own Linux user \
                 (atlas crew install sets that up); here there is one sign-in, the crew user's"
                    .into(),
            );
        }
        if hub.crew.store.isolated(id).is_none() {
            return Err(format!("{id:?} is not a crewmate id"));
        }
        if hub.crew.store.load_crewmate(id).is_err() {
            return Err(format!("no crewmate {id:?}"));
        }
        Ok(Self {
            ctx: Some(crate::crew::runner::isolation::Ctx::of(hub, id)),
        })
    }

    fn isolated(&self) -> Option<&crate::crew::spawn::layout::Isolated> {
        self.ctx.as_ref().and_then(|c| c.isolated())
    }
}

/// The directories the engine CLIs live in for the crew user, in the order every ssh call to a crew server puts
/// them (`atlas_core::ssh::PATH_EXPORT`, the one list: the desktop check, the CLI's `crew login`, the install).
/// Read from that string so hostd has no second copy of it: each `$HOME/<dir>` entry, relative to `$HOME`.
fn user_bins() -> Vec<&'static str> {
    atlas_core::ssh::PATH_EXPORT
        .split(':')
        .filter_map(|e| e.trim_start_matches(|c| c != '$').strip_prefix("$HOME/"))
        .map(|d| d.trim_end_matches('"'))
        .collect()
}

/// `PATH` for an engine command: the user's bin directories first.
pub(crate) fn engine_path() -> std::ffi::OsString {
    #[cfg(all(test, unix))]
    if let Some(dir) = TEST_PATH.lock().clone() {
        // Only the fakes (and the system shell tools they use): a developer's real `codex` must not answer.
        let mut p = std::ffi::OsString::from(dir);
        p.push(":/usr/bin:/bin");
        return p;
    }
    let mut dirs: Vec<std::path::PathBuf> = vec![];
    let home = atlas_core::paths::home_dir();
    dirs.extend(user_bins().into_iter().map(|d| home.join(d)));
    dirs.extend(std::env::split_paths(&atlas_core::login_env::path_var()));
    std::env::join_paths(dirs).unwrap_or_else(|_| atlas_core::login_env::path_var())
}

#[cfg(all(test, unix))]
static TEST_PATH: parking_lot::Mutex<Option<std::path::PathBuf>> = parking_lot::Mutex::new(None);

/// Test-only: the directory that is the whole PATH of the engine CLIs (fake engines).
#[cfg(all(test, unix))]
pub(crate) fn set_test_path(dir: Option<std::path::PathBuf>) {
    *TEST_PATH.lock() = dir;
}

/// [`set_test_path`] for the length of a test: the override ends when this is dropped, so a test that panics
/// (or just ends) never leaves its fake engines on the PATH of the next one.
#[cfg(all(test, unix))]
pub(crate) struct TestPath;

#[cfg(all(test, unix))]
impl TestPath {
    pub(crate) fn set(dir: std::path::PathBuf) -> Self {
        set_test_path(Some(dir));
        Self
    }
}

#[cfg(all(test, unix))]
impl Drop for TestPath {
    fn drop(&mut self) {
        set_test_path(None);
    }
}

/// `CrewEngineLogin`: a terminal that runs only `engine`'s login command, as the crew user (hostd's own user).
/// The reply is `{engine, pty}`; the phone attaches with the terminal screen and types the code or the answers
/// itself. Audited as `engine_login_started`: who asked and for which engine (and account), never what is typed.
/// `account` is an added account of the engine (`engine_accounts`): its sign-in lands in the directory its turns read.
pub(crate) async fn login(
    hub: &Arc<Hub>,
    conn_id: u64,
    engine: &str,
    crewmate: Option<&str>,
    account: Option<&str>,
) -> Result<Value, String> {
    let e = find(engine).ok_or_else(|| format!("unknown engine {engine:?}"))?;
    let account = resolve(hub, e, account)?;
    if account.as_ref().is_some_and(|a| a.kind == Kind::ApiKey) {
        return Err(
            "an API key account has no sign-in terminal: remove it and add it again with the new key".into(),
        );
    }
    let reach = Reach::of(hub, crewmate)?;
    let mut env = BTreeMap::new();
    // As a crewmate the helper pins PATH, HOME and USER (a request cannot name them): the engine is found in
    // its pinned directories and signs in under the crewmate's own home.
    let cwd = match reach.isolated() {
        Some(iso) => {
            // The sign-in lands in the CODEX_HOME the turns read (`engine::codex_home`).
            if let Some((k, v)) = crate::crew::engine::codex_home::env_for(e.id, iso) {
                env.insert(k.to_string(), v);
            }
            iso.home()
        }
        None => {
            env.insert(
                "PATH".to_string(),
                engine_path().to_string_lossy().into_owned(),
            );
            atlas_core::paths::home_dir()
        }
    };
    if let Some(a) = &account {
        env.extend(hub.crew.engine_accounts.env_for(e, a, reach.isolated())?);
    }
    // No pane key: this is a person's terminal, not an agent pane, so no hook reports it as a crewmate.
    let req = PtyCreate {
        cwd: cwd.to_string_lossy().into_owned(),
        argv: e.login.iter().map(|s| s.to_string()).collect(),
        env,
        cols: 80,
        rows: 24,
        scope: Scope::default(),
        title: Some(match &account {
            Some(a) => format!("sign in: {} ({})", e.id, a.label),
            None => format!("sign in: {}", e.id),
        }),
        mode: Mode::Pty,
    };
    let scroll = crate::paths::scrollback_dir(&hub.dir);
    let starting = hub.clone();
    let session = tokio::task::spawn_blocking(move || {
        // Registered under the gate, like every terminal (`server::start_session`).
        let _in_flight = starting.spawning.read();
        #[cfg(unix)]
        let spawned = Session::spawn_as(req, &scroll, reach.ctx.as_ref().and_then(|c| c.as_user()));
        #[cfg(not(unix))]
        let spawned = {
            let _ = &reach;
            Session::spawn(req, &scroll)
        };
        let session = spawned?;
        starting
            .sessions
            .lock()
            .insert(session.id.clone(), session.clone());
        anyhow::Ok(session)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))?;
    let pty = session.id.clone();
    reap_when_done(hub, &session);
    // Whether the sign-in worked is not read from the terminal: the next status read (the settings screen runs
    // one when it opens) asks the engine itself.
    hub.crew.audit.record(
        crewmate,
        "engine_login_started",
        match &account {
            Some(a) => json!({"engine": e.id, "account": a.id, "label": a.label, "by": hub.origin_of(conn_id)}),
            None => json!({"engine": e.id, "by": hub.origin_of(conn_id)}),
        },
    );
    Ok(
        json!({"engine": e.id, "pty": pty, "account": account.as_ref().map_or(DEFAULT, |a| a.id.as_str())}),
    )
}

/// The added account `id` names for `e`, or `None` for the default sign-in (no id, or `default`).
fn resolve(hub: &Hub, e: &Engine, id: Option<&str>) -> Result<Option<Account>, String> {
    let Some(id) = id.filter(|i| *i != DEFAULT) else {
        return Ok(None);
    };
    hub.crew
        .engine_accounts
        .get(id)
        .filter(|a| a.engine == e.id)
        .map(Some)
        .ok_or_else(|| format!("{} has no account {id:?}", e.id))
}

/// How long a finished sign-in terminal stays attachable: the phone still shows what the CLI said last
/// ("Successfully logged in", or why not) and can re-open it. Nobody has to `pty_kill` it.
const REAP_AFTER_EXIT: Duration = Duration::from_secs(10 * 60);

/// Remove the login terminal from the hub [`REAP_AFTER_EXIT`] after its program ends. The terminal screen only
/// detaches, so without this every sign-in (one is started per tap) would stay in `pty_list` until a restart.
/// Listens like a client that wants no output (`server::idle_agent_on_exit`).
fn reap_when_done(hub: &Hub, s: &std::sync::Arc<Session>) {
    let (tx, mut rx) = crate::pty::out_channel();
    s.attach(hub.fresh_conn_id(), tx, false, false);
    let (id, hub_ref) = (
        s.id.clone(),
        hub.crew.hub_arc().map(|h| std::sync::Arc::downgrade(&h)),
    );
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if line.contains(r#""ev":"pty_exit""#) {
                break;
            }
        }
        tokio::time::sleep(reap_after_exit()).await;
        if let Some(hub) = hub_ref.and_then(|h| h.upgrade())
            && let Some(s) = hub.sessions.lock().remove(&id)
        {
            s.remove_files();
        }
    });
}

fn reap_after_exit() -> Duration {
    #[cfg(all(test, unix))]
    if let Some(d) = *TEST_REAP.lock() {
        return d;
    }
    REAP_AFTER_EXIT
}

#[cfg(all(test, unix))]
static TEST_REAP: parking_lot::Mutex<Option<Duration>> = parking_lot::Mutex::new(None);

/// Test-only: a shortened [`REAP_AFTER_EXIT`].
#[cfg(all(test, unix))]
pub(crate) fn set_test_reap(d: Option<Duration>) {
    *TEST_REAP.lock() = d;
}

/// One engine's row of `crew_engine_status` for `account` (`None`: the default sign-in).
async fn probe(
    hub: &Hub,
    reach: &Reach,
    subject: Subject<'_>,
    e: &'static Engine,
    account: Option<&Account>,
    refresh: bool,
) -> Value {
    let id = account.map_or(DEFAULT, |a| a.id.as_str());
    let flipped = hub.crew.engine_auth.reason(subject, e.id, id);
    if !refresh {
        if let Some(reason) = flipped {
            return json!({"engine": e.id, "state": "needs_signin", "reason": reason});
        }
        if let Some(state) = hub
            .crew
            .engine_auth_seen
            .lock()
            .get(&key(subject, e.id, id))
        {
            return json!({"engine": e.id, "state": state});
        }
    }
    // The environment that points the CLI at the account; an account this crewmate cannot use says why.
    let env = match account {
        None => vec![],
        Some(a) => match hub.crew.engine_accounts.env_for(e, a, reach.isolated()) {
            Ok(env) => env,
            Err(why) => return json!({"engine": e.id, "state": "unknown", "reason": why}),
        },
    };
    // An API key account is signed in while hostd holds its key (it was checked when it was added): no process to ask.
    if account.is_some_and(|a| a.kind == Kind::ApiKey) {
        let held = account.is_some_and(|a| hub.crew.engine_accounts.key(&a.id).is_some());
        return remember(
            hub,
            subject,
            e,
            id,
            if held { "signed_in" } else { "needs_signin" },
            flipped,
        );
    }
    let outcome = match reach.ctx.as_ref().and_then(|c| c.isolated().map(|_| c)) {
        Some(ctx) => probe_as_crewmate(ctx, e, &env).await,
        None => probe_as_crew_user(e, &env).await,
    };
    let state = match outcome {
        Probe::NotInstalled => "not_installed",
        // Did not start or did not answer in time: the sign-in is not known either way.
        Probe::Unknown => "unknown",
        Probe::Ran(out) => {
            if out.success() && signed_in_output(e.id, &out.stdout) {
                hub.crew.engine_auth.clear(subject, e.id, id);
                "signed_in"
            } else {
                "needs_signin"
            }
        }
    };
    remember(hub, subject, e, id, state, flipped)
}

/// What running an engine's status command came to.
enum Probe {
    NotInstalled,
    Unknown,
    Ran(Ran),
}

/// A finished status command: its exit code and stdout.
struct Ran {
    code: Option<i32>,
    stdout: String,
}

impl Ran {
    fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// The crew user's own check: the engine on its PATH, run as hostd's user, with `env` (an account's) set.
async fn probe_as_crew_user(e: &'static Engine, env: &[(String, String)]) -> Probe {
    let path = engine_path();
    // Not on the engine PATH: nothing to sign in. Resolved here, not read from an OS error text (which differs
    // by platform and language), the way the terminal layer resolves a program.
    let Some(program) = atlas_core::paths::which_in(e.status[0], &path) else {
        return Probe::NotInstalled;
    };
    // tree-access: hostd's own engine binary for the sign-in, in the crew user's home, never a tree
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(&e.status[1..])
        .env("PATH", &path)
        .envs(env.iter().cloned());
    cmd.no_window();
    match run_bounded(&mut cmd, e.id, Duration::from_secs(20)).await {
        Err(_) => Probe::Unknown,
        Ok(out) => Probe::Ran(Ran {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        }),
    }
}

/// A crewmate's own check, through the helper as that user: the same `launch::output` an engine turn
/// takes, so the process is bounded and ended like one. The helper resolves the binary in its pinned
/// directories (a missing one is its "not found" refusal).
async fn probe_as_crewmate(
    ctx: &crate::crew::runner::isolation::Ctx,
    e: &'static Engine,
    env: &[(String, String)],
) -> Probe {
    use crate::crew::engine::launch;
    let Some(iso) = ctx.isolated() else {
        return Probe::Unknown;
    };
    let mut cmd = launch::Cmd::new(e.status[0], &iso.home().to_string_lossy());
    cmd.args(e.status[1..].iter().map(|s| s.to_string()));
    if let Some((k, v)) = crate::crew::engine::codex_home::env_for(e.id, iso) {
        cmd.env(k, v);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let cancel = crate::crew::engine::TurnCancel::new();
    let run = tokio::time::timeout(
        Duration::from_secs(20),
        launch::output(&ctx.exec(), cmd, &cancel, e.id),
    )
    .await;
    match run {
        Ok(Ok(out)) => Probe::Ran(Ran {
            code: out.code,
            stdout: out.stdout,
        }),
        // The helper's refusal for a binary it does not find reads "not found" in its reason.
        Ok(Err(err)) if err.contains("not found") => Probe::NotInstalled,
        Ok(Err(_)) | Err(_) => Probe::Unknown,
    }
}

/// Keep `state` as the last answer for `e` and build its row (`reason` only while a task's failure holds it).
fn remember(
    hub: &Hub,
    subject: Subject<'_>,
    e: &Engine,
    account: AccountId<'_>,
    state: &str,
    flipped: Option<String>,
) -> Value {
    hub.crew
        .engine_auth_seen
        .lock()
        .insert(key(subject, e.id, account), state.to_string());
    match (state, flipped) {
        ("needs_signin", Some(reason)) => json!({"engine": e.id, "state": state, "reason": reason}),
        _ => json!({"engine": e.id, "state": state}),
    }
}

/// A boxed future of `T`, so probes of different accounts are one list.
type Boxed<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Poll `futs` together and return their outputs in order (a slow status command does not hold the others).
pub(crate) async fn join_all<T>(
    futs: Vec<std::pin::Pin<Box<dyn Future<Output = T> + Send + '_>>>,
) -> Vec<T> {
    let mut futs: Vec<_> = futs.into_iter().map(|f| (f, None::<T>)).collect();
    std::future::poll_fn(move |cx| {
        let mut pending = false;
        for (f, out) in futs.iter_mut().filter(|(_, o)| o.is_none()) {
            match f.as_mut().poll(cx) {
                std::task::Poll::Ready(v) => *out = Some(v),
                std::task::Poll::Pending => pending = true,
            }
        }
        if pending {
            return std::task::Poll::Pending;
        }
        std::task::Poll::Ready(futs.iter_mut().filter_map(|(_, o)| o.take()).collect())
    })
    .await
}

/// One engine's row: the default sign-in's answer at the top (`state`, `reason`: what a client that does not know accounts
/// reads), and for an engine that takes accounts (`accounts_supported`) every account's own answer in `accounts`, the default
/// first. With `only_account` (an id) `state` and `accounts` are that account's alone.
async fn engine_row(
    hub: &Hub,
    reach: &Reach,
    subject: Subject<'_>,
    e: &'static Engine,
    only_account: Option<&str>,
    refresh: bool,
) -> Result<Value, String> {
    if e.accounts.is_none() {
        let mut row = probe(hub, reach, subject, e, None, refresh).await;
        row["accounts_supported"] = json!(false);
        return Ok(row);
    }
    let mut targets: Vec<Option<Account>> = vec![];
    match only_account {
        Some(id) => targets.push(resolve(hub, e, Some(id))?),
        None => {
            targets.push(None);
            targets.extend(hub.crew.engine_accounts.list(e.id).into_iter().map(Some));
        }
    }
    let rows = join_all(
        targets
            .iter()
            .map(|a| {
                Box::pin(probe(hub, reach, subject, e, a.as_ref(), refresh)) as Boxed<'_, Value>
            })
            .collect(),
    )
    .await;
    let now = crate::crew::budget::now();
    let views: Vec<Value> = targets
        .iter()
        .zip(&rows)
        .map(|(a, r)| {
            let (state, reason) = (
                r["state"].as_str().unwrap_or("unknown"),
                r["reason"].as_str(),
            );
            let id = a.as_ref().map_or(DEFAULT, |a| a.id.as_str());
            let hold = hub.crew.engine_accounts.hold_of(e.id, id, now);
            match a {
                Some(a) => super::engine_accounts::view(a, state, reason, hold.as_ref()),
                None => super::engine_accounts::default_view(state, reason, hold.as_ref()),
            }
        })
        .collect();
    let mut row = rows
        .into_iter()
        .next()
        .unwrap_or_else(|| json!({"engine": e.id, "state": "unknown"}));
    row["accounts_supported"] = json!(true);
    row["accounts"] = json!(views);
    Ok(row)
}

/// `CrewEngineStatus`: `{engines: [{engine, state, reason?, accounts_supported, accounts?}]}` with `state` one of `signed_in`,
/// `needs_signin`, `not_installed`, `unknown` (the check did not answer). `refresh` runs each engine's status command (bounded);
/// without it the last answer and what failed tasks reported are returned at once. With `crewmate` it is that
/// crewmate's own sign-in (see [`login`]). `only` names one engine to check, `account` one account of it. `isolated` says
/// whether crewmates run as their own Linux users here: then an account is signed in per crewmate (`crewmate`), never once.
pub(crate) async fn status(
    hub: &Hub,
    refresh: bool,
    crewmate: Option<&str>,
    only: Option<&str>,
    account: Option<&str>,
) -> Result<Value, String> {
    let reach = Reach::of(hub, crewmate)?;
    if let Some(id) = only {
        let e = find(id).ok_or_else(|| format!("{id:?} is not an engine"))?;
        let row = engine_row(hub, &reach, crewmate, e, account, refresh).await?;
        return Ok(json!({"engines": [row], "isolated": hub.crew.store.isolation().is_some()}));
    }
    // Run together: a slow `codex login status` does not hold the other probes.
    let rows = join_all(
        ENGINES
            .iter()
            .map(|e| {
                Box::pin(async {
                    engine_row(hub, &reach, crewmate, e, None, refresh)
                        .await
                        .unwrap_or_default()
                }) as Boxed<'_, Value>
            })
            .collect(),
    )
    .await;
    Ok(json!({"engines": rows, "isolated": hub.crew.store.isolation().is_some()}))
}

/// Whether `key` (an env variable name) is a credential `engine` itself reads. Claude and Codex read a fixed set; omp
/// and opencode take a key for any of their many providers, so any API key or token counts there, except a git host's
/// (a crewmate's `GITHUB_TOKEN` signs nothing in).
fn engine_credential(engine: &str, key: &str) -> bool {
    let k = key.to_uppercase();
    match engine {
        "claude" => {
            matches!(
                k.as_str(),
                "ANTHROPIC_API_KEY"
                    | "ANTHROPIC_AUTH_TOKEN"
                    | "CLAUDE_CODE_OAUTH_TOKEN"
                    | "CLAUDE_CODE_USE_BEDROCK"
                    | "CLAUDE_CODE_USE_VERTEX"
            )
        }
        "codex" => matches!(k.as_str(), "OPENAI_API_KEY" | "CODEX_API_KEY"),
        _ => {
            (k.contains("API_KEY") || k.ends_with("_TOKEN"))
                && !["GITHUB_", "GH_", "GITLAB_", "GITEA_", "BITBUCKET_"]
                    .iter()
                    .any(|p| k.starts_with(p))
        }
    }
}

/// Whether `key` is part of how `engine` signs in: a credential it reads, or the address that credential is for.
pub(crate) fn signs_in(engine: &str, key: &str) -> bool {
    engine_credential(engine, key) || key.to_uppercase().ends_with("_BASE_URL")
}

/// Whether the crewmate brings the credentials of its own, which the engine's stored sign-in says nothing about: a
/// provider or a base URL in its engine configuration, or a credential `engine` reads among its secrets or the agent's
/// env file ([`engine_credential`]). Its tasks are never held back on the sign-in answer, and no account is chosen for it.
pub(crate) fn brings_credentials(
    hub: &Hub,
    c: &crate::crew::store::Crewmate,
    engine: &str,
    agent_env: &BTreeMap<String, String>,
) -> bool {
    if c.engine
        .as_ref()
        .is_some_and(|e| e.provider.is_some() || e.base_url.is_some())
    {
        return true;
    }
    hub.crew
        .store
        .secret_env_names(&c.id)
        .iter()
        .chain(agent_env.keys())
        .any(|k| engine_credential(engine, k))
}

/// What the check before a task starts found for one account of its engine.
pub(crate) enum Check {
    /// It can run (signed in, or the check did not answer: the engine may well be fine).
    Ready,
    /// The engine is not on this server: the task ends with [`NOT_INSTALLED`] and this text.
    NotInstalled(String),
    /// The account's sign-in is gone: the task ends with [`NEEDS_SIGNIN`] and this text, unless another account can carry it.
    NeedsSignin(String),
    /// The account cannot be used here at all (a kind of account this server cannot keep): this text says why.
    Unusable(String),
}

/// The check before a task starts on `crewmate`'s `account` of engine `e` (`None`: the default sign-in): the engine must
/// be installed and signed in, and a task that finds it is not ends at once with that `Task::error_code` instead of
/// starting an engine that waits for keys nobody types. A positive answer is trusted for [`READY_TTL`]; an engine whose
/// check did not answer is let run. A negative one is pushed as `crew_engine_auth`, as a failed task's would be.
pub(crate) async fn check(
    hub: &Hub,
    crewmate: &crate::crew::store::Crewmate,
    e: &'static Engine,
    account: Option<&Account>,
) -> Check {
    // A replay runs no engine; a test that does not arm the gate runs fake ones.
    if hub.crew.dry_run().is_some() {
        return Check::Ready;
    }
    #[cfg(test)]
    if TEST_GATE.get().is_none() {
        return Check::Ready;
    }
    let engine = e.id;
    let id = account.map_or(DEFAULT, |a| a.id.as_str());
    let subject = hub
        .crew
        .store
        .isolated(&crewmate.id)
        .map(|_| crewmate.id.as_str());
    let fresh = hub
        .crew
        .engine_auth
        .ready
        .lock()
        .get(&key(subject, engine, id))
        .is_some_and(|at| at.elapsed() < READY_TTL);
    if fresh && hub.crew.engine_auth.reason(subject, engine, id).is_none() {
        return Check::Ready;
    }
    let Ok(reach) = Reach::of(hub, subject) else {
        return Check::Ready;
    };
    let row = probe(hub, &reach, subject, e, account, true).await;
    // How a task names the account that is not ready: the default one is the engine itself, as it always was.
    let who = match account {
        Some(a) => format!("{engine} account {:?}", a.label),
        None => engine.to_string(),
    };
    match row["state"].as_str() {
        Some("signed_in") => {
            hub.crew
                .engine_auth
                .ready
                .lock()
                .insert(key(subject, engine, id), std::time::Instant::now());
            Check::Ready
        }
        Some("not_installed") => Check::NotInstalled(format!(
            "{engine} is not installed on this server, so the task did not start: install it, then send it again"
        )),
        Some("needs_signin") => Check::NeedsSignin(note_needs_signin(
            hub,
            subject,
            engine,
            id,
            &format!(
                "{who} is not signed in on this server, so the task did not start: sign it in, then send it again"
            ),
        )),
        Some("unknown") if row["reason"].is_string() => {
            Check::Unusable(row["reason"].as_str().unwrap_or_default().to_string())
        }
        _ => Check::Ready,
    }
}

/// `engine` of a run of `crewmate` was seen on its own sign-in screen (the watchdog, `runner::watchdog`): its sign-in is
/// gone, recorded as a failed task's auth error is. The text is the task's `error`.
pub(crate) fn note_login_screen(hub: &Hub, crewmate: &str, engine: &str) -> String {
    let subject = hub.crew.store.isolated(crewmate).map(|_| crewmate);
    note_needs_signin(
        hub,
        subject,
        engine,
        DEFAULT,
        &format!(
            "{engine} is waiting for its sign-in on this server (its terminal shows the sign-in screen), so the task was stopped: sign it in, then send it again"
        ),
    )
}

/// Flip `engine` of `subject` to `needs_signin` with `text` as the reason, and tell the clients the first time.
fn note_needs_signin(
    hub: &Hub,
    subject: Subject<'_>,
    engine: &str,
    account: AccountId<'_>,
    text: &str,
) -> String {
    if hub.crew.engine_auth.flip(subject, engine, account, text) {
        hub.crew
            .engine_auth_seen
            .lock()
            .insert(key(subject, engine, account), "needs_signin".to_string());
        hub.broadcast(super::events::engine_auth_needs_signin(
            engine, subject, account,
        ));
    }
    text.to_string()
}

/// Test-only: arms [`gate`] for the hostd of the test that sets it (every other test runs fake engines it must not probe).
#[cfg(test)]
pub(crate) static TEST_GATE: crate::crew::test_scope::PerRuntime<bool> =
    crate::crew::test_scope::PerRuntime::new();

/// A turn of `crewmate` on `account` of `engine` was refused for its sign-in (the engine's coded failure, whatever words it
/// used): that account is `needs_signin` from now, and the clients are told once.
pub(crate) fn note_account_signin(
    hub: &Hub,
    crewmate: &str,
    engine: &str,
    account: &str,
    text: &str,
) {
    let subject = hub.crew.store.isolated(crewmate).map(|_| crewmate);
    note_needs_signin(hub, subject, engine, account, text);
}

/// A task of `crewmate` on `engine` failed with `error`: when that is the engine's auth error its sign-in is
/// gone. Flips it once (the first time pushes `crew_engine_auth`, so a phone's settings row updates). On a
/// server where crewmates run as their own users it is that crewmate's sign-in that is gone, not the crew
/// user's, and the push names whose.
pub(crate) fn note_task_failure(
    hub: &Hub,
    crewmate: &str,
    engine: &str,
    account: AccountId<'_>,
    error: &str,
) {
    if !is_auth_error(engine, error) {
        return;
    }
    let subject = hub.crew.store.isolated(crewmate).map(|_| crewmate);
    note_needs_signin(hub, subject, engine, account, error);
}

// A sign-in probe per built-in agent, no more and no fewer (`data/agents.json`): `status()` joins exactly these,
// so an agent added to the registry without its login and status commands (or the reverse) fails here, not on a phone.
#[cfg(test)]
#[test]
fn engines_table_is_the_registry() {
    let ids: Vec<&str> = ENGINES.iter().map(|e| e.id).collect();
    let mut want: Vec<&str> = atlas_core::agents::all()
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    let mut have = ids.clone();
    want.sort_unstable();
    have.sort_unstable();
    assert_eq!(have, want);
    for e in ENGINES {
        let bin = &atlas_core::agents::get(e.id).unwrap().bin;
        assert_eq!(e.login[0], bin, "{}: login runs the agent's binary", e.id);
        assert_eq!(e.status[0], bin, "{}: status runs the agent's binary", e.id);
    }
}

// The sign-in gate is skipped only for a key the engine itself reads: a crewmate's `GITHUB_TOKEN` (a common secret)
// must not let a never-signed-in Claude start and sit on its login screen.
#[cfg(test)]
#[test]
fn only_a_credential_the_engine_reads_skips_the_sign_in_gate() {
    assert!(engine_credential("claude", "ANTHROPIC_API_KEY"));
    assert!(engine_credential("claude", "CLAUDE_CODE_OAUTH_TOKEN"));
    assert!(!engine_credential("claude", "GITHUB_TOKEN"));
    assert!(!engine_credential("claude", "OPENAI_API_KEY"));
    assert!(engine_credential("codex", "OPENAI_API_KEY"));
    assert!(!engine_credential("codex", "ANTHROPIC_API_KEY"));
    assert!(engine_credential("omp", "OPENROUTER_API_KEY"));
    assert!(engine_credential("omp", "ANTHROPIC_AUTH_TOKEN"));
    assert!(!engine_credential("omp", "GITHUB_TOKEN"));
    assert!(!engine_credential("opencode", "gh_token"));
    assert!(!engine_credential("omp", "STRIPE_PUBLIC"));
}

// Hostd must search where every ssh call to a crew server searches (`atlas_core::ssh::PATH_EXPORT`): a second list
// would let the desktop find `codex` where hostd, signing it in for a phone, does not.
#[cfg(test)]
#[test]
fn hostd_searches_the_directories_every_ssh_call_to_a_crew_server_searches() {
    assert_eq!(
        user_bins(),
        [
            ".atlas/bin",
            ".local/bin",
            ".bun/bin",
            ".opencode/bin",
            ".npm-global/bin"
        ],
        "{}",
        atlas_core::ssh::PATH_EXPORT
    );
}
