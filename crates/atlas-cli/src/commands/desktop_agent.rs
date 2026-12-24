//! `atlas desktop --agent`: an isolated Atlas Desktop for an agent to debug, screenshot and record, which never
//! appears on the user's desktop.
//!
//! The instance runs with `ATLAS_AGENT=1` (debug builds only: no Dock icon or tray, never focused, its window parked
//! on a private virtual display, see `crates/atlas-desktop/src/agent_mode.rs`), its own `HOME`, `ATLAS_HOSTD_DIR`
//! and `ATLAS_DEBUG_SOCK`, so any number of agents run side by side without sharing a bridge, a hostd or a config.
//! Everything of one instance lives in one short directory (`/tmp/atlas-agent-<name>`; a unix socket path is limited
//! to 104 bytes). `--stop` ends exactly the processes recorded there, never a process it did not start. `--restart`
//! quits the app the way the user does and starts it again on the same directory, HOME, hostd and environment.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use super::desktop_agent_linux as linux;
use anyhow::{Context, Result, bail};
use atlas_core::hygiene::Registry;
use atlas_core::hygiene::{Dir, DirKind, Kind, Owner, Root, now_secs};
use atlas_i18n::t;
use serde::{Deserialize, Serialize};

/// Longest a unix socket path may be on macOS (`sun_path` is 104 bytes including the NUL).
const MAX_SOCKET_PATH: usize = 103;
const READY_TIMEOUT: Duration = Duration::from_secs(90);

/// Where one instance keeps its files.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub name: String,
    pub dir: PathBuf,
}

impl Session {
    pub fn home(&self) -> PathBuf {
        self.dir.join("home")
    }
    pub fn hostd(&self) -> PathBuf {
        self.dir.join("hostd")
    }
    pub fn socket(&self) -> PathBuf {
        self.dir.join("debug.sock")
    }
    pub fn log(&self) -> PathBuf {
        self.dir.join("app.log")
    }
    pub fn record(&self) -> PathBuf {
        self.dir.join("agent.json")
    }
}

/// A process of an instance's private display (Linux: its compositor and session bus), stopped with the instance.
/// Identified by pid and start time, not by executable: sway runs with file capabilities, so `/proc/<pid>/exe` of
/// it is unreadable even to its owner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Aux {
    pub pid: u32,
    pub start: u64,
}

/// What `agent.json` remembers, so `--stop` finds exactly what was started.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub name: String,
    pub pid: u32,
    pub socket: PathBuf,
    pub hostd: PathBuf,
    pub exe: PathBuf,
    #[serde(default)]
    pub aux: Vec<Aux>,
    /// The hygiene session and the app's whole environment: what `--restart` starts the app with again.
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub env: Vec<(String, String)>,
}

/// A name is a short directory component: letters, digits, `-`, `_`.
pub fn valid_name(n: &str) -> Result<(), String> {
    if n.is_empty() || n.len() > 24 {
        return Err(t!("cmd_desktop_name_length"));
    }
    if !n
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(t!("cmd_desktop_name_chars"));
    }
    Ok(())
}

/// The session for `name` under `root` (the temp root; a parameter so tests use their own).
pub fn session_in(root: &Path, name: &str) -> Result<Session> {
    valid_name(name).map_err(anyhow::Error::msg)?;
    let s = Session {
        name: name.to_string(),
        dir: root.join(format!("atlas-agent-{name}")),
    };
    let sock = s.socket();
    if sock.as_os_str().len() > MAX_SOCKET_PATH {
        bail!(
            "{}",
            t!(
                "cmd_desktop_socket_too_long",
                path = sock.display().to_string(),
                length = sock.as_os_str().len(),
                max = MAX_SOCKET_PATH
            )
        );
    }
    Ok(s)
}

/// A name nobody uses yet: `a1`, `a2`, …
pub fn next_name(root: &Path) -> String {
    (1..)
        .map(|n| format!("a{n}"))
        .find(|n| !root.join(format!("atlas-agent-{n}")).exists())
        .expect("an unbounded range has a free name")
}

/// The environment of the instance. `PATH`, `SHELL`, `LANG` come from the caller so terminals inside it work; the
/// five variables that isolate it are set here.
pub fn app_env(s: &Session, atlas_bin: &Path) -> Vec<(String, String)> {
    let p = |p: PathBuf| p.to_string_lossy().into_owned();
    vec![
        ("HOME".into(), p(s.home())),
        ("ATLAS_HOSTD_DIR".into(), p(s.hostd())),
        ("ATLAS_DEBUG_SOCK".into(), p(s.socket())),
        ("ATLAS_AGENT".into(), "1".into()),
        ("ATLAS_BIN".into(), p(atlas_bin.to_path_buf())),
        // Pass through crew-server mode when the caller set it.
        (
            "ATLAS_CREW_HOST".into(),
            std::env::var("ATLAS_CREW_HOST").unwrap_or_default(),
        ),
    ]
}

/// The caller's variables an instance inherits despite the cleared environment: what terminals inside it need, and
/// the display scale knob. Everything else (tokens, the user's `ATLAS_*` paths, `HOME`) stays out.
pub const FORWARDED: [&str; 9] = [
    "PATH",
    "SHELL",
    "LANG",
    "TERM",
    "ATLAS_AGENT_SCALE",
    "ATLAS_AGENT_DRYRUN",
    "ATLAS_MIGRATE_E2E_FROM", // scripts/migration-e2e.sh (debug builds only)
    "ATLAS_DEBUG_FIXED_UPDATES", // the menu sweep: no network answer decides what is on the page (debug builds only)
    // A CI runner's AppArmor denies the user namespaces WebKitGTK's sandbox needs: without it no page starts.
    "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS",
];

pub fn forwarded_env(
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    vars.into_iter()
        .filter(|(k, _)| FORWARDED.iter().any(|f| k == f))
        .collect()
}

/// `--scratch`: seed the instance's HOME with the user's `~/.atlas/desktop` (settings, theme, layout) and nothing
/// else: no projects registry, no tokens, no sockets, no hook endpoints. Returns how many files were copied.
pub fn seed_scratch(user_home: &Path, s: &Session) -> Result<usize> {
    let from = user_home.join(".atlas/desktop");
    let to = s.home().join(".atlas/desktop");
    std::fs::create_dir_all(&to)?;
    let mut n = 0;
    let Ok(rd) = std::fs::read_dir(&from) else {
        return Ok(0);
    };
    for e in rd.flatten() {
        let ft = e.file_type()?;
        // Regular files only: no symlinks out of the tree, no sockets, no nested state.
        if ft.is_file() && e.file_name() != "projects.json" {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
            n += 1;
        }
    }
    Ok(n)
}

/// The line agents wait for; the socket is what they export as `ATLAS_DEBUG_SOCK`.
pub fn ready_line(s: &Session, pid: u32) -> String {
    format!(
        "atlas-agent ready name={} pid={pid} ATLAS_DEBUG_SOCK={}",
        s.name,
        s.socket().display()
    )
}

/// The debug app executable of this checkout: the bundle (what `desktop:build:app` makes), else the bare binary.
pub fn find_app(repo: &Path) -> Result<PathBuf> {
    let candidates = [
        repo.join("target/debug/bundle/macos/Atlas.app/Contents/MacOS/atlas-desktop"),
        repo.join("target/debug/atlas-desktop"),
    ];
    candidates
        .iter()
        .find(|p| p.is_file())
        .cloned()
        .with_context(|| {
            t!(
                "cmd_desktop_no_debug_build",
                path = repo.display().to_string()
            )
        })
}

/// Whether a process executable is the app this record started (guards `--stop` against a recycled pid).
pub fn exe_matches(running: &Path, recorded: &Path) -> bool {
    running == recorded
}

/// `<repo>/target/{debug,release}/atlas` -> `<repo>`, when that is a Cargo workspace.
pub fn repo_of_exe(exe: &Path) -> Option<PathBuf> {
    let repo = exe.parent()?.parent()?.parent()?;
    let is_target = exe.parent()?.parent()?.file_name()? == "target";
    (is_target
        && std::fs::read_to_string(repo.join("Cargo.toml"))
            .is_ok_and(|t| t.contains("[workspace]")))
    .then(|| repo.to_path_buf())
}

/// Create `dir` (its parent must exist) with mode 0700; fails with `AlreadyExists` if anything is there already.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

fn temp_root() -> Result<PathBuf> {
    // /tmp -> /private/tmp: canonical and short.
    Ok(std::fs::canonicalize("/tmp")?)
}

/// The executable a pid runs (macOS: `ps`; Linux: `/proc/<pid>/exe`, so a zombie is already gone).
#[cfg(not(target_os = "linux"))]
pub(super) fn running_exe(pid: u32) -> Option<PathBuf> {
    let out = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

#[cfg(target_os = "linux")]
pub(super) fn running_exe(pid: u32) -> Option<PathBuf> {
    let p = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    // A rebuilt binary reads "<path> (deleted)": still the process we started.
    Some(PathBuf::from(p.to_str()?.trim_end_matches(" (deleted)")))
}

/// Longest a start waits for another instance that is starting (it holds the lock for its display setup).
const START_PATIENCE: Duration = Duration::from_secs(120);
/// After the bridge answers, the instance keeps the lock this long: its window placement and guard have run.
const START_SETTLE: Duration = Duration::from_secs(2);

/// Only one agent instance may be STARTING at a time: a start creates and configures a virtual display, which
/// changes the machine's display layout, and two starts doing it together left a window on the user's screen
/// (concurrent starts also got empty mode lists). Exclusive `flock` on a file in the temp root, released on drop
/// and by the OS if the process dies.
pub struct StartLock {
    /// Held for its `Drop`: closing the descriptor releases the lock.
    _file: std::fs::File,
}

impl StartLock {
    /// Wait up to `patience` for the lock, calling `waiting` (with the lock path) about once a second while it is
    /// held by another start; an error names the lock so a stuck one can be diagnosed.
    pub fn acquire(
        path: &Path,
        patience: Duration,
        mut waiting: impl FnMut(&Path),
    ) -> Result<Self> {
        use std::os::fd::AsRawFd;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .with_context(|| t!("cmd_install_open_failed", path = path.display().to_string()))?;
        let t0 = Instant::now();
        let mut told = None::<Instant>;
        loop {
            // SAFETY: a valid open fd; LOCK_NB makes it return at once instead of blocking.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Self { _file: file });
            }
            if told.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
                waiting(path);
                told = Some(Instant::now());
            }
            if t0.elapsed() >= patience {
                bail!(
                    "{}",
                    t!(
                        "cmd_desktop_lock_timeout",
                        path = path.display().to_string(),
                        secs = patience.as_secs()
                    )
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// How long a start waits for the lock: `ATLAS_AGENT_START_WAIT` seconds (at most an hour) or [`START_PATIENCE`].
fn start_patience(var: Option<&str>) -> Duration {
    var.and_then(|v| v.parse::<u64>().ok())
        .filter(|s| *s <= 3600)
        .map_or(START_PATIENCE, Duration::from_secs)
}

pub struct StartOpts {
    pub name: Option<String>,
    pub scratch: bool,
    pub repo: PathBuf,
    pub atlas_bin: PathBuf,
    pub extra_env: Vec<(String, String)>,
}

/// Start an instance and wait until its bridge answers. Prints the ready line.
pub fn start(o: StartOpts) -> Result<()> {
    let root = temp_root()?;
    // One start at a time (see `StartLock`): held until this instance's window has been placed.
    let _turn = StartLock::acquire(
        &root.join("atlas-agent.lock"),
        start_patience(std::env::var("ATLAS_AGENT_START_WAIT").ok().as_deref()),
        |p| {
            eprintln!(
                "{}",
                t!("cmd_desktop_lock_waiting", path = p.display().to_string())
            );
        },
    )?;
    // macOS: nothing starts while no real display is awake (macOS would defer removing a virtual display made then,
    // and it would outlive its instance) or while orphan agent displays are listed (a new one only stacks another).
    #[cfg(target_os = "macos")]
    atlas_core::agent_display::check_start(Duration::from_secs(3)).map_err(anyhow::Error::msg)?;
    // Linux: Ctrl-C or SIGTERM while the display and the app come up stops what is already running, then exits.
    #[cfg(target_os = "linux")]
    atlas_core::sys::watch_interrupts();
    let name = o.name.unwrap_or_else(|| next_name(&root));
    let s = session_in(&root, &name)?;
    let app = find_app(&o.repo)?;
    // `/proc/<pid>/exe` is the resolved path: record that one, or `--stop` would not recognise its own process.
    #[cfg(target_os = "linux")]
    let app = std::fs::canonicalize(app)?;
    // Atomic and private: the check and the creation are one call, so two starts (or a planted symlink) cannot both
    // win, and `app.log`, HOME and the sockets inside are closed to other users.
    create_private_dir(&s.dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!(
                "{}",
                t!(
                    "cmd_desktop_instance_exists",
                    name = name.as_str(),
                    path = s.dir.display().to_string()
                )
            )
        } else {
            anyhow::Error::new(e).context(t!(
                "cmd_install_create_failed",
                path = s.dir.display().to_string()
            ))
        }
    })?;
    std::fs::create_dir_all(s.home().join(".atlas/desktop"))?;
    std::fs::create_dir_all(s.hostd())?;
    if o.scratch {
        let user_home = dirs::home_dir().with_context(|| t!("cmd_desktop_no_home"))?;
        seed_scratch(&user_home, &s)?;
    }
    let session = atlas_core::hygiene::new_session_id();
    // Linux: the instance's own headless compositor and session bus (#280, #281), tagged like the app so a crash
    // that skips `--stop` leaves them to `atlas doctor --hygiene` too. Its record is written before the app starts,
    // so whatever fails from here on, and `--stop`, ends them too.
    #[cfg(not(target_os = "linux"))]
    let aux: Vec<Aux> = Vec::new();
    #[cfg(target_os = "linux")]
    let aux: Vec<Aux>;
    #[cfg(target_os = "linux")]
    let display_env;
    #[cfg(target_os = "linux")]
    {
        let scale = linux::scale_from(std::env::var("ATLAS_AGENT_SCALE").ok().as_deref());
        let path = std::env::var("PATH").unwrap_or_default();
        let d = linux::start(&s, scale, &path, &session).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&s.dir);
        })?;
        aux = d.aux;
        display_env = d.env;
    }
    // Later entries win: the instance's own variables, then the caller's forwarded ones.
    let mut env = app_env(&s, &o.atlas_bin);
    // Everything the instance starts (its hostd, terminals, browsers) answers to it: when the
    // instance dies without `--stop`, `atlas doctor --hygiene` finds the tree by this tag.
    env.push((atlas_core::hygiene::SESSION_ENV.into(), session.clone()));
    env.extend(o.extra_env);
    env.extend(
        forwarded_env(std::env::vars_os())
            .into_iter()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            }),
    );
    #[cfg(target_os = "linux")]
    env.extend(
        display_env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string())),
    );
    let rec = Record {
        name,
        pid: 0,
        socket: s.socket(),
        hostd: s.hostd(),
        exe: app,
        aux,
        session,
        env,
    };
    std::fs::write(s.record(), serde_json::to_string_pretty(&rec)?)?;
    launch(&s, rec)
}

/// Start the app of `rec` in its instance and wait until its window is shown. Prints the ready line; whatever fails
/// stops the instance, so none is left dead.
fn launch(s: &Session, mut rec: Record) -> Result<()> {
    // Linux: the display variables of the private compositor and bus. The final environment is checked before the
    // app starts, so a wrong variable fails closed instead of putting a window on the user's session.
    #[cfg(target_os = "linux")]
    {
        let env_of = |k: &str| {
            rec.env
                .iter()
                .rev()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        };
        if let Err(e) = atlas_core::agent_display::verify_linux(env_of) {
            let _ = stop_one(s);
            bail!(
                "{}",
                t!("cmd_desktop_display_mismatch", reason = e.to_string())
            );
        }
    }
    // A restart keeps the log of the run before.
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(s.log())?;
    let seen = log.metadata()?.len();
    let mut cmd = Command::new(&rec.exe);
    cmd.env_clear()
        .envs(rec.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = stop_one(s);
            return Err(e).with_context(|| {
                t!(
                    "cmd_desktop_start_failed",
                    program = rec.exe.display().to_string()
                )
            });
        }
    };
    let pid = child.id();
    register_instance(&Registry::open(), s, &rec.session, pid, &rec.name);
    rec.pid = pid;
    std::fs::write(s.record(), serde_json::to_string_pretty(&rec)?)?;
    let dry = rec
        .env
        .iter()
        .any(|(k, v)| k == "ATLAS_AGENT_DRYRUN" && v == "1");
    let t0 = Instant::now();
    let mut child = child;
    loop {
        if let Ok(info) = bridge_info(&s.socket()) {
            match readiness(&info, pid) {
                Readiness::Ready => break,
                Readiness::NotAgent => {
                    let _ = stop_one(s);
                    bail!("{}", t!("cmd_desktop_not_agent_mode"));
                }
                Readiness::Waiting => {}
            }
        }
        // The app ends itself on a refusal (exit 3: its window would not have been provably on its own display) and
        // after a dry run (exit 0, nothing shown). Report either from its log, never as a mystery.
        if let Some(status) = child.try_wait()? {
            let log = std::fs::read(s.log()).unwrap_or_default();
            let log = String::from_utf8_lossy(log.get(seen as usize..).unwrap_or_default());
            let line = |tag: &str| log.lines().find(|l| l.contains(tag)).map(str::to_owned);
            let _ = stop_one(s);
            if let Some(l) = line("REFUSED to show the window") {
                bail!(
                    "{}",
                    t!(
                        "cmd_desktop_window_refused",
                        status = crate::chrome::exit_text(status),
                        line = l
                    )
                );
            }
            if dry && status.success() {
                let l =
                    line("DRYRUN decision").with_context(|| t!("cmd_desktop_dry_run_silent"))?;
                println!("{l}");
                return Ok(());
            }
            bail!(
                "{}",
                t!(
                    "cmd_desktop_exited_early",
                    status = crate::chrome::exit_text(status),
                    path = s.log().display().to_string()
                )
            );
        }
        #[cfg(target_os = "linux")]
        if atlas_core::sys::interrupted() {
            let _ = stop_one(s);
            bail!("{}", t!("cmd_desktop_interrupted"));
        }
        if t0.elapsed() > READY_TIMEOUT {
            let _ = stop_one(s);
            bail!(
                "{}",
                t!(
                    "cmd_desktop_window_timeout",
                    secs = READY_TIMEOUT.as_secs(),
                    path = s.log().display().to_string()
                )
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The window is shown (the lock is held until now), but give the display a moment to settle before the next
    // instance reconfigures the layout.
    std::thread::sleep(START_SETTLE);
    // An interrupt (Ctrl-C reaches the app too: same process group) or a crash during the settle is not "ready".
    #[cfg(target_os = "linux")]
    let interrupted = atlas_core::sys::interrupted();
    #[cfg(not(target_os = "linux"))]
    let interrupted = false;
    if interrupted || child.try_wait()?.is_some() {
        let _ = stop_one(s);
        bail!("{}", t!("cmd_desktop_ended_settling"));
    }
    println!("{}", ready_line(s, pid));
    Ok(())
}

/// Longest `--restart` waits for the app to leave after asking it to quit.
const QUIT_TIMEOUT: Duration = Duration::from_secs(20);

/// The instance `name` under `root` as `--restart` needs it: one of ours, with the record to start it again from.
fn restartable(root: &Path, name: &str) -> Result<(Session, Record)> {
    let s = session_in(root, name)?;
    is_ours(&s.dir, my_uid())
        .then(|| std::fs::read(s.record()).ok())
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Record>(&raw).ok())
        .filter(|r| r.pid != 0 && !r.session.is_empty() && !r.env.is_empty())
        .map(|r| (s, r))
        .with_context(|| t!("cmd_desktop_no_such_instance", name = name))
}

/// The instance's hygiene records die with its app, and a sweep then deletes its directory and ends its hostd. While
/// the app is down (and until the new one is registered) `owner`, the process restarting it, holds them instead: if
/// that one dies too, the instance is reclaimed as any dead one is.
fn hold_instance(registry: &Registry, s: &Session, session: &str, owner: Owner) -> Result<()> {
    let sessions = [session.to_string()];
    let hostd = Registry::at(&atlas_host::paths::hygiene_base(
        &atlas_host::paths::scrollback_dir(&s.hostd()),
    ));
    for r in [&hostd, registry] {
        r.add_root(Root {
            session: session.to_string(),
            owner,
            pid: owner.pid,
            start: owner.start,
            kind: Kind::Other,
            label: format!("agent instance {} restarting", s.name),
            project: None,
            started_at: now_secs(),
        })?;
        r.set_owner(&sessions, owner)?;
    }
    Ok(())
}

/// Quit the app as the user does (the tray's Quit, Ctrl+Q): the page is asked to run `app_quit`, no signal is sent.
/// An app that already ended has nothing left to quit.
fn quit_app(rec: &Record, patience: Duration) -> Result<()> {
    let alive = || running_exe(rec.pid).is_some_and(|e| exe_matches(&e, &rec.exe));
    if !alive() {
        return Ok(());
    }
    // The app may end before it answers: what counts is that it ends.
    let asked = bridge(
        &rec.socket,
        &serde_json::json!({"cmd": "eval", "js": "window.__TAURI_INTERNALS__.invoke(\"app_quit\")"}),
    );
    let t0 = Instant::now();
    while alive() {
        if t0.elapsed() >= patience {
            let why = asked.err().map(|e| e.to_string()).unwrap_or_default();
            bail!(
                "{}",
                t!(
                    "cmd_desktop_quit_timeout",
                    name = rec.name.as_str(),
                    secs = patience.as_secs(),
                    error = why
                )
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// `--restart`: quit the app of the instance `name` and start it again on the same directory and environment.
pub fn restart(name: &str) -> Result<()> {
    let root = temp_root()?;
    let _turn = StartLock::acquire(
        &root.join("atlas-agent.lock"),
        start_patience(std::env::var("ATLAS_AGENT_START_WAIT").ok().as_deref()),
        |p| {
            eprintln!(
                "{}",
                t!("cmd_desktop_lock_waiting", path = p.display().to_string())
            );
        },
    )?;
    let (s, rec) = restartable(&root, name)?;
    // Before quitting: an app that cannot start again must not be quit.
    #[cfg(target_os = "macos")]
    atlas_core::agent_display::check_start(Duration::from_secs(3)).map_err(anyhow::Error::msg)?;
    #[cfg(target_os = "linux")]
    atlas_core::sys::watch_interrupts();
    hold_instance(&Registry::open(), &s, &rec.session, Owner::current())?;
    quit_app(&rec, QUIT_TIMEOUT)?;
    launch(&s, rec)
}

/// An instance's scratch directory (HOME, hostd dir, log) can reach gigabytes over a long run and
/// is left behind when the instance crashes: record it under the instance's pid and start time so
/// `atlas doctor --hygiene` and the sweeps reclaim it once the instance is gone, and cap it.
/// Best effort: a full disk must not stop an instance.
fn register_instance(registry: &Registry, s: &Session, session: &str, pid: u32, name: &str) {
    let start = atlas_core::procs::start_time(pid).unwrap_or(0);
    let owner = Owner { pid, start };
    let root = Root {
        session: session.to_string(),
        owner,
        pid,
        start,
        kind: Kind::Other,
        label: format!("agent instance {name}"),
        project: None,
        started_at: now_secs(),
    };
    // The instance's own hostd sweeps `<hostd dir>/hygiene`, not the user's registry: without the root there it takes
    // the tagged compositor, bus and app (the tag is readable on Linux) for orphans of an unknown session and reaps
    // them a minute in.
    let _ = Registry::at(&atlas_host::paths::hygiene_base(
        &atlas_host::paths::scrollback_dir(&s.hostd()),
    ))
    .add_root(root.clone());
    let _ = registry.add_root(root);
    let _ = registry.add_dir(Dir {
        path: s.dir.clone(),
        cap_bytes: INSTANCE_DIR_CAP,
        kind: DirKind::Instance,
        session: Some(session.to_string()),
        owner: Some(owner),
        project: None,
        created_at: now_secs(),
    });
}

/// What an agent instance's directory is expected to stay under (reported; never trimmed while
/// the instance lives).
const INSTANCE_DIR_CAP: u64 = 2 * 1024 * 1024 * 1024;

/// What `atlas desktop --agent` makes of one answer of the instance's bridge.
#[derive(Debug, PartialEq, Eq)]
enum Readiness {
    Waiting,
    Ready,
    NotAgent,
}

/// Ready = the bridge of THIS pid answers, runs in agent mode and its window is shown (the app shows it only after
/// the placement decision passed, so a visible window is one that is on its own virtual display).
fn readiness(info: &serde_json::Value, pid: u32) -> Readiness {
    if info["pid"].as_u64() != Some(u64::from(pid)) {
        return Readiness::Waiting;
    }
    if info["agent"] != true {
        return Readiness::NotAgent;
    }
    if info["visible"] == true {
        Readiness::Ready
    } else {
        Readiness::Waiting
    }
}

fn bridge_info(sock: &Path) -> Result<serde_json::Value> {
    bridge(sock, &serde_json::json!({"cmd": "info"}))
}

/// One request to the instance's debug bridge; its `result`.
fn bridge(sock: &Path, request: &serde_json::Value) -> Result<serde_json::Value> {
    use std::io::{BufRead, BufReader, Write};
    let stream = std::os::unix::net::UnixStream::connect(sock)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    (&stream).write_all(format!("{request}\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let v: serde_json::Value = serde_json::from_str(&line)?;
    if v["ok"] != true {
        bail!("{}", v["error"]);
    }
    Ok(v["result"].clone())
}

/// SIGTERM, then SIGKILL after 5 s, to `pid`, but only while `alive` says it is still the process we recorded (a
/// recycled pid is never hit).
fn terminate(pid: u32, alive: impl Fn() -> bool) {
    if !alive() {
        return;
    }
    // SAFETY: plain signal to the pid we recorded and just verified.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    let t0 = Instant::now();
    while alive() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
    }
    if alive() {
        // SAFETY: same verified pid.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// Whether `a` still runs: same pid AND same start time (a recycled pid has another), and not a zombie.
fn aux_alive(a: &Aux) -> bool {
    atlas_core::procs::start_time(a.pid) == Some(a.start) && !zombie(a.pid)
}

/// A process that has exited and waits for its parent to collect it (Linux; elsewhere there are no aux processes).
fn zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| {
            s.rsplit_once(')')
                .map(|(_, rest)| rest.trim_start().starts_with('Z'))
        })
        .unwrap_or(false)
}

/// Stop one instance: its recorded pid (only if that pid still runs the recorded executable), its hostd, its files.
fn stop_one(s: &Session) -> Result<()> {
    if let Ok(raw) = std::fs::read_to_string(s.record()) {
        let rec: Record =
            serde_json::from_str(&raw).with_context(|| t!("cmd_desktop_agent_json_corrupt"))?;
        terminate(rec.pid, || {
            running_exe(rec.pid).is_some_and(|e| exe_matches(&e, &rec.exe))
        });
        // Its own hostd (the dir is private to this instance), through the CLI so the daemon stops cleanly.
        let atlas = std::env::current_exe()?;
        let _ = Command::new(atlas)
            .args(["hostd", "--stop", "--dir"])
            .arg(&rec.hostd)
            .env("ATLAS_HOSTD_DIR", &rec.hostd)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // The private compositor and session bus of a Linux instance, after the app that used them.
        for a in rec.aux.iter().rev() {
            terminate(a.pid, || aux_alive(a));
        }
    }
    // Its WebKit store: WKWebView keeps it in the real ~/Library, not in the instance's HOME.
    if let Some(home) = dirs::home_dir() {
        for p in atlas_core::agent_store::paths(&home, &s.socket().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(p);
        }
    }
    std::fs::remove_dir_all(&s.dir).or_else(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(e)
        }
    })?;
    Ok(())
}

/// `--gc`: delete the WebKit stores of agent instances that no longer exist (left by crashes, or by
/// instances stopped before `--stop` cleaned them up), and (macOS) list the virtual displays of instances that no
/// longer exist. Live instances and the user's own store are kept. A virtual display cannot be removed by another
/// process than its creator: the report says what clears the ones left.
pub fn gc() -> Result<()> {
    let root = temp_root()?;
    let live: Vec<String> = existing(&root)
        .iter()
        .filter_map(|n| session_in(&root, n).ok())
        .map(|s| s.socket().to_string_lossy().into_owned())
        .collect();
    let home = dirs::home_dir().with_context(|| t!("cmd_desktop_no_home"))?;
    let gone = atlas_core::agent_store::orphans(&home, &live);
    for p in &gone {
        std::fs::remove_dir_all(p)
            .with_context(|| t!("cmd_install_remove_failed", path = p.display().to_string()))?;
        println!(
            "{}",
            t!(
                "cmd_desktop_gc_removed_path",
                path = p.display().to_string()
            )
        );
    }
    println!(
        "{}",
        t!("cmd_desktop_gc_stores_removed", count = gone.len())
    );
    println!(
        "{}",
        t!("cmd_desktop_gc_instances_kept", count = live.len())
    );
    #[cfg(target_os = "macos")]
    {
        let orphans = atlas_core::agent_display::orphan_displays();
        if orphans.is_empty() {
            // i18n-ignore: developer command output, like the lines above
            println!("0 orphan agent display(s)");
        } else {
            println!("{}", atlas_core::agent_display::orphan_report(&orphans));
        }
    }
    Ok(())
}

/// Whether `path` is a real directory (not a symlink) owned by `uid`. The temp root is shared: another local user can
/// make `atlas-agent-x` with an `agent.json` naming any pid, and `--stop` would signal it.
fn is_ours(path: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.uid() == uid)
}

fn my_uid() -> u32 {
    // SAFETY: geteuid(2) has no preconditions.
    unsafe { libc::geteuid() }
}

/// Names of the instances that exist (and are ours, see [`is_ours`]).
fn existing(root: &Path) -> Vec<String> {
    existing_of(root, my_uid())
}

fn existing_of(root: &Path, uid: u32) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| is_ours(&e.path(), uid))
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix("atlas-agent-")
                .map(String::from)
        })
        .filter(|n| valid_name(n).is_ok())
        .collect();
    v.sort();
    v
}

/// `--stop [name]`: that instance, or all of them.
pub fn stop(name: Option<&str>) -> Result<()> {
    let root = temp_root()?;
    let names = match name {
        Some(n) => vec![n.to_string()],
        None => existing(&root),
    };
    if names.is_empty() {
        println!("{}", t!("cmd_desktop_no_instances"));
    }
    for n in names {
        let s = session_in(&root, &n)?;
        if !s.dir.exists() {
            bail!("{}", t!("cmd_desktop_no_such_instance", name = n.as_str()));
        }
        if !is_ours(&s.dir, my_uid()) {
            bail!(
                "{}",
                t!(
                    "cmd_desktop_not_your_dir",
                    path = s.dir.display().to_string()
                )
            );
        }
        stop_one(&s)?;
        println!("{}", t!("cmd_desktop_stopped", name = n.as_str()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::scaling::HANG;

    /// Incident (first 1x run): `ATLAS_AGENT_SCALE=1 atlas desktop --agent` still made a retina display, because the
    /// environment is cleared and the variable was not in the forwarded set.
    #[test]
    fn the_display_scale_reaches_the_instance_and_the_users_secrets_and_paths_do_not() {
        let os = |s: &str| std::ffi::OsString::from(s);
        let got = forwarded_env([
            (os("ATLAS_AGENT_SCALE"), os("1")),
            (os("PATH"), os("/usr/bin")),
            (os("HOME"), os("/Users/me")),
            (os("ATLAS_HOSTD_DIR"), os("/Users/me/.atlas")),
            (
                os("ATLAS_DEBUG_SOCK"),
                os("/Users/me/.atlas/desktop-debug.sock"),
            ),
            (os("GITHUB_TOKEN"), os("secret")),
            (os("ELEVENLABS_API_KEY"), os("secret")),
        ]);
        let keys: Vec<_> = got.iter().map(|(k, _)| k.to_str().unwrap()).collect();
        assert_eq!(keys, ["ATLAS_AGENT_SCALE", "PATH"]);
    }

    // #280: the instance's environment is cleared and rebuilt, so nothing of the user's Wayland/X11/D-Bus session
    // (the way a window reaches his screen, or Atlas his running app) can leak in through the forwarded variables.
    #[test]
    fn none_of_the_users_display_or_bus_variables_is_forwarded_to_an_instance() {
        let os = |s: &str| std::ffi::OsString::from(s);
        let user = [
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
            "DBUS_SYSTEM_BUS_ADDRESS",
            "SWAYSOCK",
            "HYPRLAND_INSTANCE_SIGNATURE",
            "XDG_SESSION_TYPE",
            "XDG_CURRENT_DESKTOP",
            "GDK_BACKEND",
            "XAUTHORITY",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_SESSION_ID",
        ];
        let vars = user
            .iter()
            .map(|k| (os(k), os("the-users")))
            .chain([(os("PATH"), os("/usr/bin")), (os("TERM"), os("xterm"))]);
        let got = forwarded_env(vars);
        let keys: Vec<_> = got.iter().map(|(k, _)| k.to_str().unwrap()).collect();
        assert_eq!(keys, ["PATH", "TERM"]);
    }

    /// Another local user can make `/tmp/atlas-agent-x/agent.json` naming any pid of ours; `--stop` walks the temp root
    /// and would signal it. Only real directories we own count as instances.
    #[test]
    fn instances_are_only_real_directories_owned_by_the_caller() {
        let root = tempfile::tempdir().unwrap();
        let mine = my_uid();
        std::fs::create_dir(root.path().join("atlas-agent-ok")).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), root.path().join("atlas-agent-link")).unwrap();
        std::fs::write(root.path().join("atlas-agent-file"), "").unwrap();
        assert_eq!(existing_of(root.path(), mine), ["ok"]);
        // The same directory seen by someone else is not an instance.
        assert!(existing_of(root.path(), mine + 1).is_empty());
        assert!(!is_ours(&root.path().join("atlas-agent-link"), mine));
    }

    /// The instance directory is made in one atomic call with mode 0700, whatever the umask, and a second start on the
    /// same name fails instead of sharing it.
    #[test]
    fn the_instance_dir_is_private_and_created_exactly_once() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("atlas-agent-p");
        // SAFETY: umask(2) only changes this process's mask; restored right after.
        let old = unsafe { libc::umask(0) };
        let made = create_private_dir(&dir);
        // SAFETY: same call, restoring the saved mask.
        unsafe { libc::umask(old) };
        made.unwrap();
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let again = create_private_dir(&dir).unwrap_err();
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
    }

    /// The dry-run switch must reach the app too, or "prove it before a real start" proves nothing.
    #[test]
    fn the_dry_run_switch_reaches_the_instance() {
        let os = |s: &str| std::ffi::OsString::from(s);
        let got = forwarded_env([(os("ATLAS_AGENT_DRYRUN"), os("1"))]);
        assert_eq!(got, [(os("ATLAS_AGENT_DRYRUN"), os("1"))]);
    }

    /// The menu sweep asks for an update check that does not go to the network: it must reach the app.
    #[test]
    fn the_fixed_updates_switch_reaches_the_instance() {
        let os = |s: &str| std::ffi::OsString::from(s);
        let got = forwarded_env([(os("ATLAS_DEBUG_FIXED_UPDATES"), os("1"))]);
        assert_eq!(got, [(os("ATLAS_DEBUG_FIXED_UPDATES"), os("1"))]);
    }

    /// Incident (window left on the user's display): the start lock was released as soon as the bridge answered, but
    /// the window is placed and shown later, at the page's first frame, so the next start could reconfigure the
    /// displays in between. An instance is ready, and the lock released, only once its window is shown.
    #[test]
    fn an_instance_is_ready_only_when_its_window_is_shown_in_agent_mode() {
        let info = |pid: u64, agent: bool, visible: bool| serde_json::json!({"pid": pid, "agent": agent, "visible": visible});
        assert_eq!(readiness(&info(5, true, false), 5), Readiness::Waiting);
        assert_eq!(readiness(&info(5, true, true), 5), Readiness::Ready);
        assert_eq!(readiness(&info(5, false, true), 5), Readiness::NotAgent);
        assert_eq!(readiness(&info(6, true, true), 5), Readiness::Waiting);
        assert_eq!(readiness(&serde_json::json!({}), 5), Readiness::Waiting);
    }

    #[test]
    fn every_file_of_an_instance_is_under_its_own_directory() {
        let root = Path::new("/private/tmp");
        let s = session_in(root, "a1").unwrap();
        for p in [s.home(), s.hostd(), s.socket(), s.log(), s.record()] {
            assert!(p.starts_with("/private/tmp/atlas-agent-a1"), "{p:?}");
        }
        let t = session_in(root, "a2").unwrap();
        assert_ne!(
            s.socket(),
            t.socket(),
            "concurrent agents never share a bridge"
        );
        assert_ne!(s.hostd(), t.hostd(), "nor a hostd");
    }

    /// `ATLAS_AGENT_START_WAIT` = how many seconds a start waits for another one that is starting; anything that is
    /// not a whole number of seconds is the default, never an unbounded wait.
    #[test]
    fn the_start_wait_is_a_bounded_number_of_seconds_from_the_environment() {
        assert_eq!(start_patience(None), START_PATIENCE);
        assert_eq!(start_patience(Some("5")), Duration::from_secs(5));
        assert_eq!(start_patience(Some("0")), Duration::from_secs(0));
        for bad in ["", "-1", "abc", "1.5", "99999999"] {
            assert_eq!(start_patience(Some(bad)), START_PATIENCE, "{bad:?}");
        }
    }

    /// Incident (three agent instances started together): one window showed on the user's built-in display.
    /// Starts configure the machine's displays, so only one instance may be starting at a time.
    #[test]
    fn a_second_start_waits_for_the_first_to_finish_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atlas-agent.lock");
        let first = StartLock::acquire(&path, HANG, |_| {}).unwrap();
        // While the first holds it, a second one cannot get it within its patience, and the error says why.
        let waited = std::cell::Cell::new(0);
        let err = StartLock::acquire(&path, Duration::from_millis(300), |_| {
            waited.set(waited.get() + 1)
        })
        .err()
        .expect("the lock is held")
        .to_string();
        let want = atlas_i18n::t_in!(
            "en",
            "cmd_desktop_lock_timeout",
            path = path.display().to_string(),
            secs = 0
        );
        assert_eq!(err, want);
        assert!(
            err.contains("atlas-agent.lock"),
            "names the lock file: {err}"
        );
        assert!(waited.get() >= 1, "it told the caller it was waiting");
        // Once the first lets go, the next start proceeds.
        drop(first);
        assert!(StartLock::acquire(&path, HANG, |_| {}).is_ok());
    }

    #[test]
    fn a_waiting_start_proceeds_the_moment_the_holder_releases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atlas-agent.lock");
        let first = StartLock::acquire(&path, HANG, |_| {}).unwrap();
        let p2 = path.clone();
        let t = std::thread::spawn(move || StartLock::acquire(&p2, HANG, |_| {}).map(|_| ()));
        std::thread::sleep(Duration::from_millis(250));
        drop(first);
        assert!(
            t.join().unwrap().is_ok(),
            "the waiter got the lock after the release"
        );
    }

    #[test]
    fn the_isolating_environment_points_at_the_instance_and_turns_agent_mode_on() {
        let s = session_in(Path::new("/private/tmp"), "a1").unwrap();
        let env = app_env(&s, Path::new("/x/atlas"));
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("HOME"), Some("/private/tmp/atlas-agent-a1/home"));
        assert_eq!(
            get("ATLAS_HOSTD_DIR"),
            Some("/private/tmp/atlas-agent-a1/hostd")
        );
        assert_eq!(
            get("ATLAS_DEBUG_SOCK"),
            Some("/private/tmp/atlas-agent-a1/debug.sock")
        );
        assert_eq!(get("ATLAS_AGENT"), Some("1"));
    }

    /// The agent display exists only if the socket (and so the bridge) can bind: macOS refuses paths over 103 bytes.
    #[test]
    fn a_socket_path_macos_cannot_bind_is_refused_up_front() {
        let long = "x".repeat(24);
        let deep = PathBuf::from(format!("/private/tmp/{}", "d".repeat(80)));
        assert!(session_in(&deep, &long).is_err());
        assert!(session_in(Path::new("/private/tmp"), &long).is_ok());
    }

    #[test]
    fn names_are_short_safe_directory_components() {
        for bad in ["", "../x", "a/b", "a b", "ü", &"x".repeat(25), ".."] {
            assert!(valid_name(bad).is_err(), "{bad:?}");
        }
        for ok in ["a1", "capture-1", "My_agent"] {
            assert!(valid_name(ok).is_ok(), "{ok:?}");
        }
    }

    #[test]
    fn the_next_name_skips_instances_that_exist() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(next_name(d.path()), "a1");
        std::fs::create_dir(d.path().join("atlas-agent-a1")).unwrap();
        std::fs::create_dir(d.path().join("atlas-agent-a2")).unwrap();
        assert_eq!(next_name(d.path()), "a3");
        assert_eq!(existing(d.path()), ["a1", "a2"]);
    }

    /// Verifies the invariant the user cares about: `--scratch` never leaks his projects or secrets into an instance.
    #[test]
    fn scratch_copies_only_the_desktop_config_files_never_projects_tokens_or_sockets() {
        let user = tempfile::tempdir().unwrap();
        let atlas = user.path().join(".atlas");
        std::fs::create_dir_all(atlas.join("desktop/nested")).unwrap();
        std::fs::write(atlas.join("desktop/settings.json"), "{\"theme\":\"dark\"}").unwrap();
        std::fs::write(atlas.join("desktop/projects.json"), "[\"/secret/project\"]").unwrap();
        std::fs::write(atlas.join("desktop/nested/x.json"), "{}").unwrap();
        std::fs::write(atlas.join("hostd.token"), "TOKEN").unwrap();
        std::fs::write(atlas.join("projects.json"), "[\"/secret\"]").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", atlas.join("desktop/leak")).unwrap();

        let root = tempfile::tempdir().unwrap();
        let s = session_in(root.path(), "a1").unwrap();
        assert_eq!(seed_scratch(user.path(), &s).unwrap(), 1);
        let copied: Vec<_> = walk(&s.home());
        assert_eq!(copied, [".atlas/desktop/settings.json"], "{copied:?}");
    }

    #[test]
    fn scratch_without_a_user_config_is_an_empty_home_not_an_error() {
        let user = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let s = session_in(root.path(), "a1").unwrap();
        assert_eq!(seed_scratch(user.path(), &s).unwrap(), 0);
        assert!(s.home().join(".atlas/desktop").is_dir());
    }

    fn walk(dir: &Path) -> Vec<String> {
        let mut out = vec![];
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push(p.strip_prefix(dir).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        out.sort();
        out
    }

    /// Incident (first-user pass of 1.5.0-alpha.25 on Linux, #289): every agent instance died about a minute after it
    /// started. The instance's session was recorded only in the user's registry (`~/.atlas/hygiene`), but its own
    /// hostd sweeps `<hostd dir>/hygiene`, where nobody had registered it: the compositor, the bus, the app and the
    /// WebKit processes all carry the tag and were reaped as orphans of an unknown session once older than the grace.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_instances_own_hostd_knows_its_session_and_never_reaps_it() {
        use atlas_core::hygiene::{
            REGISTRATION_GRACE_SECS, SESSION_ENV, Tagged, classify, now_secs,
        };
        let root = tempfile::tempdir().unwrap();
        let s = session_in(root.path(), "a1").unwrap();
        std::fs::create_dir_all(s.hostd()).unwrap();
        let session = atlas_core::hygiene::new_session_id();
        // A real process of the instance: tagged like sway, dbus and the app are. Its owner (the app) is this test.
        let mut child = Command::new("sleep")
            .arg("30")
            .env(SESSION_ENV, &session)
            .spawn()
            .unwrap();
        let user = tempfile::tempdir().unwrap();
        register_instance(
            &Registry::at(user.path()),
            &s,
            &session,
            std::process::id(),
            "a1",
        );

        // The registry hostd opens for this instance (its dir is ATLAS_HOSTD_DIR), read the way hostd reads it.
        let hostd_view = Registry::in_existing(&atlas_host::paths::hygiene_base(
            &atlas_host::paths::scrollback_dir(&s.hostd()),
        ));
        let tagged = atlas_core::procs::tagged(SESSION_ENV, &session);
        assert!(tagged.iter().any(|p| p.pid == child.id()), "{tagged:?}");
        // The instance's tag names a session and no owner registry: hostd takes it for its own only
        // because the registry above records it.
        let tagged: Vec<_> = tagged
            .into_iter()
            .map(|proc| Tagged {
                proc,
                session: session.clone(),
                owner: None,
            })
            .collect();
        let later = now_secs() + REGISTRATION_GRACE_SECS + 5;
        let scan = classify(
            &hostd_view.owner_id(),
            &tagged,
            &hostd_view.roots(),
            &hostd_view.members(),
            &atlas_core::procs::table(),
            later,
        );
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            scan.orphans.is_empty(),
            "hostd would reap a live instance: {:?}",
            scan.orphans
        );
        assert_eq!(scan.live, 1);
    }

    /// An instance on `root` as a start leaves it, its app already gone.
    fn an_instance(root: &Path, registry: &Registry, name: &str) -> (Session, Record) {
        let s = session_in(root, name).unwrap();
        std::fs::create_dir_all(s.hostd()).unwrap();
        let mut app = Command::new("true").spawn().unwrap();
        let pid = app.id();
        register_instance(registry, &s, "s1", pid, name);
        app.wait().unwrap();
        // Past the grace a sweep gives a brand-new directory.
        let mut dir = registry.dirs().pop().unwrap();
        dir.created_at = 0;
        registry.add_dir(dir).unwrap();
        let rec = Record {
            name: name.into(),
            pid,
            socket: s.socket(),
            hostd: s.hostd(),
            exe: "/bin/true".into(),
            aux: vec![],
            session: "s1".into(),
            env: vec![("HOME".into(), "h".into())],
        };
        std::fs::write(s.record(), serde_json::to_string(&rec).unwrap()).unwrap();
        (s, rec)
    }

    /// Incident (#1439 walk): quitting an instance to open it again let the hygiene sweep delete its directory, also
    /// while the app was starting. The process restarting it holds it; once that one dies it is reclaimed as usual.
    #[test]
    fn a_quit_instance_survives_the_sweep_only_while_something_restarts_it() {
        use atlas_core::hygiene::enforce_caps;
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let registry = Registry::at(user.path());
        let (s, rec) = an_instance(root.path(), &registry, "a1");
        assert_eq!(enforce_caps(&registry, true).dirs_removed, 1);

        let mut restarter = Command::new("sleep").arg("60").spawn().unwrap();
        let owner = Owner {
            pid: restarter.id(),
            start: atlas_core::procs::start_time(restarter.id()).unwrap(),
        };
        hold_instance(&registry, &s, &rec.session, owner).unwrap();
        assert_eq!(enforce_caps(&registry, false).dirs_removed, 0);
        registry.prune().unwrap();
        assert_eq!(enforce_caps(&registry, false).dirs_removed, 0);
        assert!(s.record().is_file());

        restarter.kill().unwrap();
        restarter.wait().unwrap();
        assert_eq!(enforce_caps(&registry, false).dirs_removed, 1);
        assert!(!s.dir.exists(), "a dead instance leaves no directory");
    }

    #[test]
    fn only_a_recorded_instance_of_ours_can_be_restarted() {
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let registry = Registry::at(user.path());
        an_instance(root.path(), &registry, "ok");
        assert_eq!(restartable(root.path(), "ok").unwrap().1.session, "s1");
        std::fs::create_dir(root.path().join("atlas-agent-bare")).unwrap();
        std::os::unix::fs::symlink(
            root.path().join("atlas-agent-ok"),
            root.path().join("atlas-agent-link"),
        )
        .unwrap();
        for name in ["nobody", "bare", "link", "../ok"] {
            assert!(restartable(root.path(), name).is_err(), "{name}");
        }
    }

    /// The app is asked to quit, as the user's Quit does; it is never signalled, so an app that does not leave is
    /// left running and reported.
    #[test]
    fn a_restart_quits_the_app_by_asking_it() {
        use std::io::{BufRead, BufReader, Write};
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("d.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let mut app = Command::new("sleep").arg("60").spawn().unwrap();
        let rec = Record {
            name: "a1".into(),
            pid: app.id(),
            socket: sock,
            hostd: dir.path().into(),
            exe: running_exe(app.id()).unwrap(),
            aux: vec![],
            session: "s1".into(),
            env: vec![],
        };
        let answer = move |then: fn(u32), pid: u32| {
            let listener = listener.try_clone().unwrap();
            std::thread::spawn(move || {
                let (conn, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&conn).read_line(&mut line).unwrap();
                then(pid);
                (&conn)
                    .write_all(b"{\"ok\":true,\"result\":null}\n")
                    .unwrap();
                line
            })
        };
        let deaf = answer(|_| {}, rec.pid);
        assert!(quit_app(&rec, Duration::from_millis(300)).is_err());
        assert!(deaf.join().unwrap().contains("app_quit"));
        assert!(app.try_wait().unwrap().is_none(), "no signal was sent");

        // SAFETY: the pid of the child this test started.
        let obeys = answer(
            |pid| unsafe { _ = libc::kill(pid as libc::pid_t, libc::SIGTERM) },
            rec.pid,
        );
        let reaper = std::thread::spawn(move || app.wait());
        quit_app(&rec, HANG).unwrap();
        obeys.join().unwrap();
        reaper.join().unwrap().unwrap();
    }

    #[test]
    fn the_ready_line_carries_the_socket_an_agent_exports() {
        let s = session_in(Path::new("/private/tmp"), "a1").unwrap();
        assert_eq!(
            ready_line(&s, 42),
            "atlas-agent ready name=a1 pid=42 ATLAS_DEBUG_SOCK=/private/tmp/atlas-agent-a1/debug.sock"
        );
    }

    #[test]
    fn stop_only_signals_a_pid_that_still_runs_the_recorded_executable() {
        // a recycled pid belongs to some other program: never the one we started
        assert!(exe_matches(
            Path::new("/a/atlas-desktop"),
            Path::new("/a/atlas-desktop")
        ));
        assert!(!exe_matches(
            Path::new("/usr/bin/vim"),
            Path::new("/a/atlas-desktop")
        ));
    }

    /// Incident (first agent run): `--agent` failed with "No Cargo workspace found" from any directory but the repo,
    /// although the CLI itself is `<repo>/target/debug/atlas` and so knows where the debug app is.
    #[test]
    fn the_repo_is_found_from_the_cli_binary_when_cwd_is_elsewhere() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("target/debug")).unwrap();
        std::fs::write(d.path().join("Cargo.toml"), "[workspace]\n").unwrap();
        let exe = d.path().join("target/debug/atlas");
        assert_eq!(repo_of_exe(&exe).unwrap(), d.path());
        // a release-installed CLI is not inside a checkout
        assert!(repo_of_exe(Path::new("/Users/x/.atlas/bin/atlas")).is_none());
        // a `target/debug/atlas` whose parent is not a workspace is not a checkout either
        let e = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(e.path().join("target/debug")).unwrap();
        assert!(repo_of_exe(&e.path().join("target/debug/atlas")).is_none());
    }

    #[test]
    fn a_missing_debug_build_says_how_to_build_it() {
        let d = tempfile::tempdir().unwrap();
        let e = find_app(d.path()).unwrap_err().to_string();
        assert!(
            e.contains("cargo build") && e.contains("desktop:build"),
            "{e}"
        );
        std::fs::create_dir_all(d.path().join("target/debug")).unwrap();
        std::fs::write(d.path().join("target/debug/atlas-desktop"), "").unwrap();
        assert!(
            find_app(d.path())
                .unwrap()
                .ends_with("target/debug/atlas-desktop")
        );
    }
}
