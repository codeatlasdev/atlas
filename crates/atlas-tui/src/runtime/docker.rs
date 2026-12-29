use atlas_core::sys::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::io::AsyncReadExt as _;
use tokio::process::Command;
use tokio::sync::watch;

use super::health;
use super::note::Note;

/// How long the daemon gets to answer before it counts as down: a project whose Docker is off says so
/// this fast, and a daemon that hangs (Docker Desktop half started) never holds a start.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a question after `up` may take before it counts as unanswered.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct DockerManager {
    compose_file: PathBuf,
    root_dir: PathBuf,
    /// One `compose up` of this project at a time.
    lock: Arc<tokio::sync::Mutex<()>>,
}

/// Why a [`DockerManager::up`] did not bring the containers up.
#[derive(Debug)]
pub enum UpError {
    /// The daemon cannot be reached (down, not installed, not allowed): worth trying again once it answers.
    NoDaemon(Note),
    Failed(Note),
    /// Every service that asked for it was stopped meanwhile.
    Cancelled,
}

impl DockerManager {
    pub fn new(compose_file: &str, root_dir: &Path) -> Self {
        Self {
            compose_file: root_dir.join(compose_file),
            root_dir: root_dir.to_path_buf(),
            lock: Arc::default(),
        }
    }

    fn compose(&self) -> Command {
        let mut cmd = docker_command();
        cmd.args(["compose", "-f"]);
        cmd.arg(&self.compose_file);
        cmd.current_dir(&self.root_dir);
        cmd
    }

    /// `docker compose up -d` for `services` (all of the project when empty, or when one of them is not a
    /// compose service). A daemon that is only slow is not waited out when `ports` (theirs) all answer.
    /// A `restart` of one compose service then runs `compose restart --no-deps` for its container, when that one
    /// was already running and `up` kept it; `Ok(Some)` says what was done instead.
    /// `cancel` resolves when its senders are gone: the compose tree is then ended.
    /// Never prints: callers run inside the TUI's alternate screen.
    pub async fn up(
        &self,
        services: &[String],
        ports: &[u16],
        restart: bool,
        cancel: &mut watch::Receiver<()>,
    ) -> Result<Option<Note>, UpError> {
        let _one = tokio::select! {
            guard = self.lock.lock() => guard,
            _ = cancel.changed() => return Err(UpError::Cancelled),
        };
        match probe().await {
            Ok(()) => {}
            Err(Miss::Gone(reason)) => return Err(UpError::NoDaemon(reason)),
            Err(Miss::Silent) if all_answer(ports).await => {}
            Err(Miss::Silent) => return Err(UpError::NoDaemon(daemon_down())),
        }
        let known = self.compose_services(services).await;
        let one = restart && !known.is_empty();
        let before = if one {
            self.running(known, cancel).await?
        } else {
            Vec::new()
        };
        self.up_twice(known, cancel).await?;
        // A new container has a new id: `up` already started that one afresh.
        if !before.is_empty() && self.running(known, cancel).await? == before {
            let mut cmd = self.compose();
            cmd.args(["restart", "--no-deps"]).args(known);
            done(run_tree(cmd, stopped(cancel)).await)?;
        }
        if let Some(reason) = self.unpublished(known).await {
            return Err(UpError::Failed(reason));
        }
        Ok((restart && known.is_empty()).then(|| {
            Note::new(
                "docker.restart_whole",
                json!({"service": services.join(", ")}),
            )
        }))
    }

    /// The ids of the containers of `services` that run now.
    async fn running(
        &self,
        services: &[String],
        cancel: &mut watch::Receiver<()>,
    ) -> Result<Vec<String>, UpError> {
        let mut cmd = self.compose();
        cmd.args(["ps", "-q", "--status", "running"]).args(services);
        let out = done(run_tree(cmd, stopped(cancel)).await)?;
        let mut ids: Vec<String> = out.split_whitespace().map(String::from).collect();
        ids.sort_unstable();
        Ok(ids)
    }

    /// `compose up -d`, a second time when the first fails.
    async fn up_twice(
        &self,
        services: &[String],
        cancel: &mut watch::Receiver<()>,
    ) -> Result<(), UpError> {
        let mut last = UpError::Cancelled;
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(2)) => {}
                    _ = cancel.changed() => return Err(UpError::Cancelled),
                }
            }
            let mut cmd = self.compose();
            cmd.args(["up", "-d"]).args(services);
            match done(run_tree(cmd, stopped(cancel)).await) {
                Ok(_) => return Ok(()),
                Err(UpError::Cancelled) => return Err(UpError::Cancelled),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// `names` when the compose file has every one of them as a service, else nothing (the whole project).
    async fn compose_services<'a>(&self, names: &'a [String]) -> &'a [String] {
        if names.is_empty() {
            return names;
        }
        let mut cmd = self.compose();
        cmd.args(["config", "--services"]);
        let ran = run_tree(cmd, tokio::time::sleep(PROBE_TIMEOUT)).await;
        let Ok(Some((_, listed, _))) = ran else {
            return &[];
        };
        let all_known = names.iter().all(|n| listed.lines().any(|l| l.trim() == n));
        if all_known { names } else { &[] }
    }

    /// `up -d` succeeding does not mean the ports are published: a second `up` of a project whose port another
    /// checkout holds exits 0 and starts the container with none. What answers on that port is then the other
    /// checkout's database, so it is a failure. A docker that cannot answer the question is not one.
    async fn unpublished(&self, services: &[String]) -> Option<Note> {
        let mut ps = self.compose();
        ps.args(["ps", "-q"]).args(services);
        let (_, ids, _) = run_tree(ps, tokio::time::sleep(ANSWER_TIMEOUT))
            .await
            .ok()??;
        let ids: Vec<&str> = ids.split_whitespace().collect();
        if ids.is_empty() {
            return None;
        }
        let mut inspect = docker_command();
        inspect.arg("inspect").args(ids);
        let ran = run_tree(inspect, tokio::time::sleep(ANSWER_TIMEOUT)).await;
        unpublished_port(ran.ok()??.1.as_bytes())
    }
}

/// Why no daemon can be counted on right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Miss {
    /// Docker answered that there is none to use (down, not installed, not allowed).
    Gone(Note),
    /// Nothing within [`PROBE_TIMEOUT`]: a hung daemon, or a loaded machine. On its own this fails nothing
    /// that still answers.
    Silent,
}

/// What a person is told once silence does mean down: the port is closed too.
pub fn daemon_down() -> Note {
    Note::new("docker.daemon_down", json!({}))
}

/// Whether a daemon answers, within [`PROBE_TIMEOUT`]; else why not.
pub async fn probe() -> Result<(), Miss> {
    let mut cmd = docker_command();
    cmd.args(["version", "--format", "{{.Server.Version}}"]);
    match run_tree(cmd, tokio::time::sleep(PROBE_TIMEOUT)).await {
        Ok(None) => Err(Miss::Silent),
        Err(e) => Err(Miss::Gone(diagnose_spawn_failure(&e, &login_path()))),
        Ok(Some((status, ..))) if status.success() => Ok(()),
        Ok(Some((_, _, stderr))) => match hint(&stderr) {
            Some("docker.permission") => Err(Miss::Gone(Note::new("docker.permission", json!({})))),
            _ => Err(Miss::Gone(daemon_down())),
        },
    }
}

/// Every one of `ports` answers, and there is at least one: the containers are there.
async fn all_answer(ports: &[u16]) -> bool {
    for &port in ports {
        if !health::check_port("127.0.0.1", port, Duration::from_secs(2)).await {
            return false;
        }
    }
    !ports.is_empty()
}

/// Resolves once every sender of `cancel` is gone.
async fn stopped(cancel: &mut watch::Receiver<()>) {
    let _ = cancel.changed().await;
}

/// The stdout of a compose command that succeeded; why not otherwise.
fn done(
    ran: std::io::Result<Option<(std::process::ExitStatus, String, String)>>,
) -> Result<String, UpError> {
    match ran {
        Ok(None) => Err(UpError::Cancelled),
        Ok(Some((status, stdout, _))) if status.success() => Ok(stdout),
        Ok(Some((status, _, stderr))) => {
            let reason = diagnose_compose_failure(status.code(), &stderr);
            Err(if hint(&stderr) == Some("docker.daemon_down") {
                UpError::NoDaemon(reason)
            } else {
                UpError::Failed(reason)
            })
        }
        Err(e) => Err(UpError::NoDaemon(diagnose_spawn_failure(&e, &login_path()))),
    }
}

/// Run `cmd` in a tree of its own until it ends or `stop` resolves. `None`: stopped, and the whole tree
/// ended. The `docker` CLI runs its plugins as children, which outlive a kill of `docker` alone and hold its
/// pipes (on Windows that also blocks the runtime's shutdown).
async fn run_tree(
    mut cmd: Command,
    stop: impl Future<Output = ()>,
) -> std::io::Result<Option<(std::process::ExitStatus, String, String)>> {
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let stdout = tokio::spawn(read_all(child.stdout.take()));
    let stderr = tokio::spawn(read_all(child.stderr.take()));
    let status = tokio::select! {
        status = child.wait() => status?,
        () = stop => {
            super::process::kill_gracefully(&mut child, Duration::from_secs(2)).await;
            let _ = child.wait().await;
            stdout.abort();
            stderr.abort();
            return Ok(None);
        }
    };
    let text = |task| async {
        tokio::time::timeout(PROBE_TIMEOUT, task)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    };
    Ok(Some((status, text(stdout).await, text(stderr).await)))
}

async fn read_all(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> String {
    let mut out = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut out).await;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The docker socket URI to use. Priority: `DOCKER_HOST` (the login shell's, so rootless docker and
/// `docker context` setups behave like the user's terminal) → OrbStack → rootless
/// (`$XDG_RUNTIME_DIR/docker.sock`) → `/var/run/docker.sock`. On Windows only `DOCKER_HOST`: Docker
/// listens on a named pipe there, and its CLI finds it by itself.
pub fn docker_host() -> Option<String> {
    let vars = atlas_core::login_env::vars();
    let env = |k: &str| {
        vars.iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var(k).ok())
    };
    resolve_docker_host(cfg!(windows), &env, dirs::home_dir().as_deref(), &|p| {
        p.exists()
    })
}

/// [`docker_host`] over injected env/home/filesystem, so every branch is testable.
fn resolve_docker_host(
    windows: bool,
    env: &dyn Fn(&str) -> Option<String>,
    home: Option<&Path>,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<String> {
    if let Some(v) = env("DOCKER_HOST").filter(|v| !v.is_empty()) {
        return Some(v);
    }
    if windows {
        return None;
    }
    let sock = |p: PathBuf| exists(&p).then(|| format!("unix://{}", p.display()));
    home.and_then(|h| sock(h.join(".orbstack/run/docker.sock")))
        .or_else(|| {
            env("XDG_RUNTIME_DIR")
                .filter(|d| !d.is_empty())
                .and_then(|d| sock(PathBuf::from(d).join("docker.sock")))
        })
        .or_else(|| sock(PathBuf::from("/var/run/docker.sock")))
}

/// Inject DOCKER_HOST into a tokio Command if we can detect the socket, unless `cmd` was already
/// given a `DOCKER_HOST` or a `DOCKER_CONTEXT` (`DOCKER_HOST` would override the context).
/// Call it after the command's own environment is set.
pub fn apply_docker_env(cmd: &mut Command) {
    let chosen = cmd.as_std().get_envs().any(|(k, v)| {
        (k.eq_ignore_ascii_case("DOCKER_HOST") || k.eq_ignore_ascii_case("DOCKER_CONTEXT"))
            && v.is_some_and(|v| !v.is_empty())
    });
    if !chosen && let Some(host) = docker_host() {
        cmd.env("DOCKER_HOST", host);
    }
}

/// The `PATH` docker is searched on: the login shell's, the same the children run with.
fn login_path() -> String {
    atlas_core::login_env::path_var()
        .to_string_lossy()
        .into_owned()
}

/// `docker` as the user's shell would run it. `Command::new("docker")` resolves the program against
/// *our* `PATH`, not the `PATH` given to `.envs`, so a menu-launched app (bare `/usr/bin:/bin`) never
/// found a docker the login shell's PATH holds (Homebrew, `~/.local/bin`, rootless installs).
fn docker_command() -> Command {
    let program = atlas_core::login_env::which("docker").unwrap_or_else(|| PathBuf::from("docker"));
    let mut cmd = Command::new(program);
    // No console window flashing up when the GUI app or hostd runs it on Windows.
    cmd.no_window();
    cmd.envs(atlas_core::login_env::vars());
    apply_docker_env(&mut cmd);
    cmd
}

/// The first running container of `docker inspect`'s JSON that asked for a host port it does not have.
fn unpublished_port(inspect: &[u8]) -> Option<Note> {
    let containers: Vec<serde_json::Value> = serde_json::from_slice(inspect).ok()?;
    containers.iter().find_map(|c| {
        if c["State"]["Running"] != true {
            return None;
        }
        let asked = c["HostConfig"]["PortBindings"].as_object()?;
        asked.iter().find_map(|(inside, to)| {
            let bound = c["NetworkSettings"]["Ports"][inside]
                .as_array()
                .is_some_and(|b| !b.is_empty());
            let port = to.as_array()?.first()?["HostPort"].as_str()?;
            (!bound).then(|| {
                let container = c["Name"].as_str().unwrap_or("?").trim_start_matches('/');
                Note::new(
                    "docker.port_unpublished",
                    json!({"container": container, "port": port.parse::<u16>().unwrap_or(0)}),
                )
            })
        })
    })
}

/// What Docker's own words say is wrong. The connection errors are the CLI's (moby `client/request.go` and
/// `client/errors.go`, v28 and master):
/// - `Cannot connect to the Docker daemon at %s. Is the docker daemon running?`
/// - `failed to connect to the docker API at %v; check if the path is correct and if the daemon is running: %w`
/// - `permission denied while trying to connect to the docker API at %v` (older: `… Docker daemon socket at %v`)
/// - `error during connect: %w`, on Windows with `this error may indicate that the docker daemon is not running`
///   or `in the default daemon configuration on Windows, the docker client must be run with elevated privileges
///   to connect`, ending `open //./pipe/docker_engine: The system cannot find the file specified.` (that last
///   sentence is in the system's language, so it is never matched).
fn hint(stderr: &str) -> Option<&'static str> {
    let lower = stderr.to_lowercase();
    let has = |s: &str| lower.contains(s);
    if has("permission denied")
        && (has("docker.sock") || has("docker api") || has("docker daemon socket"))
    {
        Some("docker.permission")
    } else if has("cannot connect to the docker daemon")
        || has("is the docker daemon running")
        || has("failed to connect to the docker api")
        || has("error during connect")
        || has("//./pipe/docker")
    {
        Some("docker.daemon_down")
    } else if has("'compose' is not a docker command") || has("unknown shorthand flag: 'f'") {
        Some("docker.compose_missing")
    } else {
        None
    }
}

/// Why `docker compose up -d` failed, in words that name the fix. The raw stderr stays in the message.
fn diagnose_compose_failure(code: Option<i32>, stderr: &str) -> Note {
    let raw = stderr.trim();
    let hint = hint(raw);
    let exit = match code {
        Some(c) => Note::new("docker.exit_code", json!({"code": c})),
        None => Note::new("docker.exit_signal", json!({})),
    };
    let detail = if raw.is_empty() {
        Note::new("docker.no_output", json!({})).wire()
    } else {
        json!(raw)
    };
    let failed = Note::new(
        "docker.compose_failed",
        json!({"exit": exit.wire(), "detail": detail}),
    );
    match hint {
        Some(h) => Note::lines(Note::new(h, json!({})), failed),
        None => failed,
    }
}

/// Why `docker` could not even be spawned.
fn diagnose_spawn_failure(e: &std::io::Error, path: &str) -> Note {
    match e.kind() {
        std::io::ErrorKind::NotFound => Note::new("docker.not_found", json!({"path": path})),
        std::io::ErrorKind::PermissionDenied => {
            Note::new("docker.permission_run", json!({"error": e.to_string()}))
        }
        _ => Note::new("docker.run_failed", json!({"error": e.to_string()})),
    }
}

/// Background task: asks the daemon every 5 s and tells the manager (`ServiceManager::docker_seen`). A miss
/// counts only the second time in a row, so one odd answer on a loaded machine changes nothing.
/// Does NOT attempt to restart the daemon: restarting the runtime (`orb restart docker`) has crashed OrbStack.
pub async fn watch_daemon(
    event_tx: tokio::sync::mpsc::UnboundedSender<super::manager::ManagerEvent>,
) {
    let mut misses = 0u32;
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let seen = probe().await;
        misses = if seen.is_ok() {
            0
        } else {
            misses.saturating_add(1)
        };
        if (seen.is_ok() || misses >= 2)
            && event_tx
                .send(super::manager::ManagerEvent::DockerSeen { seen })
                .is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1572: Docker's own words for a daemon that is not there, on Windows too, where the system's part of
    /// the sentence is in the system's language.
    #[test]
    fn every_way_docker_says_the_daemon_is_gone_is_recognised() {
        for said in [
            "failed to connect to the docker API at npipe:////./pipe/dockerDesktopLinuxEngine; check if the path is correct and if the daemon is running: open //./pipe/dockerDesktopLinuxEngine: O sistema não pode encontrar o arquivo especificado.",
            "error during connect: this error may indicate that the docker daemon is not running: Get \"http://%2F%2F.%2Fpipe%2Fdocker_engine/v1.45/containers/json\": open //./pipe/docker_engine: The system cannot find the file specified.",
            "error during connect: in the default daemon configuration on Windows, the docker client must be run with elevated privileges to connect: open //./pipe/docker_engine: Le fichier spécifié est introuvable.",
            "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?",
        ] {
            assert_eq!(hint(said), Some("docker.daemon_down"), "{said}");
        }
        assert_eq!(
            hint(
                "permission denied while trying to connect to the docker API at unix:///var/run/docker.sock"
            ),
            Some("docker.permission")
        );
    }

    #[test]
    fn docker_host_returns_none_when_no_socket() {
        // When DOCKER_HOST is unset and no socket exists this returns None or Some.
        // Just ensure it doesn't panic.
        let _ = docker_host();
    }

    /// Incident (Linux): the user is not in the `docker` group, so `docker compose up` dies with a
    /// socket permission error. The reason shown on the card and in View logs must name the fix.
    #[test]
    fn permission_denied_on_the_socket_names_the_docker_group_fix() {
        let stderr = "permission denied while trying to connect to the Docker daemon socket at \
                      unix:///var/run/docker.sock: Get \"http://%2Fvar%2Frun%2Fdocker.sock/v1.47/\
                      containers/json\": dial unix /var/run/docker.sock: connect: permission denied";
        let msg = diagnose_compose_failure(Some(1), stderr).message;
        assert!(msg.contains("permission denied"), "{msg}");
        assert!(msg.contains("usermod -aG docker"), "{msg}");
        assert!(msg.contains("log out"), "{msg}");
        assert!(
            !msg.contains("OrbStack"),
            "Linux advice must not talk about OrbStack: {msg}"
        );
    }

    #[test]
    fn a_daemon_that_is_down_says_to_start_it_not_orbstack_only() {
        let stderr = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. \
                      Is the docker daemon running?";
        let msg = diagnose_compose_failure(Some(1), stderr).message;
        assert!(msg.contains("Docker is not running"), "{msg}");
        assert!(
            msg.contains(stderr.trim()),
            "the raw error stays visible: {msg}"
        );
    }

    #[test]
    fn a_missing_compose_plugin_is_named() {
        for stderr in [
            "docker: 'compose' is not a docker command.\nSee 'docker --help'",
            "unknown shorthand flag: 'f' in -f",
        ] {
            let msg = diagnose_compose_failure(Some(125), stderr).message;
            assert!(msg.contains("docker compose plugin"), "{stderr}: {msg}");
        }
    }

    #[test]
    fn an_unrecognised_failure_keeps_the_exit_code_and_the_raw_stderr() {
        let msg = diagnose_compose_failure(Some(17), "port is already allocated").message;
        assert!(msg.contains("exit 17"), "{msg}");
        assert!(msg.contains("port is already allocated"), "{msg}");
        let silent = diagnose_compose_failure(Some(1), "   ").message;
        assert!(silent.contains("exit 1"), "{silent}");
        assert!(
            silent.contains("no output"),
            "empty stderr is still explained: {silent}"
        );
    }

    // `docker inspect` of the two containers when a second checkout of one compose file starts twice (OrbStack,
    // Docker 29.8): the second `up -d` exits 0 and its container runs with no port.
    const HOLDER: &str = r#"{"Name":"/doorfx-holder","State":{"Running":true},"HostConfig":{"PortBindings":{"5432/tcp":[{"HostIp":"","HostPort":"47433"}]}},"NetworkSettings":{"Ports":{"5432/tcp":[{"HostIp":"0.0.0.0","HostPort":"47433"},{"HostIp":"::","HostPort":"47433"}]}}}"#;
    const PORTLESS: &str = r#"{"Name":"/doorfx-db-1","State":{"Running":true},"HostConfig":{"PortBindings":{"5432/tcp":[{"HostIp":"","HostPort":"47433"}]}},"NetworkSettings":{"Ports":{}}}"#;

    #[test]
    fn a_running_container_without_its_published_port_is_a_failure_that_names_both() {
        let note = unpublished_port(format!("[{HOLDER},{PORTLESS}]").as_bytes()).unwrap();
        assert!(note.message.contains("doorfx-db-1"), "{}", note.message);
        assert!(note.message.contains("47433"), "{}", note.message);
        assert_eq!(unpublished_port(format!("[{HOLDER}]").as_bytes()), None);
        // A one-shot that already exited holds no port and is not a failure.
        let done = PORTLESS.replace(r#""Running":true"#, r#""Running":false"#);
        assert_eq!(unpublished_port(format!("[{done}]").as_bytes()), None);
    }

    #[test]
    fn a_missing_docker_binary_says_not_found_and_where_it_looked() {
        let err = std::io::Error::from(std::io::ErrorKind::NotFound);
        let msg = diagnose_spawn_failure(&err, "/usr/bin:/bin").message;
        assert!(msg.contains("docker not found"), "{msg}");
        assert!(
            msg.contains("/usr/bin:/bin"),
            "PATH searched is shown: {msg}"
        );
    }

    #[test]
    fn a_docker_binary_that_cannot_run_is_not_called_missing() {
        let err = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let msg = diagnose_spawn_failure(&err, "/usr/bin").message;
        assert!(!msg.contains("not found"), "{msg}");
        assert!(msg.contains("permission denied"), "{msg}");
    }

    fn env_of(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let v: Vec<(String, String)> = vars
            .iter()
            .map(|(k, x)| (k.to_string(), x.to_string()))
            .collect();
        move |k| v.iter().find(|(n, _)| n == k).map(|(_, x)| x.clone())
    }

    /// Incident (Linux): atlas forced `DOCKER_HOST=unix:///var/run/docker.sock` over whatever the user's
    /// own shell exported (rootless docker, a `docker context`), so compose talked to a socket the
    /// user's terminal never used. The `DOCKER_HOST` of the login shell wins over every default.
    #[test]
    fn the_login_shells_docker_host_wins_over_any_default_socket() {
        let home = tempfile::tempdir().unwrap();
        let env = env_of(&[("DOCKER_HOST", "unix:///run/user/1000/docker.sock")]);
        assert_eq!(
            resolve_docker_host(false, &env, Some(home.path()), &|_| true).as_deref(),
            Some("unix:///run/user/1000/docker.sock")
        );
    }

    /// Rootless docker: no DOCKER_HOST exported, the daemon listens on `$XDG_RUNTIME_DIR/docker.sock`
    /// and `/var/run/docker.sock` is absent or somebody else's.
    // Unix sockets: Docker on Windows listens on a named pipe.
    #[cfg(unix)]
    #[test]
    fn rootless_docker_socket_is_found_through_xdg_runtime_dir() {
        let env = env_of(&[("XDG_RUNTIME_DIR", "/run/user/1000")]);
        let want = std::path::PathBuf::from("/run/user/1000/docker.sock");
        let got = resolve_docker_host(false, &env, None, &|p| p == want);
        assert_eq!(got.as_deref(), Some("unix:///run/user/1000/docker.sock"));
    }

    // #1575: a `\var\run\docker.sock` on the current drive became `DOCKER_HOST=unix://…` on Windows.
    #[test]
    fn on_windows_docker_host_is_only_what_the_person_set() {
        let home = std::path::PathBuf::from("home");
        let unset = env_of(&[("XDG_RUNTIME_DIR", "/run/user/1000")]);
        assert_eq!(
            resolve_docker_host(true, &unset, Some(&home), &|_| true),
            None
        );
        let set = env_of(&[("DOCKER_HOST", "npipe:////./pipe/mine")]);
        assert_eq!(
            resolve_docker_host(true, &set, Some(&home), &|_| true).as_deref(),
            Some("npipe:////./pipe/mine")
        );
    }

    /// Without any hint the standard system socket is used, as before; nothing at all gives `None`.
    #[test]
    fn the_system_socket_is_the_last_resort() {
        let env = env_of(&[]);
        let sys = std::path::Path::new("/var/run/docker.sock");
        let got = resolve_docker_host(false, &env, None, &|p| p == sys);
        assert_eq!(got.as_deref(), Some("unix:///var/run/docker.sock"));
        assert_eq!(resolve_docker_host(false, &env, None, &|_| false), None);
    }

    /// An empty `DOCKER_HOST` (some rc files `export DOCKER_HOST=`) is not a choice.
    #[test]
    fn an_empty_docker_host_is_ignored() {
        let env = env_of(&[("DOCKER_HOST", "")]);
        let sys = std::path::Path::new("/var/run/docker.sock");
        let got = resolve_docker_host(false, &env, None, &|p| p == sys);
        assert_eq!(got.as_deref(), Some("unix:///var/run/docker.sock"));
    }

    /// macOS behaviour is unchanged: OrbStack's socket beats the system one.
    #[cfg(unix)]
    #[test]
    fn orbstack_socket_still_beats_the_system_socket() {
        let home = std::path::PathBuf::from("/Users/dev");
        let orb = home.join(".orbstack/run/docker.sock");
        let sys = std::path::Path::new("/var/run/docker.sock");
        let got = resolve_docker_host(false, &env_of(&[]), Some(&home), &|p| p == orb || p == sys);
        assert_eq!(
            got.as_deref(),
            Some("unix:///Users/dev/.orbstack/run/docker.sock")
        );
    }
}
