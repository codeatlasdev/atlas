//! hostd as a service: who may register it, how a client asks for it, the job's own process (`atlas hostd
//! --supervise`) and how a running hostd moves into the job without losing a terminal.
//!
//! The job does not run hostd itself: it runs a supervisor that starts hostd as a child and watches `hostd.pid`. A
//! live upgrade replaces hostd with a child of the old one, which stays in the job's coalition, while a job whose own
//! process was hostd would end with the old one. A hostd started the old way hands its terminals to a hostd that the
//! supervisor starts, through the old one's own child, which only forwards the hand-over ([`relay`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Manager, Problem, Service};
use crate::client::HostClient;
use crate::paths;

/// The launchd label, and the name of the systemd unit.
const LABEL: &str = "dev.atlas.hostd";
const UNIT: &str = "atlas-hostd";
/// The only labels [`ENV_LABEL`] may name: a test can never register over the real service.
pub const TEST_PREFIX: &str = "dev.atlas.test.";
/// Tests: the label and the folder of a throwaway service.
pub const ENV_LABEL: &str = "ATLAS_SERVICE_LABEL";
pub const ENV_DIR: &str = "ATLAS_SERVICE_DIR";
/// `0`: never register hostd with the service manager.
pub const ENV_OFF: &str = "ATLAS_HOSTD_SERVICE";
/// Settings that change how one hostd behaves and that a service would not have.
const SPECIAL: [&str; 4] = [
    "ATLAS_CREW_HOST",
    "ATLAS_MOBILE_RELAY",
    "ATLAS_MOBILE_LOOPBACK",
    "ATLAS_HOSTD_IDLE_SECS",
];

/// What decides whether this process may register a service. A value, so that the refusals are tested without
/// touching the machine.
pub(crate) struct Surroundings {
    /// The home the user database gives, whatever `$HOME` says.
    pub account_home: Option<PathBuf>,
    pub env: Vec<(String, OsString)>,
    pub debug_build: bool,
    pub root: bool,
    /// Linux: the service may end at the last logout and this process would not (an SSH login without lingering).
    /// Its hostd is better left where it is.
    pub service_ends_first: bool,
}

impl Surroundings {
    fn here() -> Self {
        #[cfg(unix)]
        let root = atlas_core::sys::euid() == 0;
        #[cfg(windows)]
        let root = false;
        Self {
            account_home: atlas_core::sys::account_home(),
            env: std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v)))
                .collect(),
            debug_build: cfg!(debug_assertions),
            root,
            service_ends_first: cfg!(target_os = "linux")
                && super::linger() != Some(true)
                && !std::fs::read_to_string("/proc/self/cgroup")
                    .is_ok_and(|c| c.contains("/user@")),
        }
    }

    fn var(&self, name: &str) -> Option<&OsString> {
        self.env.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

/// Where the definition goes and what it carries.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub label: String,
    pub folder: PathBuf,
    pub env: Vec<(String, String)>,
}

fn same(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(a) == real(b)
}

fn folder_in(home: &Path, manager: Manager) -> PathBuf {
    match manager {
        Manager::Launchd => home.join("Library/LaunchAgents"),
        Manager::Systemd => home.join(".config/systemd/user"),
    }
}

/// The real service is for one hostd only: the account's own `~/.atlas`, asked for by a release build of that user
/// with nothing special set. Another `ATLAS_HOSTD_DIR` or `HOME` (agents, tests, labs, Atlas Dev) never registers.
pub(crate) fn target(s: &Surroundings, manager: Manager, dir: &Path) -> Option<Target> {
    if s.var(ENV_OFF).is_some_and(|v| v == "0") || s.root || s.service_ends_first {
        return None;
    }
    let account = s.account_home.as_deref()?;
    let real_dir = account.join(".atlas");
    if let Some(label) = s.var(ENV_LABEL) {
        let label = label.to_str()?;
        let folder = PathBuf::from(s.var(ENV_DIR)?);
        let throwaway = label.starts_with(TEST_PREFIX)
            && !same(dir, &real_dir)
            && !same(&folder, &folder_in(account, manager));
        // A throwaway job gets the settings of the process that registers it: launchd would give it the real home.
        return throwaway.then(|| Target {
            label: label.to_string(),
            folder,
            env: s
                .env
                .iter()
                .filter(|(k, _)| {
                    k == "HOME"
                        || k == ENV_LABEL
                        || k == ENV_DIR
                        || k.starts_with("ATLAS_MOBILE_")
                        || k.starts_with("ATLAS_HOSTD_")
                })
                .filter_map(|(k, v)| Some((k.clone(), v.to_str()?.to_string())))
                .collect(),
        });
    }
    let home_is_real = s.var("HOME").is_some_and(|h| same(Path::new(h), account));
    let dir_env_is_real = s
        .var(paths::DIR_ENV)
        .is_none_or(|d| same(Path::new(d), &real_dir));
    if s.debug_build
        || !home_is_real
        || !dir_env_is_real
        || !same(dir, &real_dir)
        || SPECIAL.iter().any(|k| s.var(k).is_some())
    {
        return None;
    }
    Some(Target {
        label: match manager {
            Manager::Launchd => LABEL.into(),
            Manager::Systemd => UNIT.into(),
        },
        folder: folder_in(account, manager),
        env: Vec::new(),
    })
}

/// Which `atlas` the definition names: the one asking, except that the installed one at `~/.atlas/bin`, which updates
/// replace in place, wins and stays, and that a copy that will not be there later (a disk image, a translocated app)
/// is never written. `None`: nothing else runs.
fn program_of(installed: Option<PathBuf>, asked: &Path, home: &Path) -> Option<PathBuf> {
    let stable = home
        .join(".atlas/bin")
        .join(atlas_core::paths::exe("atlas"));
    let installed = installed.filter(|p| atlas_core::paths::is_executable(p));
    if asked == stable || installed.as_ref() == Some(&stable) {
        return Some(stable);
    }
    let text = asked.to_string_lossy();
    if text.starts_with("/Volumes/") || text.contains("/AppTranslocation/") {
        return installed;
    }
    Some(asked.to_path_buf())
}

/// The service of the hostd at `dir`, run with `program`; `None` where this hostd must not be one.
pub fn for_dir(dir: &Path, program: &Path) -> Option<Service> {
    let manager = Manager::here()?;
    let s = Surroundings::here();
    let t = target(&s, manager, dir)?;
    let mut svc = Service {
        manager,
        label: t.label,
        program: PathBuf::new(),
        args: vec![
            "hostd".into(),
            "--supervise".into(),
            "--dir".into(),
            dir.to_string_lossy().into_owned(),
        ],
        env: t.env,
        log: paths::log(dir),
        folder: t.folder,
    };
    let home = s.account_home.unwrap_or_default();
    svc.program = program_of(svc.installed_program(), program, &home)?;
    Some(svc)
}

/// The real definition file under `home`, installed or not.
pub fn definition_file(home: &Path) -> Option<PathBuf> {
    let manager = Manager::here()?;
    let name = match manager {
        Manager::Launchd => format!("{LABEL}.plist"),
        Manager::Systemd => format!("{UNIT}.service"),
    };
    Some(folder_in(home, manager).join(name))
}

/// The last reason a client could not get hostd from the service, kept until it works.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recorded {
    /// `disabled` | `start_failed`
    pub code: String,
    pub detail: String,
}

fn problem_file(dir: &Path) -> PathBuf {
    dir.join("hostd.service.problem")
}

fn recorded(dir: &Path) -> Option<Recorded> {
    serde_json::from_slice(&std::fs::read(problem_file(dir)).ok()?).ok()
}

fn record(dir: &Path, problem: &Problem) {
    let r = match problem {
        Problem::Disabled => Recorded {
            code: "disabled".into(),
            detail: String::new(),
        },
        Problem::Failed(why) => Recorded {
            code: "start_failed".into(),
            detail: why.clone(),
        },
    };
    // i18n-ignore: log
    eprintln!("atlas: hostd service: {} {}", r.code, r.detail);
    let _ = std::fs::write(problem_file(dir), json!(r).to_string());
}

/// Register and start, one client at a time: the app and the CLI often ask at the same moment.
pub fn register(svc: &Service, dir: &Path) -> Result<(), Problem> {
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("hostd.service.lock"))
        .map_err(|e| Problem::Failed(e.to_string()))?;
    let until = Instant::now() + Duration::from_secs(10);
    // Held until `lock` drops. A holder that hangs is not waited for: the registration is idempotent.
    while !atlas_core::sys::try_lock(&lock).unwrap_or(true) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    svc.install()?;
    svc.start()
}

/// How long a client waits for the service's hostd before it starts one itself.
const START_WAIT: Duration = Duration::from_secs(8);

/// Ask the service manager for hostd and connect to it. `None` (with the reason recorded) means the caller starts one
/// itself, the old way: a broken service is never no hostd at all.
pub async fn connect(svc: Service, dir: &Path, client: &str) -> Option<HostClient> {
    let (s, d) = (svc.clone(), dir.to_path_buf());
    let registered = tokio::task::spawn_blocking(move || register(&s, &d)).await;
    if let Ok(Err(e)) = registered {
        record(dir, &e);
        return None;
    }
    let until = Instant::now() + START_WAIT;
    let mut last = String::new();
    let mut kick = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
        match HostClient::connect_dir(dir, client).await {
            Ok(c) => {
                let _ = std::fs::remove_file(problem_file(dir));
                return Some(c);
            }
            Err(e) => last = format!("{e:#}"),
        }
        // A job that was just leaving after a `shutdown` took the start for itself: ask again.
        if Instant::now() >= kick {
            kick += Duration::from_secs(1);
            let s = svc.clone();
            let _ = tokio::task::spawn_blocking(move || s.start()).await;
        }
    }
    record(
        dir,
        &Problem::Failed(format!("hostd did not answer: {last}")),
    );
    None
}

fn pid_in_file(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(paths::pid(dir))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn takeover_request(dir: &Path) -> PathBuf {
    dir.join("hostd.takeover")
}

/// A hostd that lived less than this before it died is in a crash loop: wait before the next one.
const CRASH_LOOP: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// The job's own process (`atlas hostd --supervise`): keep one hostd running in `dir`, whoever started it, until one
/// leaves cleanly (idle, `--stop`: it removes its pid file). The pid lock stays the judge of who serves.
pub async fn supervise(dir: &Path, program: &Path) -> anyhow::Result<()> {
    let mut children: Vec<std::process::Child> = Vec::new();
    // The last pid found to be a hostd of `dir`, so that it is not looked up with `ps` four times a second.
    let mut known = None;
    let mut spawned: Option<Instant> = None;
    let mut crashes = 0u32;
    let mut succeeded = false;
    loop {
        if let Ok(request) = std::fs::read_to_string(takeover_request(dir)) {
            let _ = std::fs::remove_file(takeover_request(dir));
            // The successor is the program the upgrade named, which need not be this job's own.
            if let Some((sock, program)) = request.split_once('\n') {
                children.push(start_hostd(dir, Path::new(program), Some(sock))?);
            }
        }
        children.retain_mut(|c| match c.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                succeeded = status.success();
                false
            }
            Err(_) => false,
        });
        let holder = pid_in_file(dir).filter(|&pid| {
            atlas_core::sys::pid_alive(pid)
                && (known == Some(pid)
                    || children.iter().any(|c| c.id() == pid)
                    || crate::client::live_hostd_pid(dir) == Some(pid))
        });
        if holder.is_some() {
            known = holder;
        } else if children.is_empty() {
            if !paths::pid(dir).exists() && (known.is_some() || succeeded) {
                return Ok(());
            }
            match spawned {
                Some(at) if at.elapsed() < CRASH_LOOP => {
                    tokio::time::sleep(Duration::from_secs(1 << crashes.min(3))).await;
                    crashes += 1;
                }
                _ => crashes = 0,
            }
            known = None;
            spawned = Some(Instant::now());
            children.push(start_hostd(dir, program, None)?);
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

fn start_hostd(
    dir: &Path,
    program: &Path,
    takeover: Option<&str>,
) -> std::io::Result<std::process::Child> {
    let mut cmd = std::process::Command::new(program);
    cmd.arg("hostd")
        .arg("--dir")
        .arg(dir)
        .env(paths::DIR_ENV, dir)
        .stdin(std::process::Stdio::null());
    if let Some(sock) = takeover {
        cmd.arg("--takeover").arg(sock).arg("--supervised");
    }
    // Its own session: stopping the job (a new definition, an uninstall) ends the supervisor and not the terminals.
    atlas_core::sys::spawn_detached(&mut cmd)
}

/// How long the relay waits for the service to start the successor: within the old hostd's own wait.
#[cfg(unix)]
const SUCCESSOR_WAIT: Duration = Duration::from_secs(8);

/// Run by the child an old hostd started to take over (`--takeover`), when this hostd should run in the service and
/// this child does not: have the service start the successor and forward the hand-over to it. `false`: nothing was
/// consumed, so this process takes over itself, as before.
#[cfg(unix)]
pub async fn relay(dir: &Path, old: &Path) -> bool {
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    let (dir, old) = (dir.to_path_buf(), old.to_path_buf());
    tokio::task::spawn_blocking(move || {
        let Some(svc) = for_dir(&dir, &program) else {
            return false;
        };
        if svc.contains(std::process::id()) {
            return false;
        }
        relay_to(&svc, &dir, &old).unwrap_or_else(|e| {
            record(&dir, &e);
            false
        })
    })
    .await
    .unwrap_or(false)
}

#[cfg(unix)]
fn relay_to(svc: &Service, dir: &Path, old: &Path) -> Result<bool, Problem> {
    use std::os::unix::net::{UnixListener, UnixStream};
    let failed = |e: std::io::Error| Problem::Failed(format!("takeover: {e}"));
    let sock = crate::handoff::handoff_socket(dir, std::process::id());
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).map_err(failed)?;
    listener.set_nonblocking(true).map_err(failed)?;
    let program = std::env::current_exe().map_err(failed)?;
    let request = format!("{}\n{}", sock.display(), program.display());
    paths::write_private(&takeover_request(dir), request.as_bytes()).map_err(failed)?;
    let accept = || -> Result<UnixStream, Problem> {
        register(svc, dir)?;
        let until = Instant::now() + SUCCESSOR_WAIT;
        loop {
            match listener.accept() {
                Ok((s, _)) => {
                    let peer = atlas_core::sys::peer_cred(&s).map_err(failed)?;
                    if peer.uid == atlas_core::sys::euid() {
                        s.set_nonblocking(false).map_err(failed)?;
                        return Ok(s);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(failed(e)),
            }
        }
    };
    let new = accept();
    let _ = std::fs::remove_file(takeover_request(dir));
    let _ = std::fs::remove_file(&sock);
    let new = new?;
    // Connected only now: until here the old hostd has seen nobody, and this process can still take over itself.
    let old = UnixStream::connect(old).map_err(failed)?;
    if let Err(e) = crate::handoff::forward(&old, &new) {
        // The old hostd sees the stream end and goes on serving, unless the successor had confirmed.
        record(dir, &failed(e));
    }
    Ok(true)
}

/// What `atlas hostd --check --json` and `atlas doctor` say of who runs hostd. The keys are stable.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// `launchd` | `systemd` | null (no service manager here).
    pub manager: Option<&'static str>,
    /// Whether this hostd may be a service at all (the user's own `~/.atlas`, a release build).
    pub eligible: bool,
    pub label: Option<String>,
    pub file: Option<PathBuf>,
    pub installed: bool,
    pub loaded: bool,
    pub disabled: bool,
    pub program: Option<PathBuf>,
    /// `service` | `detached` | null (no hostd runs).
    pub run_by: Option<&'static str>,
    /// `disabled` | `not_installed` | `program_missing` | `outside_service` | `start_failed` | null.
    pub problem: Option<String>,
    pub detail: Option<String>,
    /// The command that fixes `problem`.
    pub fix: Option<String>,
    /// Linux: whether the unit outlives the last logout. Never changed by Atlas.
    pub linger: Option<bool>,
}

/// The one command that fixes a problem.
const FIX: &str = "atlas hostd --install-service";

/// `pid`: the hostd that serves `dir` now, when one does.
pub fn report(dir: &Path, program: &Path, pid: Option<u32>) -> Report {
    let manager = Manager::here();
    let svc = for_dir(dir, program);
    let mut r = Report {
        manager: manager.map(Manager::name),
        eligible: svc.is_some(),
        label: None,
        file: None,
        installed: false,
        loaded: false,
        disabled: false,
        program: None,
        run_by: pid.map(|_| "detached"),
        problem: None,
        detail: None,
        fix: None,
        linger: super::linger(),
    };
    let Some(svc) = svc else {
        return r;
    };
    r.label = Some(svc.label.clone());
    r.file = Some(svc.file());
    r.installed = svc.installed();
    r.loaded = svc.loaded();
    r.disabled = svc.disabled();
    r.program = svc.installed_program();
    if pid.is_some_and(|p| svc.contains(p)) {
        r.run_by = Some("service");
    }
    let (problem, fix) = if r.disabled {
        let fix = match svc.manager {
            Manager::Launchd => format!("launchctl enable {} && {FIX}", svc.target()),
            Manager::Systemd => format!("systemctl --user unmask {} && {FIX}", svc.unit_name()),
        };
        (Some("disabled"), Some(fix))
    } else if !r.installed {
        (Some("not_installed"), Some(FIX.into()))
    } else if r
        .program
        .as_deref()
        .is_none_or(|p| !atlas_core::paths::is_executable(p))
    {
        (Some("program_missing"), Some(FIX.into()))
    } else if r.run_by == Some("detached") {
        (Some("outside_service"), Some(FIX.into()))
    } else {
        (None, None)
    };
    r.problem = problem.map(str::to_string);
    r.fix = fix;
    if let Some(last) = recorded(dir)
        && r.run_by != Some("service")
    {
        r.detail = Some(last.detail).filter(|d| !d.is_empty());
        if r.problem.is_none() {
            r.problem = Some(last.code);
            r.fix = Some(FIX.into());
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surroundings(account: &Path, env: &[(&str, &Path)]) -> Surroundings {
        Surroundings {
            account_home: Some(account.into()),
            env: env
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.as_os_str().to_owned()))
                .collect(),
            debug_build: false,
            root: false,
            service_ends_first: false,
        }
    }

    // Agents, tests and labs run hostd with their own dir or home: none of them may touch the user's service.
    #[test]
    fn only_the_accounts_own_home_and_hostd_dir_register_the_real_service() {
        let account = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let (a, o) = (account.path(), other.path());
        let real = a.join(".atlas");
        let at = |env: &[(&str, &Path)], dir: &Path| {
            target(&surroundings(a, env), Manager::Launchd, dir).map(|t| t.label)
        };
        assert_eq!(at(&[("HOME", a)], &real).as_deref(), Some(LABEL));
        // hostd's own children inherit the dir it was started with.
        assert_eq!(
            at(&[("HOME", a), (paths::DIR_ENV, &real)], &real).as_deref(),
            Some(LABEL)
        );
        assert_eq!(at(&[("HOME", o)], &real), None, "another HOME");
        assert_eq!(at(&[], &real), None, "no HOME");
        assert_eq!(at(&[("HOME", a), (paths::DIR_ENV, o)], &real), None);
        assert_eq!(at(&[("HOME", a)], o), None, "another hostd dir");
        assert_eq!(at(&[("HOME", a)], &real.join("dev")), None);
        for special in SPECIAL {
            assert_eq!(at(&[("HOME", a), (special, o)], &real), None, "{special}");
        }
        assert_eq!(at(&[("HOME", a), (ENV_OFF, Path::new("0"))], &real), None);
        for (debug_build, root, ends) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut s = surroundings(a, &[("HOME", a)]);
            (s.debug_build, s.root, s.service_ends_first) = (debug_build, root, ends);
            assert_eq!(target(&s, Manager::Launchd, &real), None);
        }
    }

    #[test]
    fn a_test_label_can_never_name_the_real_service_or_its_folder() {
        let account = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let (a, o) = (account.path(), other.path());
        let at = |label: &str, folder: &Path, dir: &Path| {
            let env = [
                (ENV_LABEL, Path::new(label)),
                (ENV_DIR, folder),
                ("HOME", o),
            ];
            target(&surroundings(a, &env), Manager::Launchd, dir)
        };
        let ok = at("dev.atlas.test.x", o, o).unwrap();
        assert_eq!(
            (ok.label.as_str(), ok.folder.as_path()),
            ("dev.atlas.test.x", o)
        );
        assert!(ok.env.iter().any(|(k, v)| k == "HOME" && Path::new(v) == o));
        assert_eq!(at(LABEL, o, o), None, "the real label");
        assert_eq!(
            at("dev.atlas.test.x", &a.join("Library/LaunchAgents"), o),
            None
        );
        assert_eq!(at("dev.atlas.test.x", o, &a.join(".atlas")), None);
    }

    #[test]
    fn the_definition_keeps_a_program_that_runs_and_takes_the_installed_one() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let installed = h.join(".atlas/bin").join(atlas_core::paths::exe("atlas"));
        let me = std::env::current_exe().unwrap();
        std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
        std::fs::copy(&me, &installed).unwrap();
        let app = Path::new("/Applications/Atlas.app/Contents/MacOS/atlas");
        let image = Path::new("/Volumes/Atlas/Atlas.app/Contents/MacOS/atlas");
        assert_eq!(program_of(None, &installed, h), Some(installed.clone()));
        assert_eq!(program_of(Some(installed.clone()), app, h), Some(installed));
        // The one that asks, after an install elsewhere moved or a package replaced it.
        assert_eq!(program_of(Some(me.clone()), app, h), Some(app.into()));
        assert_eq!(program_of(Some(me.clone()), image, h), Some(me));
        assert_eq!(program_of(Some(h.join("gone")), image, h), None);
    }
}
