//! hostd run by launchd, with a throwaway `dev.atlas.test.*` job loaded from a temp plist and booted out on drop.
//! Every process gets a temporary `HOME` and its own `ATLAS_HOSTD_DIR`: nothing here can name the user's `~/.atlas`,
//! `~/Library/LaunchAgents` or the real label.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use atlas_core::sys::{account_home, coalitions};
use atlas_host::{HostClient, paths};
use serde_json::{Value, json};

use crate::common::*;

/// One isolated user: its home, hostd dir and `LaunchAgents`, and the job's label. Drop stops the hostd it
/// started, boots the job out and ends what is left of it, by pid.
struct Sandbox {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    dir: PathBuf,
    agents: PathBuf,
    label: String,
    /// Every hostd pid seen in `dir`.
    seen: std::cell::RefCell<Vec<u64>>,
}

impl Sandbox {
    fn new() -> Self {
        // Short: a unix socket path has about 100 bytes.
        let tmp = tempfile::Builder::new()
            .prefix("svc")
            .tempdir_in("/tmp")
            .unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let (home, dir, agents) = (root.join("home"), root.join("h"), root.join("agents"));
        for d in [&home, &dir, &agents] {
            std::fs::create_dir_all(d).unwrap();
        }
        let random = atlas_core::sys::random_hex(6).unwrap();
        let label = format!("{}{random}", atlas_host::service::hostd::TEST_PREFIX);
        let account = account_home().unwrap();
        for p in [&home, &dir, &agents] {
            assert!(!p.starts_with(&account), "{p:?} is in the real home");
        }
        assert!(label.starts_with("dev.atlas.test.") && label != "dev.atlas.hostd");
        Self {
            _tmp: tmp,
            home,
            dir,
            agents,
            label,
            seen: Default::default(),
        }
    }

    fn env(&self, c: &mut Command) {
        c.env("HOME", &self.home)
            .env(paths::DIR_ENV, &self.dir)
            .env(atlas_host::service::hostd::ENV_LABEL, &self.label)
            .env(atlas_host::service::hostd::ENV_DIR, &self.agents)
            .env("ATLAS_MOBILE_RELAY", "0")
            .env("ATLAS_MOBILE_LOOPBACK", "1")
            .env("ATLAS_LANG", "en")
            .env_remove("ATLAS_HOSTD_SERVICE")
            .stdin(Stdio::null());
    }

    fn atlas(&self, args: &[&str]) -> Output {
        let mut c = Command::new(BIN);
        c.args(args);
        self.env(&mut c);
        c.output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.atlas(args);
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// A hostd started the old way: a child of this test, so in its coalition.
    fn start_detached(&self) -> Daemon {
        let mut c = Command::new(BIN);
        c.args(["hostd", "--dir"]).arg(&self.dir);
        self.env(&mut c);
        Daemon(
            c.stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    async fn info(&self) -> (HostClient, u64, Value) {
        let c = connect_when_up(&self.dir).await;
        let info = c.call("info", json!({})).await.unwrap();
        let pid = info["pid"].as_u64().unwrap();
        self.seen.borrow_mut().push(pid);
        (c, pid, info)
    }

    fn job(&self) -> String {
        // SAFETY: geteuid has no preconditions.
        format!("gui/{}/{}", unsafe { libc::geteuid() }, self.label)
    }

    fn job_pid(&self) -> Option<u32> {
        let o = Command::new("/bin/launchctl")
            .args(["print", &self.job()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .find_map(|l| l.strip_prefix("\tpid = "))?
            .parse()
            .ok()
    }

    fn check(&self) -> Value {
        let o = self.atlas(&["hostd", "--check", "--json"]);
        serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {o:?}"))
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        self.atlas(&["hostd", "--stop"]);
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", &self.job()])
            .output();
        // A keeper is in a session of its own: a failed test must not leave it, or its programs, behind.
        atlas_host::keeper::end(&self.dir);
        for &pid in self.seen.borrow().iter() {
            drop(Pid::of(pid, &self.dir));
        }
        if std::thread::panicking() {
            let log = std::fs::read_to_string(paths::log(&self.dir)).unwrap_or_default();
            eprintln!("hostd.log of {}:\n{log}", self.label);
        }
    }
}

/// A shell that prints numbered lines, in a terminal of `c`; its pid and the pty id.
async fn counter(c: &HostClient, dir: &Path) -> (String, u32) {
    let script = "echo $$ > pid; i=0; while :; do i=$((i+1)); echo line-$i; sleep 0.05; done";
    let v = c
        .call(
            "pty_create",
            json!({"cwd": dir, "argv": ["sh", "-c", script]}),
        )
        .await
        .unwrap();
    let file = dir.join("pid");
    wait_for("the shell's pid", || {
        std::fs::read_to_string(&file).is_ok_and(|t| t.ends_with('\n'))
    })
    .await;
    let pid = std::fs::read_to_string(&file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    (v["pty"].as_str().unwrap().to_string(), pid)
}

/// The numbers printed so far have no hole.
async fn lines_are_whole(c: &HostClient, pty: &str) -> u64 {
    lines_but_for(c, pty, 0).await
}

/// The numbers printed so far go up, with at most one hole for each of the `crashes` of hostd: what it had read and not
/// yet written is lost with it (docs/architecture.md, "What a crash loses").
async fn lines_but_for(c: &HostClient, pty: &str, crashes: usize) -> u64 {
    let v = c
        .call("pty_read", json!({"pty": pty, "lines": 5000}))
        .await
        .unwrap();
    let numbers: Vec<u64> = v["text"]
        .as_str()
        .unwrap()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("line-")?.parse().ok())
        .collect();
    // The last one may be half printed.
    let whole = &numbers[..numbers.len().saturating_sub(1)];
    assert!(whole.windows(2).all(|w| w[1] > w[0]), "{whole:?}");
    let holes = whole.windows(2).filter(|w| w[1] != w[0] + 1).count();
    assert!(holes <= crashes, "{holes} holes: {whole:?}");
    whole.last().copied().unwrap_or(0)
}

/// Regression #1564: a force quit of the app ended hostd, a member of the app's coalition. Also the move of a hostd
/// started the old way, an upgrade inside the service and the removal of the service: the terminal keeps its program.
#[tokio::test]
async fn a_hostd_started_the_old_way_moves_into_the_service_and_keeps_its_terminal() {
    let s = Sandbox::new();
    let _old = s.start_detached();
    let (c, old_pid, _) = s.info().await;
    let mine = coalitions(std::process::id()).unwrap();
    assert_eq!(
        coalitions(old_pid as u32),
        Some(mine),
        "started the old way"
    );
    let (pty, shell) = counter(&c, &s.dir).await;
    assert_eq!(s.check()["service"]["run_by"], "detached");

    s.ok(&["hostd", "--install-service"]);
    let (c, pid, _) = s.info().await;
    assert_ne!(pid, old_pid);
    let job = coalitions(s.job_pid().expect("the job runs")).unwrap();
    let theirs = coalitions(pid as u32).unwrap();
    assert_eq!(theirs, job, "the successor is the job's");
    assert!(theirs[0] != mine[0] && theirs[1] != mine[1], "{theirs:?}");
    // What macOS allows follows the responsible process: the job's, for hostd and for what runs in its terminals.
    let responsible = atlas_core::sys::responsible_pid;
    assert_eq!(responsible(pid as u32), s.job_pid());
    assert!(atlas_core::sys::pid_alive(shell), "the program ended");
    let first = lines_are_whole(&c, &pty).await;
    let check = s.check();
    assert_eq!(check["service"]["run_by"], "service", "{check}");
    assert!(check["service"]["problem"].is_null(), "{check}");

    // The app's side of a quit, a crash or `kill -9`: a client with the terminal open is killed outright.
    let mut client = Command::new(BIN);
    client.args(["term", "wait", &pty]);
    s.env(&mut client);
    let mut client = Daemon(client.stdout(Stdio::null()).spawn().unwrap());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        client.0.try_wait().unwrap().is_none(),
        "the client left by itself"
    );
    drop(client);
    assert_eq!(s.info().await.1, pid);
    assert!(atlas_core::sys::pid_alive(shell));
    assert!(lines_are_whole(&c, &pty).await >= first);

    // An update inside the service: the successor is the old hostd's child, still the job's.
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c = connect_retry(&s.dir, pid).await;
    let (_, next, _) = s.info().await;
    assert_ne!(next, pid);
    assert_eq!(coalitions(next as u32), Some(job));
    assert!(atlas_core::sys::pid_alive(shell));
    wait_for("the job to stay", || s.job_pid().is_some()).await;
    assert!(lines_are_whole(&c, &pty).await >= first);

    // A supervisor that restarted is not who the hostd answers to: the next upgrade starts the successor under it.
    let supervisor = s.job_pid().unwrap();
    assert!(atlas_core::sys::force_kill(supervisor));
    wait_for("a new supervisor", || {
        s.job_pid().is_some_and(|p| p != supervisor)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    eprintln!(
        "responsible after its supervisor died: {:?} (supervisor was {supervisor}, hostd {next})",
        responsible(next as u32)
    );
    // The keeper came with the hostd started the old way. When nobody answers for it either, nothing it starts is allowed
    // less: until that upgrade it goes on starting the programs, or a crash of hostd would take every new chat's turn
    // with it. When the terminal these tests were typed in still answers for it, hostd starts them itself.
    let keeper = atlas_host::keeper::pid(&s.dir).expect("a keeper");
    let alike = responsible(keeper) == Some(keeper);
    std::fs::remove_file(s.dir.join("pid")).unwrap();
    let (_, later) = counter(&c, &s.dir).await;
    let ps = Command::new("ps")
        .args(["-o", "ppid=", "-p", &later.to_string()])
        .output()
        .unwrap();
    let parent: u32 = String::from_utf8_lossy(&ps.stdout).trim().parse().unwrap();
    assert_eq!(parent, if alike { keeper } else { next as u32 });
    // Said of hostd, not of the terminal the question is asked in, which answers to another app.
    let check = s.check();
    assert_eq!(check["keeper"]["chats_survive"], alike, "{check}");
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c = connect_retry(&s.dir, next).await;
    let (_, next, _) = s.info().await;
    assert_eq!(responsible(next as u32), s.job_pid());
    assert!(atlas_core::sys::pid_alive(shell));
    lines_are_whole(&c, &pty).await;

    // Removing the service stops the job's own process only.
    s.ok(&["hostd", "--remove-service"]);
    assert!(s.job_pid().is_none());
    let (c, still, _) = s.info().await;
    assert_eq!(still, next);
    assert!(atlas_core::sys::pid_alive(shell));
    lines_are_whole(&c, &pty).await;
}

/// A crash and `kill -9` bring a new hostd in the service within 12 s; a clean stop does not, and `atlas term ls`
/// (a login, then ten idle minutes) starts it again.
#[tokio::test]
async fn the_service_restarts_a_killed_hostd_and_not_a_stopped_one() {
    let s = Sandbox::new();
    // The app and the CLI asking at the same moment: one job, one hostd.
    let both: Vec<_> = (0..2)
        .map(|_| {
            let mut c = Command::new(BIN);
            c.args(["hostd", "--install-service"]);
            s.env(&mut c);
            c.stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for c in both {
        let o = c.wait_with_output().unwrap();
        assert!(o.status.success(), "{o:?}");
    }
    let (_, mut pid, _) = s.info().await;
    let log = std::fs::read_to_string(paths::log(&s.dir)).unwrap();
    assert_eq!(log.matches(" listening on ").count(), 1, "{log}");
    let service = s.check()["service"].clone();
    assert_eq!(service["label"], s.label.as_str());
    assert!(
        service["file"]
            .as_str()
            .unwrap()
            .starts_with(s.agents.to_str().unwrap()),
        "{service}"
    );
    let job = coalitions(s.job_pid().unwrap()).unwrap();
    assert_ne!(job, coalitions(std::process::id()).unwrap());

    let (c, _, _) = s.info().await;
    let (pty, shell) = counter(&c, &s.dir).await;
    // Some output is on disk before the crash.
    tokio::time::sleep(Duration::from_millis(500)).await;
    for _ in 0..2 {
        let killed = Instant::now();
        assert!(atlas_core::sys::force_kill(pid as u32));
        connect_retry(&s.dir, pid).await;
        let (_, new, _) = s.info().await;
        let took = killed.elapsed();
        eprintln!("back after kill -9 in {took:?}");
        assert!(took < Duration::from_secs(12), "{took:?}");
        assert_eq!(coalitions(new as u32), Some(job));
        pid = new;
    }

    // #1568: a crash of hostd ends no program; the keeper that holds it is in the job, not in the app's coalition.
    assert!(atlas_core::sys::pid_alive(shell));
    let keeper = atlas_host::keeper::pid(&s.dir).expect("a keeper runs");
    assert_eq!(coalitions(keeper), Some(job));
    let (c, _, _) = s.info().await;
    let before = lines_but_for(&c, &pty, 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(lines_but_for(&c, &pty, 2).await > before, "it went on");

    // The supervisor itself killed: launchd starts another, the hostd and its terminals stay.
    let supervisor = s.job_pid().unwrap();
    assert!(atlas_core::sys::force_kill(supervisor));
    wait_for("a new supervisor", || {
        s.job_pid().is_some_and(|p| p != supervisor)
    })
    .await;
    assert_eq!(s.info().await.1, pid);
    // It has a pid before it has looked at the hostd it is to watch, and nothing says when it has.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (what, pid) in [("hostd", pid as u32), ("supervisor", s.job_pid().unwrap())] {
        let kb = atlas_core::sys::mem_footprint(pid).unwrap_or_default() / 1024;
        eprintln!("{what} footprint: {kb} KiB");
    }

    s.ok(&["hostd", "--stop"]);
    wait_for("the job to leave", || s.job_pid().is_none()).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(s.job_pid().is_none(), "a clean stop was restarted");
    assert!(HostClient::connect_dir(&s.dir, "desktop").await.is_err());

    let started = Instant::now();
    s.ok(&["term", "ls"]);
    eprintln!("term ls started the service in {:?}", started.elapsed());
    let (_, again, _) = s.info().await;
    assert_eq!(coalitions(again as u32), coalitions(s.job_pid().unwrap()));
    assert_ne!(coalitions(again as u32), coalitions(std::process::id()));
}

/// A service that cannot be registered is never no hostd: it is started as before, and `--check --json` says why.
#[tokio::test]
async fn a_broken_service_falls_back_to_a_detached_hostd_and_says_so() {
    let s = Sandbox::new();
    let _old = s.start_detached();
    s.info().await;
    // The definition cannot be written over a directory.
    std::fs::create_dir(s.agents.join(format!("{}.plist", s.label))).unwrap();
    s.ok(&["hostd", "--restart"]);
    let (_, pid, _) = s.info().await;
    let check = s.check();
    assert_eq!(check["running"], true, "{check}");
    assert_eq!(check["pid"], pid);
    assert_eq!(check["service"]["run_by"], "detached");
    assert!(
        check["service"]["detail"]
            .as_str()
            .is_some_and(|d| d.contains(&s.label)),
        "{check}"
    );
    assert_eq!(check["service"]["fix"], "atlas hostd --install-service");
}
