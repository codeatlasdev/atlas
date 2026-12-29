//! #1572: with Docker not running a project could not be started or stopped. A fake `docker` on a PATH of
//! its own plays the daemon: it is up while the file `up` exists, hangs while `hang` does, and `compose up`
//! never returns while `slow` does. Every call is written to `calls`.

use std::net::TcpListener;
use std::path::Path;
use std::time::Instant;

use super::*;
use atlas_core::login_env::{Installed, Probe, install};

/// What Docker Desktop on Windows says with the daemon off (moby `client/request.go`).
const PIPE_GONE: &str = "failed to connect to the docker API at npipe:////./pipe/dockerDesktopLinuxEngine; check if the path is correct and if the daemon is running: open //./pipe/dockerDesktopLinuxEngine: The system cannot find the file specified.";

struct Stack {
    mgr: ServiceManager,
    rx: mpsc::UnboundedReceiver<ManagerEvent>,
    project: tempfile::TempDir,
    fake: tempfile::TempDir,
    port: Option<TcpListener>,
    _env: Option<Installed>,
}

pub(crate) fn fake_docker(dir: &Path) -> Installed {
    #[cfg(unix)]
    let (path, script) = {
        let at = dir.display();
        (
            format!("{at}:/usr/bin:/bin"),
            format!(
                r#"#!/bin/sh
cd "{at}"
echo "$*" >> calls
if [ "$1" = version ]; then
  [ -f hang ] && {{ sleep 60 & echo $! >> hung; wait; }}
  [ -f up ] && exit 0
  echo "{PIPE_GONE}" >&2
  exit 1
fi
case "$4" in
up)
  [ -f slow ] && {{ echo $$ > uppid; sleep 60; }}
  [ -f recreate ] && echo two > running
  [ -f running ] || echo one > running ;;
ps) [ -f running ] && cat running ;;
config) if [ -f unknown ]; then echo other; else echo postgres; echo redis; fi ;;
esac
exit 0
"#
            ),
        )
    };
    #[cfg(windows)]
    let (path, script) = {
        let at = dir.display();
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        (
            format!(r"{at};{root}\System32"),
            format!(
                "@echo off\r\n\
                 >>\"{at}\\calls\" echo %*\r\n\
                 if \"%~1\"==\"version\" goto version\r\n\
                 if \"%~4\"==\"up\" goto up\r\n\
                 if \"%~4\"==\"ps\" goto ps\r\n\
                 if \"%~4\"==\"config\" goto config\r\n\
                 exit /b 0\r\n\
                 :up\r\n\
                 if exist \"{at}\\slow\" ping -n 60 127.0.0.1 >nul\r\n\
                 if exist \"{at}\\recreate\" >\"{at}\\running\" echo two\r\n\
                 if not exist \"{at}\\running\" >\"{at}\\running\" echo one\r\n\
                 exit /b 0\r\n\
                 :ps\r\n\
                 if exist \"{at}\\running\" type \"{at}\\running\"\r\n\
                 exit /b 0\r\n\
                 :config\r\n\
                 if exist \"{at}\\unknown\" (echo other) else (echo postgres& echo redis)\r\n\
                 exit /b 0\r\n\
                 :version\r\n\
                 if exist \"{at}\\hang\" 9>>\"{at}\\held-%RANDOM%%RANDOM%\" ping -n 60 127.0.0.1 >nul\r\n\
                 if exist \"{at}\\up\" exit /b 0\r\n\
                 echo {PIPE_GONE} 1>&2\r\n\
                 exit /b 1\r\n"
            ),
        )
    };
    let program = dir.join(if cfg!(windows) {
        "docker.cmd"
    } else {
        "docker"
    });
    std::fs::write(&program, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    install(Probe {
        shell: "/bin/sh".into(),
        source: "default",
        flags: None,
        error: None,
        took_ms: 0,
        vars: vec![("PATH".into(), path)],
    })
}

/// `postgres` (compose, its port answering), `api` that waits for it and `tool` that needs no Docker.
fn stack(flags: &[&str]) -> Stack {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let fake = tempfile::TempDir::new().unwrap();
    for flag in flags {
        std::fs::write(fake.path().join(flag), "").unwrap();
    }
    let env = fake_docker(fake.path());
    let project = tempfile::TempDir::new().unwrap();
    std::fs::write(project.path().join("compose.yml"), "services: {}\n").unwrap();
    let forever = serde_json::to_string(&crate::runtime::process::test_sh("sleep 60")).unwrap();
    std::fs::write(
        project.path().join("atlas.yaml"),
        format!(
            "name: down\ninfra:\n  compose_file: compose.yml\nservices:\n  postgres:\n    port: {}\n  api:\n    command: {forever}\n    depends_on: [postgres]\n  tool:\n    command: {forever}\n",
            port.local_addr().unwrap().port()
        ),
    )
    .unwrap();
    let cfg = crate::config::load(project.path()).unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let mgr = ServiceManager::new(project.path().to_path_buf(), &cfg, tx);
    Stack {
        mgr,
        rx,
        project,
        fake,
        port: Some(port),
        _env: Some(env),
    }
}

impl Stack {
    fn flag(&self, name: &str, on: bool) {
        let file = self.fake.path().join(name);
        if on {
            std::fs::write(file, "").unwrap();
        } else {
            std::fs::remove_file(file).unwrap();
        }
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.fake.path().join("calls")).unwrap_or_default()
    }

    fn state(&self, name: &str) -> ServiceState {
        self.mgr.get_state(name).unwrap()
    }

    /// What the runner's loop does with each event and tick, until `done`.
    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            while let Ok(event) = self.rx.try_recv() {
                match event {
                    ManagerEvent::InfraReady { app_names } => {
                        self.mgr.start_app_services(&app_names).await;
                    }
                    ManagerEvent::Offloop(finished) => {
                        self.mgr.settle(finished).await;
                    }
                    _ => {}
                }
            }
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "never: {what}\n{}", self.calls());
            self.mgr.check_health().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// One look of the watcher, after the two misses it takes.
    async fn watcher_looks(&mut self) {
        let seen = crate::runtime::docker::probe().await;
        self.mgr.docker_seen(seen);
    }

    /// The containers stop answering on their port.
    fn close_port(&mut self) {
        self.port = None;
    }

    async fn up_and_running() -> Self {
        let mut s = stack(&["up"]);
        s.mgr.start_all().await;
        s.until("postgres and api up", |s| {
            s.state("postgres") == ServiceState::Running && alive(s.state("api"))
        })
        .await;
        s
    }

    async fn started_with_docker_down() -> Self {
        let mut s = stack(&[]);
        s.mgr.start_all().await;
        s.until("postgres failed", |s| {
            s.state("postgres") == ServiceState::Failed
        })
        .await;
        s
    }
}

fn alive(state: ServiceState) -> bool {
    matches!(state, ServiceState::Starting | ServiceState::Running)
}

#[tokio::test]
async fn docker_down_is_said_at_once_and_holds_back_nothing_that_does_not_need_it() {
    let mut s = Stack::started_with_docker_down().await;
    s.until("tool up", |s| alive(s.state("tool"))).await;
    s.until("api blocked", |s| s.state("api") == ServiceState::Failed)
        .await;

    let note = s.mgr.service_note("postgres").unwrap_or_default();
    assert!(note.contains("Docker is not running"), "{note}");
    // Something else answers on its port (the test's listener): still not this container.
    s.mgr.check_health().await;
    s.mgr.check_health().await;
    s.until("quiet", |_| true).await;
    assert_eq!(s.state("postgres"), ServiceState::Failed);
    assert!(
        !s.calls().contains(" up "),
        "no compose up without a daemon: {}",
        s.calls()
    );
    s.mgr.stop_all().await;
    assert_eq!(s.state("tool"), ServiceState::Stopped);
    assert!(!s.calls().contains(" down"), "{}", s.calls());
}

#[tokio::test]
async fn start_and_restart_of_a_compose_service_run_compose_up_and_bring_its_dependents() {
    let mut s = Stack::started_with_docker_down().await;
    s.until("api blocked", |s| s.state("api") == ServiceState::Failed)
        .await;
    s.flag("up", true);

    // What the TUI asks before it offers Start and Restart.
    assert!(s.mgr.can_restart("postgres"));
    s.mgr.start_service("postgres").await;
    s.until("postgres and api up", |s| {
        s.state("postgres") == ServiceState::Running && alive(s.state("api"))
    })
    .await;
    assert!(s.calls().contains(" up -d"), "{}", s.calls());

    let before = s.calls().matches(" up -d").count();
    s.mgr.restart_service("postgres").await;
    s.until("postgres up again", |s| {
        s.state("postgres") == ServiceState::Running
    })
    .await;
    assert_eq!(s.calls().matches(" up -d").count(), before + 1);
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn docker_coming_back_starts_what_failed_only_for_it() {
    let mut s = Stack::started_with_docker_down().await;
    s.flag("up", true);
    s.mgr.docker_seen(Ok(()));
    s.until("postgres and api up", |s| {
        s.state("postgres") == ServiceState::Running && alive(s.state("api"))
    })
    .await;
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn docker_dying_later_is_said_and_recovered_from_unless_the_service_was_stopped() {
    let mut s = stack(&["up"]);
    s.mgr.start_all().await;
    s.until("postgres up", |s| {
        s.state("postgres") == ServiceState::Running
    })
    .await;

    // The containers go first: the probe sees the closed port before the watcher sees the daemon go.
    s.flag("up", false);
    s.port = None;
    s.mgr.check_health().await;
    assert_eq!(s.state("postgres"), ServiceState::Failed);
    s.watcher_looks().await;
    assert_eq!(s.state("postgres"), ServiceState::Failed);
    let note = s.mgr.service_note("postgres").unwrap_or_default();
    assert!(note.contains("Docker is not running"), "{note}");

    let port = s.mgr.services["postgres"].status.port.unwrap();
    s.port = Some(TcpListener::bind(("127.0.0.1", port)).unwrap());
    s.flag("up", true);
    s.mgr.docker_seen(Ok(()));
    s.until("postgres up again", |s| {
        s.state("postgres") == ServiceState::Running
    })
    .await;

    s.watcher_looks().await;
    s.mgr.stop_service_disabled("postgres").await;
    let ups = s.calls().matches(" up -d").count();
    s.mgr.docker_seen(Ok(()));
    s.until("quiet", |_| true).await;
    assert_eq!(s.state("postgres"), ServiceState::Disabled);
    assert_eq!(s.calls().matches(" up -d").count(), ups, "{}", s.calls());
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn stop_while_compose_up_runs_ends_it_and_the_service_stays_stopped() {
    let mut s = stack(&["up", "slow"]);
    s.mgr.start_all().await;
    s.until("compose up running", |s| s.calls().contains(" up -d"))
        .await;

    s.mgr.stop_service_disabled("postgres").await;
    s.until("the other app", |s| alive(s.state("tool"))).await;

    assert_eq!(s.state("postgres"), ServiceState::Disabled);
    #[cfg(unix)]
    {
        let pid: i32 = std::fs::read_to_string(s.fake.path().join("uppid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        s.until("compose up gone", |_| {
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err()
        })
        .await;
    }
    s.mgr.stop_all().await;
    drop(s.project);
}

/// Restart of `postgres` in a running project, and the `compose restart` calls it made.
async fn restarted(mut s: Stack) -> (Stack, Vec<String>) {
    s.mgr.restart_service("postgres").await;
    s.until("postgres up again", |s| {
        s.state("postgres") == ServiceState::Running
    })
    .await;
    let restarts = s
        .calls()
        .lines()
        .filter(|l| l.contains(" restart "))
        .map(|l| l.trim().to_string())
        .collect();
    (s, restarts)
}

#[tokio::test]
async fn restart_restarts_the_running_container_once_and_no_neighbour() {
    let (mut s, restarts) = restarted(Stack::up_and_running().await).await;
    assert_eq!(restarts.len(), 1, "{}", s.calls());
    assert!(
        restarts[0].ends_with(" restart --no-deps postgres"),
        "{restarts:?}"
    );
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn restart_leaves_a_container_that_up_recreated() {
    let s = Stack::up_and_running().await;
    s.flag("recreate", true);
    let (mut s, restarts) = restarted(s).await;
    assert!(restarts.is_empty(), "{}", s.calls());
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn restart_of_a_stopped_container_only_starts_it() {
    let s = Stack::up_and_running().await;
    s.flag("running", false);
    let ups = s.calls().matches(" up -d").count();
    let (mut s, restarts) = restarted(s).await;
    assert!(restarts.is_empty(), "{}", s.calls());
    assert_eq!(s.calls().matches(" up -d").count(), ups + 1);
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn restart_of_a_name_compose_does_not_have_restarts_nothing_and_says_so() {
    let s = Stack::up_and_running().await;
    s.flag("unknown", true);
    let (mut s, restarts) = restarted(s).await;
    assert!(restarts.is_empty(), "{}", s.calls());
    let log =
        std::fs::read_to_string(s.project.path().join(".logs/postgres.log")).unwrap_or_default();
    assert!(log.contains("no container was restarted"), "{log:?}");
    s.mgr.stop_all().await;
}

/// The helpers a hung fake started, and how many of them are still alive.
fn helpers(fake: &Path) -> (usize, usize) {
    #[cfg(unix)]
    {
        let pids = std::fs::read_to_string(fake.join("hung")).unwrap_or_default();
        let alive = pids
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .filter(|&p| nix::sys::signal::kill(nix::unistd::Pid::from_raw(p), None).is_ok())
            .count();
        (pids.lines().count(), alive)
    }
    // A helper holds its `held-*` file open: Windows refuses to delete it while it lives.
    #[cfg(windows)]
    {
        let held: Vec<_> = std::fs::read_dir(fake)
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with("held-"))
            .collect();
        let alive = held
            .iter()
            .filter(|f| std::fs::remove_file(f.path()).is_err())
            .count();
        (held.len(), alive)
    }
}

#[tokio::test]
async fn restart_on_a_hung_docker_costs_seconds_and_leaves_no_process() {
    let mut s = stack(&["hang"]);
    s.close_port();
    let asked = Instant::now();
    s.mgr.start_all().await;
    s.until("postgres failed", |s| {
        s.state("postgres") == ServiceState::Failed
    })
    .await;
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");

    for _ in 0..3 {
        let asked = Instant::now();
        assert!(crate::runtime::docker::probe().await.is_err());
        let took = asked.elapsed();
        assert!(took < Duration::from_secs(10), "{took:?}");
    }
    // Counted once: on Windows looking removes the files of the dead.
    let (started, mut alive) = helpers(s.fake.path());
    assert!(started >= 4, "{started}\n{}", s.calls());
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive > 0 {
        assert!(
            Instant::now() < deadline,
            "{alive} of {started} helpers live on"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        alive = helpers(s.fake.path()).1;
    }
    s.mgr.stop_all().await;
}

/// A loaded machine: `docker version` takes over 3 s while the database answers on its port.
#[tokio::test]
async fn a_slow_docker_fails_nothing_that_still_answers() {
    let mut s = Stack::up_and_running().await;
    s.flag("hang", true);
    s.watcher_looks().await;
    s.watcher_looks().await;
    s.mgr.check_health().await;
    assert_eq!(s.state("postgres"), ServiceState::Running);
    assert!(s.mgr.fail_reason("postgres").is_none());
    assert!(alive(s.state("api")));

    // Starting by hand then is not held up by the slow answer either.
    s.mgr.restart_service("postgres").await;
    s.until("postgres up again", |s| {
        s.state("postgres") == ServiceState::Running
    })
    .await;
    s.mgr.stop_all().await;
}

/// A half started Docker Desktop answers nothing at all, and nothing listens.
#[tokio::test]
async fn a_docker_that_hangs_with_the_port_closed_counts_as_down_at_start() {
    let mut s = stack(&["hang"]);
    s.close_port();
    s.mgr.start_all().await;
    // `until` gives up after 30 s; the old wait for the daemon alone took 15 s, then `compose up` hung on.
    s.until("postgres failed", |s| {
        s.state("postgres") == ServiceState::Failed
    })
    .await;
    let note = s.mgr.service_note("postgres").unwrap_or_default();
    assert!(note.contains("Docker is not running"), "{note}");
    s.mgr.stop_all().await;
}

#[tokio::test]
async fn a_docker_that_hangs_later_is_down_once_the_port_closes() {
    let mut s = Stack::up_and_running().await;
    s.flag("hang", true);
    s.close_port();
    s.mgr.check_health().await;
    s.watcher_looks().await;
    assert_eq!(s.state("postgres"), ServiceState::Failed);
    let note = s.mgr.service_note("postgres").unwrap_or_default();
    assert!(note.contains("Docker is not running"), "{note}");
    s.mgr.stop_all().await;
}

/// Docker not installed yet: said on the card, and the service comes up once it is there.
#[cfg(unix)]
#[tokio::test]
async fn docker_installed_later_starts_what_it_was_missing_for() {
    let mut s = stack(&["up"]);
    // A PATH without `/usr/bin`, where a CI machine keeps a real docker; `sh` stays for the other tests.
    std::os::unix::fs::symlink("/bin/sh", s.fake.path().join("sh")).unwrap();
    std::os::unix::fs::symlink("/bin/sleep", s.fake.path().join("sleep")).unwrap();
    s._env = None;
    s._env = Some(only_path(s.fake.path()));
    let (program, away) = (s.fake.path().join("docker"), s.fake.path().join("away"));
    std::fs::rename(&program, &away).unwrap();
    s.mgr.start_all().await;
    s.until("postgres failed", |s| {
        s.state("postgres") == ServiceState::Failed
    })
    .await;
    let note = s.mgr.service_note("postgres").unwrap_or_default();
    assert!(note.contains("docker not found"), "{note}");

    std::fs::rename(&away, &program).unwrap();
    s.mgr.docker_seen(Ok(()));
    s.until("postgres up", |s| {
        s.state("postgres") == ServiceState::Running
    })
    .await;
    // Not the health probe finding its port open: the start it was missing.
    assert!(s.calls().contains(" up -d"), "{}", s.calls());
    s.mgr.stop_all().await;
}

#[cfg(unix)]
fn only_path(dir: &Path) -> Installed {
    install(Probe {
        shell: "/bin/sh".into(),
        source: "default",
        flags: None,
        error: None,
        took_ms: 0,
        vars: vec![("PATH".into(), dir.display().to_string())],
    })
}
