//! #1568, the faults an independent review found: each of these ended or hid running work.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use atlas_host::{HostClient, paths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::common::*;
use crate::keeper::{
    Sandbox, alive, create, echoes, entry, keeper_pid, kill9, list, pids, scrollback,
};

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
    assert!(before.iter().all(|&p| alive(p)), "a sweep ended a terminal");
    assert_eq!(held(sb.dir()), 3, "another keeper holds them");
    // With hostd gone and the registry still unwritable, so still naming the dead keeper.
    kill9(d.0.id());
    d.0.wait().unwrap();
    drop(lock);
    doctor_fix(&sb);
    assert!(before.iter().all(|&p| alive(p)), "doctor ended a terminal");
    mode(0o700);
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

// 2026-12-30, a macOS login that had ended: every process there answers for itself, so each new keeper was taken for one
// of another app too. An idle hostd ended it and started the next, several times a second, for as long as it ran.
#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_of_another_app_is_replaced_once_not_over_and_over() {
    let sb = Sandbox::new();
    sb.keeper(&[]).await;
    let first = keeper_pid(sb.dir()).unwrap();
    let _d = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_STALE", "1")]);
    connect_when_up(sb.dir()).await;
    let mut seen = std::collections::BTreeSet::new();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        seen.extend(keeper_pid(sb.dir()).filter(|&k| k != first && alive(k)));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(seen.len(), 1, "keepers started after {first}: {seen:?}");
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
    assert_eq!(
        entry(&list(&c2).await, &pty)["exited"],
        json!({"code": 7, "by": "exit"})
    );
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

/// `atlas <args>` of the sandbox with standard error on a pipe: dropping `.0.stderr` leaves it taking nothing.
fn piped(sb: &Sandbox, args: &[&str]) -> Daemon {
    let home = sb.dir().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let child = Command::new(BIN)
        .args(args)
        .arg("--dir")
        .arg(sb.dir())
        .env("HOME", &home)
        .env(paths::DIR_ENV, sb.dir())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    Daemon(child)
}

// Review N7: a line that could not be written panicked: the keeper, with every terminal, ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_that_cannot_write_its_log_stays() {
    let sb = Sandbox::new();
    let mut keeper = piped(&sb, &["__keeper"]);
    drop(keeper.0.stderr.take());
    let pid = keeper.0.id();
    std::thread::spawn(move || {
        let _ = keeper.0.wait();
    });
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    wait_for("the keeper", || k.hello().is_ok()).await;
    // A file that is no program: the replacement fails and the keeper says so.
    let plain = sb.dir().join("plain");
    std::fs::write(&plain, "").unwrap();
    k.replace(&plain).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(k.hello().unwrap().pid, pid);
}

// Review N7: the same panic ended hostd's keeper watch, and no other keeper was ever started.
#[tokio::test(flavor = "multi_thread")]
async fn hostd_that_cannot_write_its_log_still_replaces_a_dead_keeper() {
    let sb = Sandbox::new();
    let mut d = piped(&sb, &["hostd"]);
    let c = connect_when_up(sb.dir()).await;
    drop(d.0.stderr.take());
    cats(&c, sb.dir(), 2).await;
    wait_for("the keeper to hold them", || held(sb.dir()) == 2).await;
    let first = keeper_pid(sb.dir()).unwrap();
    kill9(first);
    wait_for("another keeper to hold them", || {
        keeper_pid(sb.dir()).is_some_and(|k| k != first) && held(sb.dir()) == 2
    })
    .await;
}

// Review N2: a terminal stuck on a dead mount held every upgrade, and behind it every new terminal, for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_spawn_that_never_ends_blocks_neither_new_terminals_nor_hostd() {
    let sb = Sandbox::new();
    let _d = sb.run(
        &["hostd"],
        &[("ATLAS_TEST_KEEPER_HOSTD_SPAWN_MS", "600000:1")],
    );
    let c = connect_when_up(sb.dir()).await;
    let stuck = {
        let (c, dir) = (connect_when_up(sb.dir()).await, sb.dir().to_path_buf());
        tokio::spawn(async move { create(&c, &dir, &["cat"]).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let upgrade = tokio::time::timeout(
        Duration::from_secs(40),
        c.call("upgrade", json!({"exe": BIN})),
    )
    .await
    .expect("the upgrade never gave up");
    assert!(upgrade.is_err(), "{upgrade:?}");
    let pty = tokio::time::timeout(Duration::from_secs(10), create(&c, sb.dir(), &["cat"]))
        .await
        .expect("no new terminal after a failed upgrade");
    echoes(&c, sb.dir(), &pty, "still-serving").await;
    stuck.abort();
}

// Review N3: a removed socket never came back while hostd ran: its own link kept the keeper from looking.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_removed_while_hostd_runs_comes_back() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    cats(&c, sb.dir(), 2).await;
    wait_for("the keeper to hold them", || held(sb.dir()) == 2).await;
    let keeper = keeper_pid(sb.dir()).unwrap();
    // Time for hostd's link to be there.
    tokio::time::sleep(Duration::from_secs(1)).await;
    std::fs::remove_file(atlas_host::keeper::socket(sb.dir())).unwrap();
    wait_for("it to listen again", || {
        atlas_host::keeper::Keeper::at(sb.dir())
            .hello()
            .is_ok_and(|h| h.pid == keeper && h.held == 2)
    })
    .await;
}

// Review N4: after a reboot keeper.lock still names a pid, which may be anybody's by now.
#[test]
fn an_uninstall_never_kills_whoever_has_an_old_keepers_pid() {
    let sb = Sandbox::new();
    let mut other = Command::new("sleep").arg("30").spawn().unwrap();
    std::fs::write(sb.dir().join("keeper.lock"), other.id().to_string()).unwrap();
    atlas_host::keeper::end(sb.dir());
    std::thread::sleep(Duration::from_millis(200));
    let ran_on = other.try_wait().unwrap().is_none();
    let _ = other.kill();
    let _ = other.wait();
    assert!(ran_on, "an unrelated process was killed");
}

// Review N5: `top` is setuid root, its start time unreadable: closing its terminal did nothing and said OK.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn closing_a_setuid_program_ends_it() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let pty = create(&c, sb.dir(), &["/usr/bin/top"]).await;
    let pid = sb.keep(entry(&list(&c).await, &pty)["pid"].as_u64().unwrap());
    tokio::time::sleep(Duration::from_millis(500)).await;
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    wait_for("top to end", || !alive(pid)).await;
}

// Review N6: closed while another was still being taken back, a terminal returned as an ended ghost.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_closed_during_a_slow_take_back_stays_closed() {
    let sb = Sandbox::new();
    sb.keeper(&[("ATLAS_TEST_KEEPER_TAKE_MS", "1500")]).await;
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 6).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    let closed = list(&c2)
        .await
        .iter()
        .find(|p| p["exited"].is_null())
        .and_then(|p| p["pty"].as_str().map(str::to_string))
        .expect("one is back");
    c2.call("pty_kill", json!({"pty": closed})).await.unwrap();
    for _ in 0..600 {
        if sb.check()["keeper"]["missing"] == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    let l = list(&c2).await;
    assert!(!l.iter().any(|p| p["pty"] == closed.as_str()), "{l:?}");
    assert_eq!(l.len(), ptys.len() - 1, "{l:?}");
}

// Review, P3: the keeper died with terminals still to take back, and their scrollback stayed hidden.
#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_that_dies_with_terminals_missing_leaves_their_scrollback_shown() {
    let sb = Sandbox::new();
    sb.keeper(&[("ATLAS_TEST_KEEPER_TAKE_MS", "2500")]).await;
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 3).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    assert!(sb.check()["keeper"]["missing"].as_u64().unwrap() > 0);
    kill9(keeper_pid(sb.dir()).unwrap());
    for _ in 0..400 {
        let l = list(&c2).await;
        if ptys
            .iter()
            .all(|x| l.iter().any(|p| p["pty"] == x.as_str()))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("hidden: {:?}", list(&c2).await);
}

// Review, P3: a keeper that was slow to hear of a close held that terminal until hostd restarted.
#[tokio::test(flavor = "multi_thread")]
async fn a_close_the_keeper_missed_is_told_again() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    wait_for("the keeper to hold them", || held(sb.dir()) == 2).await;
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
    let kill = |i: usize| c.call("pty_kill", json!({"pty": ptys[i]}));
    // The second reaches the keeper just after the first gave up on it, when hostd does not even ask.
    let (a, b) = tokio::join!(kill(0), async {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        kill(1).await
    });
    send("-CONT");
    a.unwrap();
    b.unwrap();
    wait_for("the keeper to let go of both", || held(sb.dir()) == 0).await;
}

// Review, P3: a clean stop during a scrollback rewrite lost the newest output.
#[tokio::test(flavor = "multi_thread")]
async fn a_clean_stop_keeps_the_output_that_arrived_during_a_rewrite() {
    let sb = Sandbox::new();
    let mut d = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_REWRITE_MS", "1500:1")]);
    let c = connect_when_up(sb.dir()).await;
    let script = "head -c 5000000 /dev/zero | tr '\\0' x; echo; echo TAIL-$((6*7)); exec cat";
    let pty = create(&c, sb.dir(), &["sh", "-c", script]).await;
    for _ in 0..600 {
        let text = c
            .call("pty_read", json!({"pty": pty, "lines": 3}))
            .await
            .unwrap();
        if text["text"].as_str().unwrap().contains("TAIL-42") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(hostd_cmd(sb.dir(), &["--stop"]).status.success());
    d.0.wait().unwrap();
    assert!(scrollback(sb.dir(), &pty).contains("TAIL-42"));
}

// An engine in pipes that no hostd came back for ran on for good. A terminal waits for as long as it takes.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_pipes_nobody_came_back_for_is_ended() {
    let sb = Sandbox::new();
    sb.keeper(&[("ATLAS_TEST_KEEPER_ORPHAN_SECS", "1")]).await;
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    let env: Vec<_> = std::env::vars_os().collect();
    let argv = ["sh", "-c", "sleep 60 & echo $! > child; wait"].map(String::from);
    let start = |id, pipes| {
        let spawn = atlas_host::keeper::Spawn {
            id,
            argv: &argv,
            cwd: sb.dir().to_str().unwrap(),
            env: &env,
            cols: 80,
            rows: 24,
            umask: 0o022,
            pipes,
        };
        let started = k.spawn(&spawn).unwrap();
        sb.keep(started.pid.into())
    };
    let terminal = start("terminal", false);
    let engine = start("engine", true);
    wait_for("its child", || sb.dir().join("child").exists()).await;
    // Nothing connects while it waits.
    for _ in 0..300 {
        if !alive(engine) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!alive(engine), "the engine runs on");
    assert!(alive(terminal), "a terminal was ended");
    assert_eq!(held(sb.dir()), 1);
}

// The same for a live upgrade: the old hostd left with the newest output still to be written.
#[tokio::test(flavor = "multi_thread")]
async fn a_live_upgrade_keeps_the_output_that_arrived_during_a_rewrite() {
    let sb = Sandbox::new();
    let d = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_REWRITE_MS", "2900:1")]);
    let c = connect_when_up(sb.dir()).await;
    let old = d.0.id().into();
    let script = "head -c 5000000 /dev/zero | tr '\\0' x; echo; echo TAIL-$((6*7)); exec cat";
    let pty = create(&c, sb.dir(), &["sh", "-c", script]).await;
    let read = |c: HostClient, pty: String| async move {
        let text = c.call("pty_read", json!({"pty": pty, "lines": 3})).await;
        text.unwrap()["text"].as_str().unwrap().to_string()
    };
    for _ in 0..600 {
        if read(c.clone(), pty.clone()).await.contains("TAIL-42") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c2 = connect_retry(sb.dir(), old).await;
    let new = c2.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    let _new = Pid::of(new, sb.dir());
    let text = read(c2, pty).await;
    assert!(text.contains("TAIL-42"), "{text}");
}

// CI, Linux: the first sweep was still reading the machine when the terminal was made and the keeper killed. It knew
// nothing of the terminal, the new keeper did not hold it yet, and it ended a running program.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_sweep_never_ends_a_terminal_the_new_keeper_does_not_hold_yet() {
    let sb = Sandbox::new();
    let _d = sb.run(
        &["hostd"],
        &[
            ("ATLAS_TEST_KEEPER_SWEEP_MS", "4000:1"),
            ("ATLAS_TEST_KEEPER_PARK_MS", "8000:1"),
        ],
    );
    let c = connect_when_up(sb.dir()).await;
    let pty = create(&c, sb.dir(), &["cat"]).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await[0];
    wait_for("the keeper to hold it", || held(sb.dir()) == 1).await;
    kill9(keeper_pid(sb.dir()).unwrap());
    // Past the sweep and its grace.
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(alive(pid), "the sweep ended a running terminal");
    echoes(&c, sb.dir(), &pty, "still-here").await;
}
