//! File triggers through a real hostd (#678): an edited glob or prompt and a disable must take
//! effect within one rescan, not at the next hostd restart. Unix only: the shared fixture's fake
//! agent is a `/bin/sh` script. The delete case is covered by the rescan-decision unit tests in
//! `triggers/file_watch.rs` (a deleted crewmate's key leaves the desired set, so its watcher stops).
//! Also (#859): one change starts exactly one task. A test awaits `test_watching` (the watcher is
//! running) before it writes, so a write is never lost to a watcher that has not started, and a
//! count of exactly one task means one change fired once.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin};
use crate::HostClient;

/// Every test here runs the same fast cadence (rescan and debounce 200 ms), so they may overlap;
/// nothing else in this binary watches files.
fn fast_cadence() {
    *crate::crew::triggers::TEST_FILE_RESCAN.lock() = Some(Duration::from_millis(200));
    *crate::crew::triggers::TEST_FILE_DEBOUNCE.lock() = Some(Duration::from_millis(200));
}

async fn set_file(
    client: &HostClient,
    id: &str,
    path: &str,
    glob: Option<&str>,
    prompt: &str,
    enabled: bool,
) {
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "f1", "kind": {"type": "file", "path": path, "glob": glob},
                 "enabled": enabled, "prompt": prompt}
            ]}),
        )
        .await
        .expect("crewmate_triggers_set failed");
}

async fn fired(client: &HostClient, id: &str) -> Vec<Value> {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["trigger_id"] == "f1")
        .cloned()
        .collect()
}

fn touch(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), format!("change {name}")).unwrap();
}

/// `(started, alive)` of the watchers of the trigger `f1` of crewmate `id`.
fn watching(id: &str) -> (u64, u64) {
    crate::crew::triggers::test_watching(&format!("{id}:f1"))
}

/// Poll `cond` every 20 ms until it holds; only the hang detector bounds it.
async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while !cond() {
        assert!(std::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Set the trigger, then wait until the watcher of its new definition is the only one running
/// (an edit restarts it: the old one is aborted by the rescan that starts the new one).
async fn set_and_watch(
    client: &HostClient,
    id: &str,
    path: &str,
    glob: Option<&str>,
    prompt: &str,
) {
    let before = watching(id).0;
    set_file(client, id, path, glob, prompt, true).await;
    until("the new watcher runs alone", || {
        let (started, alive) = watching(id);
        started > before && alive == 1
    })
    .await;
}

/// Wait until the trigger has fired `n` tasks.
async fn wait_tasks(client: &HostClient, id: &str, n: usize) -> Vec<Value> {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        let ts = fired(client, id).await;
        if ts.len() >= n {
            return ts;
        }
        if std::time::Instant::now() >= deadline {
            // A gate that skipped the fire (cooldown, hold, duplicate) names itself in the audit: a failure of this
            // wait is read from it, not guessed.
            let audit = client
                .call("crewmate_audit", json!({"id": id, "limit": 50}))
                .await
                .map(|v| v["entries"].clone());
            panic!(
                "expected {n} tasks of f1, got {}; watchers (started, alive) {:?}; audit {audit:?}",
                ts.len(),
                watching(id)
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Change `name` once, while a watcher runs (see `set_and_watch`), and wait for `n` tasks. There is
/// no retry: a change a running watcher did not turn into a task is a hang, not a second try.
async fn touch_once_until_fired(
    client: &HostClient,
    id: &str,
    watched: &Path,
    name: &str,
    n: usize,
) -> Vec<Value> {
    touch(watched, name);
    wait_tasks(client, id, n).await
}

/// How many tasks name `file`.
fn naming(tasks: &[Value], file: &str) -> usize {
    tasks
        .iter()
        .filter(|t| t["prompt"].as_str().unwrap().contains(file))
        .count()
}

/// Wait until a task names `file`.
async fn wait_naming(client: &HostClient, id: &str, file: &str) {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while naming(&fired(client, id).await, file) == 0 {
        assert!(std::time::Instant::now() < deadline, "{file} never fired");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A quiet window in which nothing may fire: a slow machine only makes it quieter.
async fn quiet(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

// Regression #678: `register_new` kept each `crewmate:trigger` key forever, so an edited glob kept
// the old watcher (old pattern, old prompt) and the new one never started until hostd restarted.
#[tokio::test(flavor = "multi_thread")]
async fn an_edited_glob_stops_the_old_pattern_and_starts_the_new_one() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "FileMate").await;
    let path = watched.display().to_string();

    // The sequence of the failed CI run of #858 (macOS: 3 tasks, 2 expected), one write per file.
    set_and_watch(&client, &id, &path, Some("*.md"), "md: {{event}}").await;
    touch(&watched, "a.md");
    wait_tasks(&client, &id, 1).await;
    quiet(1).await;
    let ts = fired(&client, &id).await;
    assert_eq!(ts.len(), 1, "one write of a.md, one task: {ts:?}");
    assert!(
        ts[0]["prompt"].as_str().unwrap().starts_with("md: ") && naming(&ts, "a.md") == 1,
        "{ts:?}"
    );

    // Same trigger id, new glob and prompt.
    set_and_watch(&client, &id, &path, Some("*.txt"), "txt: {{event}}").await;
    touch(&watched, "b.txt");
    wait_tasks(&client, &id, 2).await;

    // `set_and_watch` returned with the new watcher alone alive, so the old one is gone: the old
    // pattern must stay dead across a window of several rescans, and b.txt must not fire twice.
    touch(&watched, "c.md");
    quiet(1).await;
    let ts = fired(&client, &id).await;
    let md = ts
        .iter()
        .filter(|t| t["prompt"].as_str().unwrap().starts_with("md: "))
        .count();
    let txt = ts
        .iter()
        .filter(|t| t["prompt"].as_str().unwrap().starts_with("txt: "))
        .count();
    assert_eq!(
        (ts.len(), md, txt, naming(&ts, "a.md"), naming(&ts, "b.txt")),
        (2, 1, 1, 1, 1),
        "one md task (a.md) and one txt task (b.txt), none for c.md: {ts:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Same class: the watcher held a cloned `Trigger`, so an edited prompt never reached the task.
#[tokio::test(flavor = "multi_thread")]
async fn an_edited_prompt_reaches_the_next_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "PromptMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "old: {{event}}").await;
    touch_once_until_fired(&client, &id, &watched, "a.txt", 1).await;

    set_and_watch(&client, &id, &path, None, "new: {{event}}").await;
    let ts = touch_once_until_fired(&client, &id, &watched, "b.txt", 2).await;
    assert!(
        ts.iter()
            .any(|t| t["prompt"].as_str().unwrap().starts_with("new: ")),
        "the edited prompt must reach the next task: {:?}",
        ts
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The first task of a crewmate creates its work tree, so what its watcher must keep out (`own`) changed after the
// watcher started. That is not an edit of the trigger: restarting for it aborted the debounce of a change made just
// before and missed one made while it restarted (a save a second after an edit of the trigger started no task, about
// 5 times in 100 runs of `an_edited_prompt_reaches_the_next_task`).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_creates_the_work_tree_does_not_restart_the_watcher() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "TreeMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "p: {{event}}").await;
    let started = watching(&id).0;
    touch_once_until_fired(&client, &id, &watched, "a.txt", 1).await;
    // Several rescans after the task ran (200 ms each): the watcher is the same one.
    quiet(2).await;
    assert_eq!(
        watching(&id),
        (started, 1),
        "the watcher was restarted by the task's own work tree"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A change still in the debounce of the old watcher when the trigger is really edited is the new watcher's to fire: it
// was neither lost with the aborted watcher nor fired by a trigger that no longer exists as it was. The new prompt
// and glob judge it. (A 1.5 s debounce, a 200 ms rescan: the edit lands inside the window.)
#[tokio::test(flavor = "multi_thread")]
async fn a_change_pending_when_the_trigger_is_edited_still_becomes_a_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    *crate::crew::triggers::TEST_FILE_DEBOUNCE.lock() = Some(Duration::from_millis(1500));
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "PendingMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, Some("*.md"), "old: {{event}}").await;
    let before = watching(&id).0;
    touch(&watched, "kept.md");
    // Edited inside the debounce of kept.md: a new prompt and a glob that still matches it, and one that matches a
    // file written only after the edit.
    set_file(
        &client,
        &id,
        &path,
        Some("*.{md,txt}"),
        "new: {{event}}",
        true,
    )
    .await;
    until("the edited watcher runs", || {
        let (started, alive) = watching(&id);
        started > before && alive == 1
    })
    .await;
    let ts = wait_tasks(&client, &id, 1).await;
    assert!(
        ts[0]["prompt"].as_str().unwrap().starts_with("new: ") && naming(&ts, "kept.md") == 1,
        "the pending change is fired once, under the edited trigger: {ts:?}"
    );
    quiet(2).await;
    assert_eq!(
        fired(&client, &id).await.len(),
        1,
        "once, not by both watchers"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A backend that delivers late (a loaded runner) or not at all (the gap between the aborted watcher and the stream
// of the next one, which starts from "now") must not lose a change the owner made before editing the trigger: the
// restarted watcher looks at what changed under the path since the old one was last caught up. Blind: the watcher
// sees nothing of the write.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_backend_never_delivered_before_an_edit_still_becomes_a_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(watched.join("sub")).unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "BlindMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, Some("*.md"), "old: {{event}}").await;
    let before = watching(&id).0;
    crate::crew::triggers::TEST_FILE_BLIND.store(true, std::sync::atomic::Ordering::SeqCst);
    touch(&watched.join("sub"), "lost.md");
    tokio::time::sleep(Duration::from_millis(300)).await;
    crate::crew::triggers::TEST_FILE_BLIND.store(false, std::sync::atomic::Ordering::SeqCst);
    set_file(&client, &id, &path, Some("*.md"), "new: {{event}}", true).await;
    until("the edited watcher runs", || {
        let (started, alive) = watching(&id);
        started > before && alive == 1
    })
    .await;
    let ts = wait_tasks(&client, &id, 1).await;
    assert!(
        ts[0]["prompt"].as_str().unwrap().starts_with("new: ") && naming(&ts, "lost.md") == 1,
        "the change nobody saw is fired once, under the edited trigger: {ts:?}"
    );
    quiet(2).await;
    assert_eq!(fired(&client, &id).await.len(), 1, "once");

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// #1052: under file-system load a macOS stream does not report a write per file: it reports one `rescan: user dropped`
// event that names the watched folder, and no event for the file at all (measured: 6 of 300 writes in a loaded
// folder). The trigger must look for what changed, and fire for the file, not for the folder and not never.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_the_backend_only_reports_as_a_rescan_fires_for_the_file() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "RescanMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "saw: {{event}}").await;
    crate::crew::triggers::TEST_FILE_COALESCE.store(true, std::sync::atomic::Ordering::SeqCst);
    let ts = touch_once_until_fired(&client, &id, &watched, "only.txt", 1).await;
    crate::crew::triggers::TEST_FILE_COALESCE.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(
        naming(&ts, "only.txt") == 1 && !ts[0]["prompt"].as_str().unwrap().ends_with("watched"),
        "the write fires for the file, not for the folder: {ts:?}"
    );
    quiet(1).await;
    assert_eq!(fired(&client, &id).await.len(), 1, "once");

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// What was already fired is not fired again by the restart that an edit causes.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_does_not_fire_a_change_that_already_fired() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "OnceEditMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "one: {{event}}").await;
    touch_once_until_fired(&client, &id, &watched, "done.txt", 1).await;
    // Let the debounce settle and the fire finish, so the old watcher is caught up past the write.
    tokio::time::sleep(Duration::from_millis(600)).await;
    set_and_watch(&client, &id, &path, None, "two: {{event}}").await;
    quiet(2).await;
    let ts = fired(&client, &id).await;
    assert_eq!(
        ts.len(),
        1,
        "the edit replayed a change that had fired: {ts:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Same class: disabling a trigger left its watcher firing until hostd restarted.
#[tokio::test(flavor = "multi_thread")]
async fn a_disabled_trigger_creates_no_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "DisableMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "p: {{event}}").await;
    touch_once_until_fired(&client, &id, &watched, "a.txt", 1).await;

    set_file(&client, &id, &path, None, "p: {{event}}", false).await;
    // The rescan that stops the watcher has run when none is alive; then change the file: nothing may fire.
    until("the watcher stopped", || watching(&id).1 == 0).await;
    touch(&watched, "b.txt");
    quiet(1).await;
    assert_eq!(
        fired(&client, &id).await.len(),
        1,
        "a disabled trigger must not fire"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// #859: one write under a running watcher is exactly one task, however many rescans pass.
#[tokio::test(flavor = "multi_thread")]
async fn one_write_starts_exactly_one_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "OnceMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "once: {{event}}").await;
    touch(&watched, "only.txt");
    wait_tasks(&client, &id, 1).await;
    // Several debounce windows and rescans: nothing more may fire. (The first task creates the
    // crewmate's work tree, which changes what the watcher must ignore, so one rescan restarts the
    // watcher: that restart must not fire the same write again, and never leave two alive.)
    quiet(1).await;
    let ts = fired(&client, &id).await;
    assert_eq!(ts.len(), 1, "one write, one task: {ts:?}");
    assert_eq!(naming(&ts, "only.txt"), 1, "{ts:?}");
    assert_eq!(watching(&id).1, 1, "exactly one watcher alive");

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// #859: writes inside one debounce window are one task.
#[tokio::test(flavor = "multi_thread")]
async fn a_burst_of_writes_in_one_debounce_window_is_one_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    // A window a loaded machine does not outrun while ten small files are written.
    *crate::crew::triggers::TEST_FILE_DEBOUNCE.lock() = Some(Duration::from_millis(800));
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "BurstMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "burst: {{event}}").await;
    for i in 0..10 {
        touch(&watched, &format!("burst{i}.txt"));
    }
    touch(&watched, "burst0.txt");
    wait_tasks(&client, &id, 1).await;
    quiet(2).await;
    let ts = fired(&client, &id).await;
    assert_eq!(ts.len(), 1, "a burst is one task: {ts:?}");
    assert_eq!(naming(&ts, "burst"), 1, "it names one of the files: {ts:?}");

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// #859: a write right around the rescan that restarts a watcher (an edited prompt) is at most one
// task, never one from the old watcher and one from the new. The write sweeps the 200 ms rescan
// period; after each edit the new watcher must still fire exactly once for a later write.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_around_a_watcher_restart_starts_at_most_one_task() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "RaceMate").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "p-start: {{event}}").await;
    for (i, offset_ms) in [0u64, 40, 80, 120, 160, 199].into_iter().enumerate() {
        let before = watching(&id).0;
        set_file(
            &client,
            &id,
            &path,
            None,
            &format!("p{i}: {{{{event}}}}"),
            true,
        )
        .await;
        tokio::time::sleep(Duration::from_millis(offset_ms)).await;
        let race = format!("race{i}.txt");
        touch(&watched, &race);
        until("the edited trigger's watcher runs alone", || {
            let (started, alive) = watching(&id);
            started > before && alive == 1
        })
        .await;
        // The race write has its own debounce window, and it ends with its task. A probe written inside that window is
        // the same burst: one task, naming whichever of the two the backend reported last (macOS reports a write in
        // batches, and a late one of the race write lands after the probe's), so the probe is no proof that the new
        // watcher fires. Written once the race write fired, it is a change of its own.
        wait_naming(&client, &id, &race).await;
        let probe = format!("probe{i}.txt");
        touch(&watched, &probe);
        wait_naming(&client, &id, &probe).await;
        quiet(1).await;
        let ts = fired(&client, &id).await;
        assert!(
            naming(&ts, &race) <= 1,
            "{race} (written {offset_ms} ms after the edit) fired twice: {ts:?}"
        );
        assert_eq!(naming(&ts, &probe), 1, "{probe} must fire once: {ts:?}");
    }

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// #859: `fire` loaded the crewmate, stored the task, then saved the crewmate it loaded: an edit of
// the trigger saved in between was written back over (the old prompt returned, and the next
// rescan restarted the old watcher). The edit lands at offsets across the firing, 40 rounds.
#[tokio::test(flavor = "multi_thread")]
async fn a_firing_never_undoes_a_concurrent_edit_of_the_trigger() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    *crate::crew::triggers::TEST_FILE_DEBOUNCE.lock() = Some(Duration::from_millis(50));
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "EditRace").await;
    let path = watched.display().to_string();

    set_and_watch(&client, &id, &path, None, "p-start: {{event}}").await;
    for round in 0..40u64 {
        touch(&watched, &format!("r{round}.txt"));
        // The debounce is 50 ms: the firing happens around here.
        tokio::time::sleep(Duration::from_millis(40 + round % 25)).await;
        let prompt = format!("p{round}: {{{{event}}}}");
        set_file(&client, &id, &path, None, &prompt, true).await;
        // Several rescans: a reverted edit would be restarted from the old prompt.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let v = client.call("crewmate_list", json!({})).await.unwrap();
        let stored = v["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id.as_str())
            .unwrap()["triggers"][0]["prompt"]
            .clone();
        assert_eq!(
            stored, prompt,
            "round {round}: the edit was undone by a firing"
        );
    }

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The replay of an edit restart must never reach files that were there before the watcher: a new trigger starts at
// "now" (not at the folder's oldest file), and so does a trigger that an edit moved to another folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_trigger_fires_nothing_for_files_that_already_exist() {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let (watched, other) = (tmp.path().join("watched"), tmp.path().join("other"));
    for dir in [&watched, &other] {
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        touch(dir, "old.md");
        touch(&dir.join("sub"), "older.md");
    }
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "NewMate").await;

    set_and_watch(
        &client,
        &id,
        &watched.display().to_string(),
        Some("*.md"),
        "p: {{event}}",
    )
    .await;
    quiet(1).await;
    assert_eq!(
        fired(&client, &id).await.len(),
        0,
        "a new trigger judges only what changes after it"
    );

    // Moved to another folder: its files are another folder's, they never were this trigger's changes.
    set_and_watch(
        &client,
        &id,
        &other.display().to_string(),
        Some("*.md"),
        "p: {{event}}",
    )
    .await;
    quiet(1).await;
    assert_eq!(
        fired(&client, &id).await.len(),
        0,
        "a trigger moved to another folder starts at now too"
    );

    let ts = touch_once_until_fired(&client, &id, &other, "fresh.md", 1).await;
    quiet(1).await;
    let all = fired(&client, &id).await;
    assert!(
        naming(&ts, "fresh.md") == 1 && all.len() == 1,
        "only the new file fires: {all:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A hostd on its own runtime, which a test ends with `shutdown_background` to stop it and everything it started
/// (`daemon` lives on the test runtime and, after a `shutdown`, its watchers still run).
async fn daemon_in_own_runtime(dir: &Path) -> (tokio::runtime::Runtime, HostClient) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let d = dir.to_path_buf();
    rt.spawn(async move {
        let _ = crate::server::serve_with(
            &d,
            crate::server::ServeOpts {
                crew_host: true,
                mobile_loopback: true,
                ..Default::default()
            },
        )
        .await;
    });
    for _ in 0..1200 {
        if let Ok(c) = HostClient::connect_dir(dir, "test").await {
            return (rt, c);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("hostd did not start");
}

// A hostd that was down while files changed starts its watchers at "now": the first start of a watcher is not a
// restart for an edit, so nothing replays.
#[tokio::test(flavor = "multi_thread")]
async fn a_hostd_started_with_the_trigger_in_place_fires_nothing_for_files_written_while_it_was_down()
 {
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let (hostd, watched) = (tmp.path().join("hostd"), tmp.path().join("watched"));
    std::fs::create_dir_all(&watched).unwrap();
    touch(&watched, "old.md");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let (first_hostd, client) = daemon_in_own_runtime(&hostd).await;
    let id = create_crewmate(&client, "RestartMate").await;
    set_and_watch(
        &client,
        &id,
        &watched.display().to_string(),
        Some("*.md"),
        "p: {{event}}",
    )
    .await;
    // The first hostd goes down with its runtime: its watchers are gone, as in a process that ended.
    drop(client);
    first_hostd.shutdown_background();
    until("the first hostd's watchers are gone", || {
        watching(&id).1 == 0
    })
    .await;
    touch(&watched, "while_down.md");
    // A file system backend may still report what changed in the last moments before a stream starts; a hostd that
    // was down was down for longer than that.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let before = watching(&id).0;
    let client = daemon(&hostd).await;
    until("the new hostd watches the folder", || {
        watching(&id).0 > before
    })
    .await;
    quiet(1).await;
    let got = fired(&client, &id).await;
    assert!(
        got.is_empty(),
        "nothing fires for files that were there at the start: {got:?}"
    );

    let ts = touch_once_until_fired(&client, &id, &watched, "fresh.md", 1).await;
    quiet(1).await;
    let all = fired(&client, &id).await;
    assert!(
        naming(&ts, "fresh.md") == 1 && all.len() == 1,
        "only the new file fires: {all:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// The `file_watch_replay_truncated` lines of the crewmate's audit.
async fn truncations(client: &HostClient, id: &str) -> Vec<Value> {
    client
        .call("crewmate_audit", json!({"id": id, "limit": 500}))
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "file_watch_replay_truncated")
        .cloned()
        .collect()
}

// A replay that stops at its cap is not silent: one audit line says which trigger, which path and how many entries
// it read. A replay that reads the whole folder writes none.
#[tokio::test(flavor = "multi_thread")]
async fn a_replay_that_stops_at_its_cap_says_so_in_the_audit() {
    struct Cap;
    impl Drop for Cap {
        fn drop(&mut self) {
            *crate::crew::triggers::TEST_FILE_REPLAY_CAP.lock() = None;
        }
    }
    let _bin_lock = lock_agent_bin().await;
    fast_cadence();
    let tmp = tempfile::tempdir().unwrap();
    let watched = tmp.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    for i in 0..5 {
        touch(&watched, &format!("f{i}.md"));
    }
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "CapMate").await;
    let path = watched.display().to_string();
    set_and_watch(&client, &id, &path, Some("*.md"), "p1: {{event}}").await;

    // The whole folder fits: no line.
    set_and_watch(&client, &id, &path, Some("*.md"), "p2: {{event}}").await;
    assert!(
        truncations(&client, &id).await.is_empty(),
        "a complete replay is not reported"
    );

    let _cap = Cap;
    *crate::crew::triggers::TEST_FILE_REPLAY_CAP.lock() = Some(2);
    set_and_watch(&client, &id, &path, Some("*.md"), "p3: {{event}}").await;
    let lines = truncations(&client, &id).await;
    assert_eq!(
        lines.len(),
        1,
        "one line for the one truncated replay: {lines:?}"
    );
    assert_eq!(
        (
            lines[0]["trigger_id"].as_str(),
            lines[0]["path"].as_str(),
            lines[0]["scanned"].as_u64()
        ),
        (Some("f1"), Some(path.as_str()), Some(2)),
        "{lines:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
