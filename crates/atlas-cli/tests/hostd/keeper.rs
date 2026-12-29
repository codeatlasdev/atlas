//! #1568: the keeper holds the terminals, so hostd may crash, be killed or be replaced. Every test has its own hostd
//! dir and ends the hostd and the keeper it started, by pid.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use atlas_host::{HostClient, paths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::common::*;

fn keeper_pid(dir: &Path) -> Option<u32> {
    atlas_host::keeper::pid(dir)
}

fn kill9(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
}

fn alive(pid: u32) -> bool {
    atlas_core::sys::pid_alive(pid)
}

/// A temp hostd dir whose keeper, hostds and programs are ended when the test is.
struct Sandbox {
    tmp: tempfile::TempDir,
    /// Pids of hostds and programs to end.
    pids: std::cell::RefCell<Vec<u32>>,
}

impl Sandbox {
    fn new() -> Self {
        // Short: a unix socket path has about 100 bytes.
        let tmp = tempfile::Builder::new()
            .prefix("kpr")
            .tempdir_in("/tmp")
            .unwrap();
        Self {
            tmp,
            pids: Default::default(),
        }
    }

    fn dir(&self) -> &Path {
        self.tmp.path()
    }

    fn keep(&self, pid: u64) -> u32 {
        self.pids.borrow_mut().push(pid as u32);
        pid as u32
    }

    /// A hostd of this dir with its own `HOME`, so that nothing of the person's is read or written.
    fn spawn(&self) -> Daemon {
        self.run(&["hostd"], &[])
    }

    /// `atlas <args> --dir <dir>` of this sandbox, with `env`.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Daemon {
        let home = self.dir().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let child = Command::new(BIN)
            .args(args)
            .arg("--dir")
            .arg(self.dir())
            .env("HOME", &home)
            .env(paths::DIR_ENV, self.dir())
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(paths::open_log(self.dir()).unwrap())
            .spawn()
            .unwrap();
        Daemon(child)
    }

    /// A keeper started by the test, with the faults `env` names. It is reaped when it ends, as by the hostd or the
    /// supervisor that starts one; the sandbox ends it.
    async fn keeper(&self, env: &[(&str, &str)]) {
        let mut k = self.run(&["__keeper"], env);
        std::thread::spawn(move || {
            let _ = k.0.wait();
        });
        wait_for("the keeper", || {
            atlas_host::keeper::Keeper::at(self.dir()).hello().is_ok()
        })
        .await;
    }

    async fn start(&self) -> (Daemon, HostClient) {
        let d = self.spawn();
        (d, connect_when_up(self.dir()).await)
    }

    fn check(&self) -> Value {
        let o = hostd_cmd(self.dir(), &["--check", "--json"]);
        serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {o:?}"))
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let dir = self.dir().to_path_buf();
        if let Some(pid) = atlas_host::client::live_hostd_pid(&dir) {
            drop(Pid::of(pid.into(), &dir));
        }
        if let Some(k) = keeper_pid(&dir) {
            kill9(k);
        }
        for &p in self.pids.borrow().iter() {
            kill9(p);
        }
        if std::thread::panicking() {
            let log = std::fs::read_to_string(paths::log(&dir)).unwrap_or_default();
            eprintln!("hostd.log:\n{log}");
        }
    }
}

async fn create(c: &HostClient, cwd: &Path, argv: &[&str]) -> String {
    c.call("pty_create", json!({"cwd": cwd, "argv": argv}))
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn list(c: &HostClient) -> Vec<Value> {
    c.call("pty_list", json!({})).await.unwrap()["ptys"]
        .as_array()
        .cloned()
        .unwrap()
}

fn entry<'a>(list: &'a [Value], pty: &str) -> &'a Value {
    list.iter()
        .find(|p| p["pty"] == pty)
        .unwrap_or_else(|| panic!("{pty} is gone: {list:?}"))
}

/// `pty -> pid` of the live terminals.
async fn pids(sb: &Sandbox, c: &HostClient, ptys: &[String]) -> Vec<u32> {
    let l = list(c).await;
    ptys.iter()
        .map(|p| {
            let e = entry(&l, p);
            assert!(e["exited"].is_null(), "{e}");
            sb.keep(e["pid"].as_u64().unwrap())
        })
        .collect()
}

fn scrollback(dir: &Path, pty: &str) -> String {
    String::from_utf8_lossy(
        &std::fs::read(paths::scrollback_dir(dir).join(format!("{pty}.bin"))).unwrap_or_default(),
    )
    .into_owned()
}

async fn echoes(c: &HostClient, dir: &Path, pty: &str, word: &str) {
    c.call(
        "pty_write",
        json!({"pty": pty, "data": B64.encode(format!("{word}\n"))}),
    )
    .await
    .unwrap();
    wait_for("the echo", || scrollback(dir, pty).contains(word)).await;
}

/// The numbers printed, one per line, with how many are missing between the first and the last.
fn missing(text: &str) -> (u64, u64) {
    let mut last = 0;
    let mut lost = 0;
    // The last line may still be half written.
    for line in text.rsplit_once('\n').map_or("", |x| x.0).lines() {
        let Ok(n) = line.trim().parse::<u64>() else {
            panic!("a broken line: {line:?}");
        };
        lost += n.saturating_sub(last + 1);
        last = n;
    }
    (last, lost)
}

// Acceptance 1.
#[tokio::test(flavor = "multi_thread")]
async fn kill_9_of_hostd_keeps_20_terminals_and_loses_no_line_it_had_not_read() {
    const LINES: u64 = 40_000;
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    // 100 lines, then 2 ms of rest, until LINES: some 300 KB/s each, so the kill lands in the middle of output.
    let script = format!(
        "$|=1; for (1..{LINES}) {{ print \"$_\\n\"; select(undef,undef,undef,0.002) unless $_ % 100 }} sleep 600"
    );
    let mut ptys = Vec::new();
    for _ in 0..20 {
        ptys.push(create(&c, sb.dir(), &["perl", "-e", &script]).await);
    }
    let before = pids(&sb, &c, &ptys).await;
    wait_for("output", || {
        ptys.iter().all(|p| scrollback(sb.dir(), p).len() > 2000)
    })
    .await;

    kill9(d.0.id());
    d.0.wait().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        before.iter().all(|&p| alive(p)),
        "a program died with hostd"
    );

    let t0 = Instant::now();
    let (_d2, c2) = sb.start().await;
    let after = pids(&sb, &c2, &ptys).await;
    let took = t0.elapsed();
    assert_eq!(after, before);
    assert!(took < Duration::from_secs(2), "taken back in {took:?}");

    wait_for("every line", || {
        ptys.iter()
            .all(|p| scrollback(sb.dir(), p).contains(&format!("\n{LINES}\r\n")))
    })
    .await;
    let lost: Vec<u64> = ptys
        .iter()
        .map(|p| {
            let (last, lost) = missing(&scrollback(sb.dir(), p));
            assert_eq!(last, LINES);
            lost
        })
        .collect();
    eprintln!("MEASURED taken back in {took:?}; lines lost per terminal at kill -9: {lost:?}");
    // What hostd had read and not written: under 8 KiB and one read (1024 bytes on macOS, 16 KiB on Linux), at
    // seven bytes a line.
    let most = if cfg!(target_os = "macos") {
        1400
    } else {
        3600
    };
    assert!(lost.iter().all(|&l| l <= most), "{lost:?}");
}

// Acceptance 2.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_ends_while_hostd_is_away_reports_its_real_exit_code() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let go = sb.dir().join("go");
    let script = format!(
        "echo up; while [ ! -e '{}' ]; do sleep 0.01; done; echo bye; exit 7",
        go.display()
    );
    let pty = create(&c, sb.dir(), &["sh", "-c", &script]).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await[0];
    wait_for("up", || scrollback(sb.dir(), &pty).contains("up")).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    std::fs::write(&go, "").unwrap();
    // Long enough for it to have ended (macOS holds the exit until its output is read).
    tokio::time::sleep(Duration::from_millis(500)).await;

    let (_d2, c2) = sb.start().await;
    wait_exited(&c2, &pty).await;
    let l = list(&c2).await;
    assert_eq!(entry(&l, &pty)["exited"], json!({"code": 7}), "{l:?}");
    assert!(
        scrollback(sb.dir(), &pty).contains("bye"),
        "output was lost"
    );
    assert!(!alive(pid));
}

// Acceptance 3.
#[tokio::test(flavor = "multi_thread")]
async fn ten_crashes_in_a_row_cost_no_terminal() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let mut ptys = Vec::new();
    for _ in 0..3 {
        ptys.push(create(&c, sb.dir(), &["cat"]).await);
    }
    let before = pids(&sb, &c, &ptys).await;
    let mut c = c;
    for i in 0..10 {
        kill9(d.0.id());
        d.0.wait().unwrap();
        (d, c) = sb.start().await;
        assert_eq!(pids(&sb, &c, &ptys).await, before, "crash {i}");
    }
    for p in &ptys {
        echoes(&c, sb.dir(), p, "still-here").await;
    }
}

// A hostd killed while it starts, resizes or hands over leaves no program unlisted and none ended.
#[tokio::test(flavor = "multi_thread")]
async fn kill_in_the_middle_of_a_spawn_leaves_no_program_behind() {
    let sb = Sandbox::new();
    for delay in [0, 1, 3, 6, 10] {
        let (mut d, c) = sb.start().await;
        let mark = sb.dir().join(format!("pid-{delay}"));
        let script = format!("echo $$ > '{}'; exec sleep 600", mark.display());
        let c = std::sync::Arc::new(c);
        let spawning = tokio::spawn({
            let (c, dir) = (c.clone(), sb.dir().to_path_buf());
            async move {
                let _ = c
                    .call(
                        "pty_create",
                        json!({"cwd": dir, "argv": ["sh", "-c", script]}),
                    )
                    .await;
            }
        });
        tokio::time::sleep(Duration::from_millis(delay)).await;
        kill9(d.0.id());
        d.0.wait().unwrap();
        spawning.abort();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started: Option<u32> = std::fs::read_to_string(&mark)
            .ok()
            .and_then(|t| t.trim().parse().ok());
        let (mut d2, c2) = sb.start().await;
        if let Some(pid) = started {
            sb.keep(pid.into());
            let l = list(&c2).await;
            assert!(
                alive(pid) && l.iter().any(|p| p["pid"] == pid && p["exited"].is_null()),
                "after {delay} ms the program {pid} runs: {} and is not listed: {l:?}",
                alive(pid)
            );
        }
        kill9(d2.0.id());
        d2.0.wait().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_in_the_middle_of_a_resize_keeps_the_size_the_program_sees() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let pty = create(
        &c,
        sb.dir(),
        &["sh", "-c", "while read l; do stty size; done"],
    )
    .await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    let _ = tokio::time::timeout(
        Duration::from_millis(1),
        c.call("pty_resize", json!({"pty": pty, "cols": 101, "rows": 31})),
    )
    .await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&pty)).await, pid);
    let info = c2.call("pty_info", json!({"pty": pty})).await.unwrap();
    let (cols, rows) = (
        info["cols"].as_u64().unwrap(),
        info["rows"].as_u64().unwrap(),
    );
    c2.call("pty_write", json!({"pty": pty, "data": B64.encode("\n")}))
        .await
        .unwrap();
    wait_for("the size the program sees", || {
        scrollback(sb.dir(), &pty).contains(&format!("{rows} {cols}"))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_in_the_middle_of_a_live_upgrade_keeps_every_terminal() {
    let sb = Sandbox::new();
    for delay in [1, 15, 60] {
        let (mut d, c) = sb.start().await;
        let pty = create(&c, sb.dir(), &["cat"]).await;
        let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await;
        let c = std::sync::Arc::new(c);
        let upgrade = tokio::spawn({
            let c = c.clone();
            async move {
                let _ = c.call("upgrade", json!({"exe": BIN})).await;
            }
        });
        tokio::time::sleep(Duration::from_millis(delay)).await;
        kill9(d.0.id());
        d.0.wait().unwrap();
        upgrade.abort();
        // The successor serves if it already had everything; else a fresh one takes the terminals from the keeper.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let fresh = match HostClient::connect_dir(sb.dir(), "test").await {
            Ok(c) if c.call("info", json!({})).await.is_ok() => None,
            _ => Some(sb.start().await),
        };
        let c2 = connect_when_up(sb.dir()).await;
        assert_eq!(
            pids(&sb, &c2, std::slice::from_ref(&pty)).await,
            pid,
            "after {delay} ms"
        );
        echoes(&c2, sb.dir(), &pty, &format!("after-{delay}")).await;
        c2.call("pty_kill", json!({"pty": pty})).await.unwrap();
        c2.call("shutdown", json!({})).await.unwrap();
        drop(fresh);
        wait_for("hostd to end", || {
            atlas_host::client::live_hostd_pid(sb.dir()).is_none()
        })
        .await;
    }
}

// What happens is said, nothing hangs, and another keeper holds the terminals again.
#[tokio::test(flavor = "multi_thread")]
async fn a_killed_keeper_is_said_and_replaced_and_the_terminals_stay_protected() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let pty = create(&c, sb.dir(), &["cat"]).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    let keeper = keeper_pid(sb.dir()).expect("a keeper runs");
    kill9(keeper);
    wait_for("another keeper", || {
        keeper_pid(sb.dir()).is_some_and(|p| p != keeper)
    })
    .await;
    echoes(&c, sb.dir(), &pty, "keeper-gone").await;
    wait_for("it to be said", || {
        std::fs::read_to_string(paths::log(sb.dir()))
            .unwrap_or_default()
            .contains("a new keeper holds the terminals")
    })
    .await;
    let check = sb.check();
    assert_eq!(check["keeper"]["running"], true, "{check}");
    assert_eq!(check["keeper"]["held"], 1, "{check}");

    // Past a sweep: nothing was taken for an orphan, and a crash of hostd still ends nothing.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&pty)).await, pid);
    echoes(&c2, sb.dir(), &pty, "after-crash").await;
}

// A keeper that hangs delays nothing for long: hostd starts, starts terminals the old way and says so; what the
// keeper holds is adopted when it wakes up.
#[tokio::test(flavor = "multi_thread")]
async fn a_hung_keeper_never_blocks_the_start_and_its_terminals_come_back() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let held = create(&c, sb.dir(), &["cat"]).await;
    let held_pid = pids(&sb, &c, std::slice::from_ref(&held)).await;
    let keeper = keeper_pid(sb.dir()).unwrap();
    kill9(d.0.id());
    d.0.wait().unwrap();
    assert!(
        Command::new("kill")
            .args(["-STOP", &keeper.to_string()])
            .status()
            .unwrap()
            .success()
    );

    let t0 = Instant::now();
    let (_d2, c2) = sb.start().await;
    assert!(t0.elapsed() < Duration::from_secs(8), "{:?}", t0.elapsed());
    // Not shown as ended: it runs.
    assert!(
        list(&c2).await.iter().all(|p| p["pty"] != held.as_str()),
        "a running program is not shown as ended"
    );
    let new = create(&c2, sb.dir(), &["cat"]).await;
    pids(&sb, &c2, std::slice::from_ref(&new)).await;
    echoes(&c2, sb.dir(), &new, "without-keeper").await;
    let check = sb.check();
    assert_eq!(check["keeper"]["running"], false, "{check}");
    assert_eq!(check["keeper"]["problem"], "not_answering", "{check}");

    assert!(
        Command::new("kill")
            .args(["-CONT", &keeper.to_string()])
            .status()
            .unwrap()
            .success()
    );
    for _ in 0..200 {
        if list(&c2).await.iter().any(|p| p["pty"] == held.as_str()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&held)).await, held_pid);
    echoes(&c2, sb.dir(), &held, "adopted-late").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_hostds_racing_leave_one_hostd_one_keeper_and_the_terminals() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let pty = create(&c, sb.dir(), &["cat"]).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    let keeper = keeper_pid(sb.dir());
    kill9(d.0.id());
    d.0.wait().unwrap();
    let mut a = sb.spawn();
    let mut b = sb.spawn();
    let c2 = connect_when_up(sb.dir()).await;
    wait_for("the loser to leave", || {
        a.0.try_wait().unwrap().is_some() || b.0.try_wait().unwrap().is_some()
    })
    .await;
    assert!(
        a.0.try_wait().unwrap().is_none() || b.0.try_wait().unwrap().is_none(),
        "one serves"
    );
    assert_eq!(keeper_pid(sb.dir()), keeper);
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&pty)).await, pid);
    echoes(&c2, sb.dir(), &pty, "raced").await;
}

/// What a program is told about itself.
const PROBE: &str = "umask; stty size; tty | cut -c1-8; ps -o stat= -p $$ | tr -d ' ' | cut -c2-; \
    [ \"$(ps -o pgid= -p $$ | tr -d ' ')\" = $$ ] && echo leader; pwd; \
    env | grep -v -e '^ATLAS_PTY_ID=' -e '^ATLAS_SESSION' -e '^_=' | sort; echo END";

async fn probe(sb: &Sandbox, with_keeper: bool) -> String {
    // A held lock: no keeper can start, so hostd starts the program itself, as before #1568.
    let lock = std::fs::File::create(atlas_host::keeper::lock_file(sb.dir())).unwrap();
    if !with_keeper {
        assert!(atlas_core::sys::try_lock(&lock).unwrap());
    } else {
        drop(lock);
    }
    let child = Command::new("sh")
        .args(["-c", "umask 027; exec \"$0\" hostd --dir \"$1\"", BIN])
        .arg(sb.dir())
        .env("PROBE_VAR", "a value  with spaces")
        .env("HOME", sb.dir())
        .env(paths::DIR_ENV, sb.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _d = Daemon(child);
    let c = connect_when_up(sb.dir()).await;
    let pty = c
        .call(
            "pty_create",
            json!({"cwd": "/usr", "argv": ["sh", "-c", PROBE], "cols": 123, "rows": 45,
                   "env": {"ATLAS_PANE_KEY": "p9"}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for("the probe", || scrollback(sb.dir(), &pty).contains("END")).await;
    assert_eq!(sb.check()["keeper"]["running"], with_keeper);
    let out = scrollback(sb.dir(), &pty);
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    c.call("shutdown", json!({})).await.unwrap();
    wait_for("hostd and keeper to end", || {
        atlas_host::client::live_hostd_pid(sb.dir()).is_none()
            && (!with_keeper || keeper_pid(sb.dir()).is_none())
    })
    .await;
    out
}

// Programs see the same session, terminal, size, environment and umask with the keeper as without.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_sees_the_same_world_with_and_without_the_keeper() {
    let sb = Sandbox::new();
    let kept = probe(&sb, true).await;
    let direct = probe(&sb, false).await;
    assert!(
        kept.starts_with("0027\r\n45 123\r\n/dev/tty")
            || kept.starts_with("027\r\n45 123\r\n/dev/"),
        "{kept}"
    );
    assert!(
        kept.contains("leader") && kept.contains("PROBE_VAR=a value  with spaces"),
        "{kept}"
    );
    assert_eq!(kept, direct);
}

// Acceptance 4: a budget of the gate.
#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_with_50_terminals_stays_under_5_mb_and_uses_no_cpu_when_quiet() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let mut ptys = Vec::new();
    for _ in 0..50 {
        ptys.push(create(&c, sb.dir(), &["sleep", "600"]).await);
    }
    pids(&sb, &c, &ptys).await;
    let keeper = keeper_pid(sb.dir()).unwrap();
    let cpu = || {
        let o = Command::new("ps")
            .args(["-o", "time=", "-p", &keeper.to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = cpu();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let footprint = atlas_core::sys::mem_footprint(keeper).unwrap();
    eprintln!(
        "MEASURED keeper with 50 terminals: {footprint} bytes, CPU time {before} -> {}",
        cpu()
    );
    assert_eq!(cpu(), before, "a quiet keeper used CPU");
    // Linux reports resident pages, the binary's shared ones included; the budget is about what is its own.
    let limit = if cfg!(target_os = "macos") { 5 } else { 12 } << 20;
    assert!(footprint < limit, "{footprint} bytes");
}

// A newer keeper takes over in place: same pid, same children, their exit codes still known.
#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_keeper_keeps_its_terminals_and_their_exit_codes() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let pty = create(&c, sb.dir(), &["sh", "-c", "read l; exit 5"]).await;
    pids(&sb, &c, std::slice::from_ref(&pty)).await;
    let keeper = keeper_pid(sb.dir()).unwrap();
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    k.replace(Path::new(BIN)).unwrap();
    wait_for("the new image", || k.hello().is_ok_and(|h| h.held == 1)).await;
    assert_eq!(keeper_pid(sb.dir()), Some(keeper));
    c.call("pty_write", json!({"pty": pty, "data": B64.encode("\n")}))
        .await
        .unwrap();
    wait_exited(&c, &pty).await;
    assert_eq!(entry(&list(&c).await, &pty)["exited"], json!({"code": 5}));
}

/// A copy of an alpha.32 `atlas` (`~/.atlas/bin/atlas` of an install of that release).
fn old_binary(sb: &Sandbox) -> PathBuf {
    let src = std::env::var_os("ATLAS_OLD_BIN").expect("ATLAS_OLD_BIN");
    let copy = sb.dir().join("atlas-old");
    std::fs::copy(src, &copy).unwrap();
    copy
}

// The upgrade from alpha.32, which has no keeper: its terminals are parked in one at once; their exit codes stay
// unknown (they are not the keeper's children).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an alpha.32 atlas in ATLAS_OLD_BIN"]
async fn the_terminals_of_an_alpha32_hostd_survive_a_crash_after_the_upgrade() {
    let sb = Sandbox::new();
    let old = old_binary(&sb);
    let child = Command::new(&old)
        .args(["hostd", "--dir"])
        .arg(sb.dir())
        .env("HOME", sb.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut d = Daemon(child);
    let c = connect_when_up(sb.dir()).await;
    let old_pid = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    let pty = create(&c, sb.dir(), &["cat"]).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    assert_eq!(keeper_pid(sb.dir()), None, "alpha.32 has no keeper");
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c2 = connect_retry(sb.dir(), old_pid).await;
    d.0.wait().unwrap();
    let new = sb.keep(
        c2.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap(),
    );
    wait_for("the keeper to hold it", || {
        atlas_host::keeper::Keeper::at(sb.dir())
            .hello()
            .is_ok_and(|h| h.held == 1)
    })
    .await;
    kill9(new);
    wait_for("hostd to be gone", || !alive(new)).await;
    let (_d3, c3) = sb.start().await;
    assert_eq!(pids(&sb, &c3, std::slice::from_ref(&pty)).await, pid);
    echoes(&c3, sb.dir(), &pty, "parked").await;
}

// This hostd replaced by an older one keeps the terminals, and takes them back with their exit codes when the newer
// one returns.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an alpha.32 atlas in ATLAS_OLD_BIN"]
async fn an_older_hostd_and_back_keeps_the_terminals_and_their_exit_codes() {
    let sb = Sandbox::new();
    let old = old_binary(&sb);
    let (mut d, c) = sb.start().await;
    let first = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    let pty = create(
        &c,
        sb.dir(),
        &["sh", "-c", "read a; echo \"got $a\"; read b; exit 3"],
    )
    .await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    c.call("upgrade", json!({"exe": old})).await.unwrap();
    let c2 = connect_retry(sb.dir(), first).await;
    d.0.wait().unwrap();
    let second = c2.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    sb.keep(second);
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&pty)).await, pid);
    echoes(&c2, sb.dir(), &pty, "old-hostd").await;
    c2.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c3 = connect_retry(sb.dir(), second).await;
    sb.keep(
        c3.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap(),
    );
    assert_eq!(pids(&sb, &c3, std::slice::from_ref(&pty)).await, pid);
    c3.call("pty_write", json!({"pty": pty, "data": B64.encode("\n")}))
        .await
        .unwrap();
    wait_exited(&c3, &pty).await;
    assert_eq!(entry(&list(&c3).await, &pty)["exited"], json!({"code": 3}));
}

/// Echo latency and output throughput of the hostd of `ATLAS_BENCH_BIN` (this one by default): run it with the
/// binary of before a change and of after it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn measure_echo_latency_and_throughput() {
    let sb = Sandbox::new();
    let bin = std::env::var("ATLAS_BENCH_BIN").unwrap_or_else(|_| BIN.into());
    let child = Command::new(&bin)
        .args(["hostd", "--dir"])
        .arg(sb.dir())
        .env("HOME", sb.dir())
        .env(paths::DIR_ENV, sb.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _d = Daemon(child);
    let c = connect_when_up(sb.dir()).await;
    let echo = create(&c, sb.dir(), &["sh", "-c", "stty raw -echo; exec cat"]).await;
    pids(&sb, &c, std::slice::from_ref(&echo)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut ev = c.events();
    c.call("pty_attach", json!({"pty": echo, "replay": false}))
        .await
        .unwrap();
    let mut took = Vec::new();
    for _ in 0..500 {
        let t = Instant::now();
        c.call("pty_write", json!({"pty": echo, "data": B64.encode("x")}))
            .await
            .unwrap();
        while ev.recv().await.unwrap()["ev"] != "pty_output" {}
        took.push(t.elapsed());
    }
    took.sort();
    let mut rates = Vec::new();
    for _ in 0..5 {
        let script = "read go; yes 0123456789012345678901234567890123456789012345678901234567890 | head -n 500000";
        let flood = create(&c, sb.dir(), &["sh", "-c", script]).await;
        c.call(
            "pty_attach",
            json!({"pty": flood, "replay": false, "output": false}),
        )
        .await
        .unwrap();
        let t = Instant::now();
        c.call("pty_write", json!({"pty": flood, "data": B64.encode("\n")}))
            .await
            .unwrap();
        loop {
            let e = ev.recv().await.unwrap();
            if e["ev"] == "pty_exit" && e["pty"] == flood.as_str() {
                break;
            }
        }
        rates.push(500_000.0 * 63.0 / 1e6 / t.elapsed().as_secs_f64());
    }
    rates.sort_by(f64::total_cmp);
    eprintln!(
        "BENCH {bin}: echo p50 {:?} p95 {:?}; output {:.1} MB/s (median of 5)",
        took[250], took[475], rates[2]
    );
    c.call("shutdown", json!({})).await.unwrap();
}

/// The stand-in for the hostd that reads a program in pipes: a process of its own, so that it can be killed. It
/// copies what it reads into `out` and `err` at once, and says `KPR_SAY` on the program's input.
#[test]
#[ignore = "the child of a_program_in_pipes_outlives_its_reader_and_hostd"]
fn pipe_reader() {
    let Some(dir) = std::env::var_os("KPR_DIR").map(PathBuf::from) else {
        return;
    };
    let (id, say) = (
        std::env::var("KPR_ID").unwrap(),
        std::env::var("KPR_SAY").unwrap(),
    );
    let k = atlas_host::keeper::Keeper::at(&dir);
    let Ok(atlas_host::keeper::Stdio::Pipes {
        stdin,
        stdout,
        stderr,
    }) = k.take(&id)
    else {
        panic!("no pipes");
    };
    let copy = |from: std::os::fd::OwnedFd, name: &str| {
        let to = dir.join(name);
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let mut from = std::fs::File::from(from);
            let mut to = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(to)
                .unwrap();
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                to.write_all(&buf[..n]).unwrap();
            }
        })
    };
    let readers = [copy(stdout, "out"), copy(stderr, "err")];
    let mut input = std::fs::File::from(stdin.expect("the input is open"));
    std::io::Write::write_all(&mut input, format!("{say}\n").as_bytes()).unwrap();
    while !dir.join("end").exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(input);
    k.shut_input(&id).unwrap();
    for r in readers {
        r.join().unwrap();
    }
}

/// Numbered lines on stdout and stderr, each line of stdin echoed; exit 7 at the end of the input.
const PIPED: &str = r#"
$| = 1; my ($in, $r) = ("", ""); vec($r, 0, 1) = 1;
sub hear { sysread(STDIN, $in, 4096, length $in) or exit 7; print "echo: $1\n" while $in =~ s/^(.*)\n// }
for my $n (1 .. 40000) {
    print "$n\n"; print STDERR "$n\n";
    next if $n % 100;
    select(undef, undef, undef, 0.002);
    hear() if select(my $x = $r, undef, undef, 0);
}
print "done\n";
hear() while select(my $x = $r, undef, undef, undef);
"#;

/// The numbers of `text` in order, and how many of 1..=40000 are not there. A number twice or out of order means
/// bytes were read twice.
fn absent(text: &str) -> usize {
    let mut last = 0;
    let mut seen = 0;
    for n in text.lines().filter_map(|l| l.parse::<u32>().ok()) {
        // A line cut at the boundary of a loss can read as a smaller number.
        if n > last && n <= 40_000 {
            last = n;
            seen += 1;
        } else {
            assert!(n.to_string().len() < 5, "{n} after {last}");
        }
    }
    assert_eq!(last, 40_000);
    40_000 - seen
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_pipes_outlives_its_reader_and_hostd() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    let argv: Vec<String> = ["perl", "-e", PIPED].map(String::from).into();
    let env: Vec<_> = std::env::vars_os().collect();
    let started = k
        .spawn(&atlas_host::keeper::Spawn {
            id: "piped",
            argv: &argv,
            cwd: sb.dir().to_str().unwrap(),
            env: &env,
            cols: 0,
            rows: 0,
            umask: 0o022,
            pipes: true,
        })
        .unwrap();
    let pid = sb.keep(started.pid.into());
    // The keeper's copies are the only other ones: ours go.
    drop(started);
    let reader = |say: &str| {
        Daemon(
            Command::new(std::env::current_exe().unwrap())
                .args(["keeper::pipe_reader", "--exact", "--include-ignored"])
                .env("KPR_DIR", sb.dir())
                .env("KPR_ID", "piped")
                .env("KPR_SAY", say)
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    };
    let text = |name: &str| std::fs::read_to_string(sb.dir().join(name)).unwrap_or_default();

    let first = reader("first");
    wait_for("output", || text("out").contains("echo: first\n")).await;
    drop(first);
    kill9(d.0.id());
    d.0.wait().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(alive(pid), "the program died with its reader");

    // A hostd that does not know the program leaves it alone, and a newer keeper takes it over.
    let (_d2, c2) = sb.start().await;
    drop(c);
    assert!(list(&c2).await.is_empty(), "not a terminal");
    k.replace(Path::new(BIN)).unwrap();
    wait_for("the new image", || k.hello().is_ok_and(|h| h.held == 1)).await;
    let e = k.list().unwrap().remove(0);
    assert!(e.pipes && e.has_fd && e.exited.is_none(), "{e:?}");

    let _second = reader("second");
    wait_for("the end of the numbers", || {
        text("out").contains("done\n") && text("out").contains("echo: second\n")
    })
    .await;
    std::fs::write(sb.dir().join("end"), "").unwrap();
    assert_eq!(k.wait("piped").unwrap(), Some(7));
    wait_for("the last words", || text("err").ends_with("40000\n")).await;
    let lost = (absent(&text("out")), absent(&text("err")));
    eprintln!("MEASURED lines lost by a reader killed in pipes (stdout, stderr): {lost:?}");
    // At most the one read it had not written: 4096 bytes of lines of six bytes.
    assert!(lost.0 <= 700 && lost.1 <= 700, "{lost:?}");
}

/// Ask for the list until every terminal of `ptys` is back with its pid; none may ever read as ended meanwhile.
async fn all_back(sb: &Sandbox, c: &HostClient, ptys: &[String], before: &[u32]) {
    for _ in 0..400 {
        let l = list(c).await;
        for p in l
            .iter()
            .filter(|p| ptys.iter().any(|x| p["pty"] == x.as_str()))
        {
            assert!(
                p["exited"].is_null(),
                "a running program reads as ended: {p}"
            );
        }
        if ptys
            .iter()
            .all(|x| l.iter().any(|p| p["pty"] == x.as_str()))
        {
            assert_eq!(pids(sb, c, ptys).await, before);
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not all came back: {:?}", list(c).await);
}

async fn cats(c: &HostClient, dir: &Path, n: usize) -> Vec<String> {
    let mut ptys = Vec::new();
    for _ in 0..n {
        ptys.push(create(c, dir, &["cat"]).await);
    }
    ptys
}

fn held(dir: &Path) -> u32 {
    atlas_host::keeper::Keeper::at(dir)
        .hello()
        .map_or(0, |h| h.held)
}

// Review 1: hostd stopped after 2 s, or after one slow answer, and showed the rest as ended for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_slow_to_take_back_is_never_shown_as_ended_and_arrives() {
    // Each take slow (the deadline passes), then one take slower than hostd waits for any answer.
    for fault in ["700", "2500:1"] {
        let sb = Sandbox::new();
        sb.keeper(&[("ATLAS_TEST_KEEPER_TAKE_MS", fault)]).await;
        let (mut d, c) = sb.start().await;
        let ptys = cats(&c, sb.dir(), 5).await;
        let before = pids(&sb, &c, &ptys).await;
        kill9(d.0.id());
        d.0.wait().unwrap();
        let (_d2, c2) = sb.start().await;
        if fault == "700" {
            let check = sb.check();
            assert!(check["keeper"]["missing"].as_u64().unwrap() > 0, "{check}");
        }
        all_back(&sb, &c2, &ptys, &before).await;
        wait_for("none missing", || sb.check()["keeper"]["missing"] == 0).await;
        echoes(&c2, sb.dir(), &ptys[4], "arrived").await;
    }
}

// Review 2: a record that a full disk never wrote, or that does not read, meant SIGKILL.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_or_unreadable_record_never_ends_a_program() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    let record = |p: &str| paths::scrollback_dir(sb.dir()).join(format!("{p}.json"));
    std::fs::remove_file(record(&ptys[0])).unwrap();
    std::fs::write(record(&ptys[1]), "{ from another version").unwrap();
    let (_d2, c2) = sb.start().await;
    all_back(&sb, &c2, &ptys, &before).await;
    for p in &ptys {
        echoes(&c2, sb.dir(), p, "kept").await;
    }
}

/// `atlas doctor --hygiene --fix` over the registry of the sandbox.
fn doctor_fix(sb: &Sandbox) {
    let o = Command::new(BIN)
        .args(["doctor", "--hygiene", "--fix", "--json"])
        .current_dir(sb.dir())
        .env("HOME", sb.dir().join("home"))
        .env(paths::DIR_ENV, sb.dir())
        .env_remove("ATLAS_HYGIENE_DIR")
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
}

/// The pid the registry names as the holder of terminal `pty`.
fn owner(dir: &Path, pty: &str) -> Option<u32> {
    let v: Value =
        serde_json::from_slice(&std::fs::read(dir.join("hygiene/registry.json")).ok()?).ok()?;
    let root = v["roots"]
        .as_array()?
        .iter()
        .find(|r| r["session"] == pty)?;
    Some(root["owner"]["pid"].as_u64()? as u32)
}

// Review 3: the keeper died while the registry could not be written, the records still named it, and the sweep
// ended every terminal.
#[tokio::test(flavor = "multi_thread")]
async fn no_sweep_ends_a_terminal_while_the_registry_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 3).await;
    let before = pids(&sb, &c, &ptys).await;
    let hygiene = sb.dir().join("hygiene");
    wait_for("the records", || {
        ptys.iter().all(|p| owner(sb.dir(), p).is_some())
    })
    .await;
    // A held lock and a folder that takes no new file (a full disk).
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .open(hygiene.join("registry.lock"))
        .unwrap();
    wait_for("the lock", || atlas_core::sys::try_lock(&lock).unwrap()).await;
    let mode = |m| std::fs::set_permissions(&hygiene, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let first = keeper_pid(sb.dir()).unwrap();
    kill9(first);
    for _ in 0..600 {
        if keeper_pid(sb.dir()).is_some_and(|k| k != first) && held(sb.dir()) == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Past the sweep's own wait for the lock and its grace.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(before.iter().all(|&p| alive(p)), "a sweep ended a terminal");
    assert_eq!(held(sb.dir()), 3, "another keeper holds them");
    mode(0o700);
    drop(lock);
    // The records catch up with who holds them.
    let now = keeper_pid(sb.dir());
    wait_for("the records to name the keeper", || {
        ptys.iter().all(|p| owner(sb.dir(), p) == now)
    })
    .await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    doctor_fix(&sb);
    assert!(before.iter().all(|&p| alive(p)), "doctor ended a terminal");
}

// Review 4: a parked terminal stayed registered to hostd, so with hostd away any sweep ended it.
#[tokio::test(flavor = "multi_thread")]
async fn a_parked_terminal_survives_a_sweep_while_hostd_is_away() {
    let sb = Sandbox::new();
    // As after an app update on macOS: the keeper starts nothing, hostd starts and parks.
    let mut d = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_STALE", "1")]);
    let c = connect_when_up(sb.dir()).await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    wait_for("the keeper to own them", || {
        held(sb.dir()) == 2
            && ptys
                .iter()
                .all(|p| owner(sb.dir(), p) == keeper_pid(sb.dir()))
    })
    .await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    doctor_fix(&sb);
    assert!(
        before.iter().all(|&p| alive(p)),
        "doctor ended a parked terminal"
    );
}

// Review 5: a spawn the keeper was slow to answer left a terminal that was never held.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_spawn_still_ends_up_held_and_runs_once() {
    let sb = Sandbox::new();
    sb.keeper(&[("ATLAS_TEST_KEEPER_SPAWN_MS", "3000:1")]).await;
    let (mut d, c) = sb.start().await;
    let marks = sb.dir().join("started");
    let script = format!("echo $$ >> '{}'; exec cat", marks.display());
    let pty = create(&c, sb.dir(), &["sh", "-c", &script]).await;
    let before = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    wait_for("the keeper to hold it", || held(sb.dir()) == 1).await;
    // Past the slow spawn: what it started late, if anything, is gone.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let running: Vec<u32> = std::fs::read_to_string(&marks)
        .unwrap()
        .lines()
        .filter_map(|l| l.parse().ok())
        .filter(|&p| alive(p))
        .collect();
    assert_eq!(running, before);
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&pty)).await, before);
}

// Review 6: one client that never read its answers held every other for hours.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_never_reads_does_not_freeze_the_keeper() {
    use std::io::Write;
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    cats(&c, sb.dir(), 10).await;
    let mut deaf =
        std::os::unix::net::UnixStream::connect(atlas_host::keeper::socket(sb.dir())).unwrap();
    let list = [3, 0, 0, 0, 1, 0, 4].repeat(2000);
    deaf.write_all(&list).unwrap();
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..5 {
        let t = Instant::now();
        k.hello().unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "{:?}",
            t.elapsed()
        );
    }
}

// Review 7: the keeper left, hanging up every program, when its socket file was removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_whose_socket_is_removed_keeps_its_programs_and_listens_again() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    let keeper = keeper_pid(sb.dir()).unwrap();
    kill9(d.0.id());
    d.0.wait().unwrap();
    std::fs::remove_file(atlas_host::keeper::socket(sb.dir())).unwrap();
    wait_for("it to listen again", || {
        atlas_host::keeper::Keeper::at(sb.dir())
            .hello()
            .is_ok_and(|h| h.pid == keeper && h.held == 2)
    })
    .await;
    assert!(before.iter().all(|&p| alive(p)));
    let (_d2, c2) = sb.start().await;
    all_back(&sb, &c2, &ptys, &before).await;
}

// Review 8: an older keeper was replaced before its terminals were taken: a new image that failed closed them all.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_keeper_that_cannot_start_costs_no_terminal() {
    let sb = Sandbox::new();
    sb.keeper(&[
        ("ATLAS_TEST_KEEPER_REVISION", "0"),
        ("ATLAS_TEST_KEEPER_RESUME_FAILS", "1"),
    ])
    .await;
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    let argv = [String::from("cat")];
    let env: Vec<_> = std::env::vars_os().collect();
    let mut before = Vec::new();
    for id in ["one", "two"] {
        let started = k
            .spawn(&atlas_host::keeper::Spawn {
                id,
                argv: &argv,
                cwd: sb.dir().to_str().unwrap(),
                env: &env,
                cols: 80,
                rows: 24,
                umask: 0o022,
                pipes: false,
            })
            .unwrap();
        before.push(sb.keep(started.pid.into()));
    }
    let ptys = vec![String::from("one"), String::from("two")];
    let (_d, c) = sb.start().await;
    all_back(&sb, &c, &ptys, &before).await;
    wait_for("another keeper to hold them", || held(sb.dir()) == 2).await;
    assert!(before.iter().all(|&p| alive(p)));
}

// Review 9: a keeper left from before an app update was dropped with the last words and exit codes unread.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_keeper_is_left_only_after_its_last_words_are_read() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let go = sb.dir().join("go");
    let script = format!(
        "echo up; while [ ! -e '{}' ]; do sleep 0.01; done; exit 7",
        go.display()
    );
    let pty = create(&c, sb.dir(), &["sh", "-c", &script]).await;
    pids(&sb, &c, std::slice::from_ref(&pty)).await;
    wait_for("up", || scrollback(sb.dir(), &pty).contains("up")).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    std::fs::write(&go, "").unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _d2 = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_STALE", "1")]);
    let c2 = connect_when_up(sb.dir()).await;
    wait_exited(&c2, &pty).await;
    assert_eq!(entry(&list(&c2).await, &pty)["exited"], json!({"code": 7}));
    assert!(scrollback(sb.dir(), &pty).contains("up"));
}

// A hung keeper must not stall a connection: what a client signals is signalled and the next requests are answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_hung_keeper_never_stalls_a_signal() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    let keeper = keeper_pid(sb.dir()).unwrap().to_string();
    let send = |s: &str| {
        assert!(
            Command::new("kill")
                .args([s, &keeper])
                .status()
                .unwrap()
                .success()
        )
    };
    send("-STOP");
    let t = Instant::now();
    c.call("pty_signal", json!({"pty": ptys[0], "signal": "INT"}))
        .await
        .unwrap();
    c.call("pty_list", json!({})).await.unwrap();
    let took = t.elapsed();
    send("-CONT");
    assert!(took < Duration::from_millis(1000), "{took:?}");
    wait_exited(&c, &ptys[0]).await;
    assert!(alive(before[1]));
}

// Who ended a terminal is known from the signal; the keeper is the parent, so it has to say it.
#[tokio::test(flavor = "multi_thread")]
async fn the_keeper_says_which_signal_ended_a_program() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let pty = create(&c, sb.dir(), &["sh", "-c", "read l; kill -TERM $$"]).await;
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    let waiting = {
        let (k, pty) = (k.clone(), pty.clone());
        std::thread::spawn(move || k.wait_end(&pty))
    };
    c.call("pty_write", json!({"pty": pty, "data": B64.encode("\n")}))
        .await
        .unwrap();
    assert_eq!(waiting.join().unwrap().unwrap(), (Some(1), Some(15)));
}
