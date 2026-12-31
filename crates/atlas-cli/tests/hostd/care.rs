//! hostd looking after itself (#1570), on the real binary with its output in its own `hostd.log`, as every
//! launcher starts it.

use std::path::Path;
use std::process::{Command, Stdio};

use atlas_host::{HostClient, paths};
use serde_json::{Value, json};

use crate::common::{BIN, Daemon, wait_for};

/// A crew server: only one answers the crew's commands.
const CREW: (&str, &str) = ("ATLAS_CREW_HOST", "1");

/// hostd of `dir`, its own HOME under it, writing to `hostd.log`.
fn spawn(dir: &Path, env: &[(&str, &str)]) -> Daemon {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let log = paths::open_log(dir).unwrap();
    let mut cmd = Command::new(BIN);
    cmd.args(["hostd", "--dir"])
        .arg(dir)
        .env("HOME", &home)
        .env_remove("ATLAS_HOSTD_BREAK")
        .env("ATLAS_MOBILE_RELAY", "0")
        .env("ATLAS_MOBILE_LOOPBACK", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    for (k, v) in env {
        cmd.env(k, v);
    }
    Daemon(cmd.spawn().unwrap())
}

async fn start(dir: &Path, env: &[(&str, &str)]) -> (Daemon, HostClient) {
    let mut d = spawn(dir, env);
    for _ in 0..400 {
        if let Ok(c) = HostClient::connect_dir(dir, "desktop").await {
            return (d, c);
        }
        if let Some(status) = d.0.try_wait().unwrap() {
            panic!("hostd ended at start: {status}\n{}", log_of(dir));
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("hostd did not start\n{}", log_of(dir));
}

fn log_of(dir: &Path) -> String {
    let text = std::fs::read(paths::log(dir)).unwrap_or_default();
    String::from_utf8_lossy(&text[text.len().saturating_sub(4000)..]).into_owned()
}

fn check(dir: &Path) -> Value {
    let out = Command::new(BIN)
        .args(["hostd", "--check", "--json", "--dir"])
        .arg(dir)
        .env("HOME", dir.join("home"))
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

fn write(dir: &Path, file: &str, data: &[u8]) {
    let p = dir.join(file);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

async fn a_terminal_works(c: &HostClient, dir: &Path) {
    let p = c
        .call(
            "pty_create",
            json!({"cwd": dir, "argv": ["/bin/cat"], "cols": 80, "rows": 24}),
        )
        .await
        .unwrap();
    let id = p["pty"].as_str().unwrap().to_string();
    c.call("pty_kill", json!({"pty": id})).await.unwrap();
}

#[tokio::test]
async fn a_log_over_its_limit_is_cut_at_start() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "hostd.log",
        "noise line\n".repeat(2 << 20).as_bytes(),
    );
    let (_h, _c) = start(d.path(), &[]).await;
    let len = |n: &str| std::fs::metadata(d.path().join(n)).map_or(0, |m| m.len());
    let total = len("hostd.log") + len("hostd.log.1");
    assert!(total <= 8 << 20, "{total}");
}

/// The owner's log had 350 490 of these lines: one per folder of records without a crewmate, at every listing.
#[tokio::test]
async fn folders_of_records_are_not_crewmates_and_a_broken_one_is_said_once() {
    let d = tempfile::tempdir().unwrap();
    for n in 0..150 {
        write(d.path(), &format!("crew/gone-{n}/audit.jsonl"), b"{}\n");
    }
    write(d.path(), "crew/broken/crewmate.json", br#"{"id":"broken"}"#);
    let (_h, c) = start(d.path(), &[CREW]).await;
    for _ in 0..20 {
        c.call("crewmate_list", json!({})).await.unwrap();
    }
    c.call("shutdown", json!({})).await.unwrap();
    wait_for("the pid file to go", || !paths::pid(d.path()).exists()).await;
    let log = std::fs::read_to_string(paths::log(d.path())).unwrap();
    let said: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("skipped, unreadable"))
        .collect();
    // Once in full, and then how many more times. A thread still at work when hostd gives its output back to the file
    // may say it after that, uncounted.
    assert_eq!(
        said.iter().position(|l| l.contains(" more times: ")),
        Some(1),
        "{} lines: {:?}",
        said.len(),
        &said[..said.len().min(3)]
    );
    assert!(
        said[0].starts_with("atlas crew: crewmate broken"),
        "{}",
        said[0]
    );
    assert!(
        !log.contains("gone-"),
        "a folder of records was called a crewmate"
    );
}

#[tokio::test]
async fn hostd_starts_over_damaged_files_and_keeps_them() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        "crew.json",
        "plan-usage.json",
        "mobile/key",
        "mobile/devices.json",
        "mobile/invites.json",
        "engine-accounts/index.json",
        "crew/c1/crewmate.json",
        "hostd/scrollback/s1.json",
        "hostd/care.json",
        "hostd.token",
    ];
    for f in files {
        write(d.path(), f, b"\x00\x01{\"trunc");
    }
    let (_h, c) = start(d.path(), &[]).await;
    a_terminal_works(&c, d.path()).await;
    let damaged = check(d.path())["damaged"].clone();
    let named: Vec<&str> = damaged
        .as_array()
        .unwrap_or_else(|| panic!("no damaged list: {damaged}"))
        .iter()
        .filter_map(|x| x["file"].as_str())
        .collect();
    for f in files {
        assert!(named.iter().any(|n| n.ends_with(f)), "{f} in {named:?}");
    }
}

#[tokio::test]
async fn a_clean_exit_a_kill_a_crash_and_a_reboot_give_four_causes() {
    let d = tempfile::tempdir().unwrap();
    let cause = |dir: &Path| check(dir)["last_end"]["cause"].clone();
    let (mut h, c) = start(d.path(), &[]).await;
    c.call("shutdown", json!({})).await.unwrap();
    h.0.wait().unwrap();
    let (h, _c) = start(d.path(), &[]).await;
    assert_eq!(cause(d.path()), "clean");
    drop(h); // SIGKILL
    let (mut h, _c) = start(d.path(), &[("ATLAS_HOSTD_BREAK", "main")]).await;
    assert_eq!(cause(d.path()), "signal");
    h.0.wait().unwrap();
    let (h, _c) = start(d.path(), &[]).await;
    assert_eq!(cause(d.path()), "crash", "{}", log_of(d.path()));
    drop(h);
    // As if the computer had restarted since.
    let care = d.path().join("hostd/care.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&care).unwrap()).unwrap();
    v["run"]["boot"] = json!("1");
    std::fs::write(&care, v.to_string()).unwrap();
    let (_h, _c) = start(d.path(), &[]).await;
    assert_eq!(cause(d.path()), "reboot");
}

// A hostd of another folder (a test's, an agent's) wrote its end into the person's own app log, and their app would
// have shown a crash that was not theirs.
#[tokio::test]
async fn an_end_is_told_to_the_app_of_its_own_folder_and_to_no_other() {
    let d = tempfile::tempdir().unwrap();
    let own = d.path().join("desktop/app.log");
    let persons = d.path().join("home/.atlas/desktop/app.log");
    for log in [&own, &persons] {
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(log, "").unwrap();
    }
    let (h, _c) = start(d.path(), &[]).await;
    drop(h); // SIGKILL
    let (_h, _c) = start(d.path(), &[]).await;
    let told = std::fs::read_to_string(&own).unwrap();
    assert!(told.contains("hostd-exited: end="), "{told:?}");
    assert_eq!(std::fs::read_to_string(&persons).unwrap(), "");
}

#[tokio::test]
async fn a_crew_that_panics_at_start_leaves_terminals_and_is_named() {
    let d = tempfile::tempdir().unwrap();
    let (_h, c) = start(d.path(), &[CREW, ("ATLAS_HOSTD_BREAK", "crew")]).await;
    a_terminal_works(&c, d.path()).await;
    let off = check(d.path())["parts_off"].clone();
    assert_eq!(off[0]["part"], "crew", "{off}");
    let e = c.call("crewmate_list", json!({})).await.unwrap_err();
    assert!(format!("{e:#}").contains("crew is off"), "{e:#}");
    c.call("lsp_status", json!({})).await.unwrap();
}

#[tokio::test]
async fn after_three_ends_in_a_minute_only_terminals_start_and_the_rest_comes_back() {
    // Seen in the real app: a chat came back last, two minutes after its answer had stopped on the screen.
    comes_back(&[], "chat").await;
}

#[tokio::test]
async fn on_a_crew_server_the_crew_comes_back_first() {
    let (_d, _h, c) = comes_back(&[CREW], "crew").await;
    c.call("crewmate_list", json!({})).await.unwrap();
}

async fn comes_back(env: &[(&str, &str)], first: &str) -> (tempfile::TempDir, Daemon, HostClient) {
    let d = tempfile::tempdir().unwrap();
    for _ in 0..3 {
        let (h, _c) = start(d.path(), &[]).await;
        drop(h);
    }
    let env = [env, &[("ATLAS_HOSTD_LOOP_STEP_MS", "1500")]].concat();
    let (h, c) = start(d.path(), &env).await;
    let report = check(d.path());
    assert_eq!(report["crash_loop"], true, "{report}");
    assert_eq!(report["parts_off"].as_array().unwrap().len(), 4, "{report}");
    assert!(c.call("crewmate_list", json!({})).await.is_err());
    a_terminal_works(&c, d.path()).await;
    let left = || {
        let off = check(d.path())["parts_off"].clone();
        let names = off.as_array().into_iter().flatten();
        names
            .filter_map(|p| p["part"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    wait_for("the first part back on", || left().len() < 4).await;
    assert!(!left().contains(&first.into()), "{:?}", left());
    wait_for("every part back on", || {
        check(d.path())["parts_off"]
            .as_array()
            .is_some_and(Vec::is_empty)
    })
    .await;
    (d, h, c)
}

#[tokio::test]
async fn a_blocked_runtime_leaves_a_stack_sample_and_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let mut h = spawn(
        d.path(),
        &[
            ("ATLAS_HOSTD_BREAK", "stall"),
            ("ATLAS_HOSTD_STALL_MS", "1500"),
        ],
    );
    wait_for("the report", || {
        paths::pid(d.path()).exists() && check(d.path())["stuck"]["sample"].is_string()
    })
    .await;
    assert!(h.0.try_wait().unwrap().is_none(), "reported, not ended");
}

/// 2026-12-30: the window server was killed, macOS ended the login, and hostd went on in it. Every new terminal was cut
/// off from the system (no window, no SSH, no signing) and nothing said why. The keeper starts the terminals, so a
/// restart must replace it too.
#[tokio::test]
async fn a_hostd_whose_login_ended_says_so_and_a_restart_replaces_its_keeper() {
    let d = tempfile::tempdir().unwrap();
    let look = ("ATLAS_HOSTD_DISK_MS", "100");
    let sleeper = || json!({"cwd": d.path(), "argv": ["/bin/sleep", "60"], "cols": 80, "rows": 24});
    let (mut h, c) = start(d.path(), &[("ATLAS_TEST_LOGIN", "over"), look]).await;
    c.call("pty_create", sleeper()).await.unwrap();
    let mut told = false;
    for _ in 0..200 {
        told = c.call("info", json!({})).await.unwrap()["login_ended"] == true;
        if told {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(told, "{}", log_of(d.path()));
    assert_eq!(check(d.path())["login_ended"], true);
    let keeper = || atlas_host::keeper::pid(d.path());
    wait_for("a keeper", || keeper().is_some()).await;
    let old = keeper();
    // Something hostd does not end by itself: a keeper that holds a running program refuses to leave.
    atlas_host::keeper::Keeper::at(d.path())
        .spawn(&atlas_host::keeper::Spawn {
            id: "stays",
            argv: &["/bin/sleep".into(), "60".into()],
            cwd: d.path().to_str().unwrap(),
            env: &[],
            cols: 0,
            rows: 0,
            umask: 0o022,
            pipes: true,
        })
        .unwrap();
    c.call("shutdown", json!({})).await.unwrap();
    wait_for("hostd to end", || h.0.try_wait().unwrap().is_some()).await;
    let (_h, c) = start(d.path(), &[look]).await;
    c.call("pty_create", sleeper()).await.unwrap();
    wait_for("the next keeper", || keeper().is_some()).await;
    assert_ne!(
        keeper(),
        old,
        "the old login's keeper starts broken terminals"
    );
    c.call("shutdown", json!({})).await.unwrap();
}

/// The write errors are injected (a folder without write permission), never by filling this computer's disk.
#[tokio::test]
async fn a_folder_that_cannot_be_written_keeps_terminals_and_is_said_once_until_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let (_h, c) = start(d.path(), &[("ATLAS_HOSTD_DISK_MS", "100")]).await;
    let folders = [d.path().join("hostd"), d.path().join("hostd/scrollback")];
    let mode = |m: u32| {
        for f in &folders {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(m)).unwrap();
        }
    };
    let told = async |want: bool| {
        for _ in 0..200 {
            if c.call("info", json!({})).await.unwrap()["unwritable"].is_object() == want {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("unwritable never became {want}\n{}", log_of(d.path()));
    };
    mode(0o500);
    told(true).await;
    let opened = c
        .call(
            "pty_create",
            json!({"cwd": d.path(), "argv": ["/bin/sh", "-c", "echo still-here; sleep 30"], "cols": 80, "rows": 24}),
        )
        .await
        .expect("a terminal on a folder that cannot be written");
    let pty = opened["pty"].as_str().unwrap().to_string();
    let mut seen = String::new();
    for _ in 0..200 {
        let r = c.call("pty_read", json!({"pty": pty})).await.unwrap();
        seen = r["text"].as_str().unwrap_or_default().to_string();
        if seen.contains("still-here") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(seen.contains("still-here"), "{seen}");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    mode(0o700);
    told(false).await;
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    let log = std::fs::read_to_string(paths::log(d.path())).unwrap();
    assert_eq!(log.matches("cannot write its folder").count(), 1, "{log}");
}

/// A person's own computer that hosts crewmates (no `ATLAS_CREW_HOST`): a crew that cannot start is off, and the
/// person's terminals work.
#[tokio::test]
async fn on_ones_own_computer_a_crew_that_panics_leaves_the_persons_terminals() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "crew/this-computer.json", br#"{"beat":0}"#);
    let (_h, c) = start(d.path(), &[("ATLAS_HOSTD_BREAK", "crew")]).await;
    a_terminal_works(&c, d.path()).await;
    let off = check(d.path())["parts_off"].clone();
    assert_eq!(off[0]["part"], "crew", "{off}");
    let e = c.call("crewmate_list", json!({})).await.unwrap_err();
    assert!(format!("{e:#}").contains("crew is off"), "{e:#}");
}

/// The record that this computer hosts crewmates is a file of the crew folder, not a damaged crewmate.
#[tokio::test]
async fn on_ones_own_computer_the_record_is_not_listed_as_a_broken_crewmate() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "crew/this-computer.json", br#"{"beat":0}"#);
    let (_h, c) = start(d.path(), &[]).await;
    let list = c.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"], json!([]));
    let log = std::fs::read_to_string(paths::log(d.path())).unwrap();
    assert!(!log.contains("skipped, unreadable"), "{log}");
}
