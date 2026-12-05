//! File triggers through a real hostd (#678): an edited glob or prompt and a disable must take
//! effect within one rescan, not at the next hostd restart. Unix only: the shared fixture's fake
//! agent is a `/bin/sh` script. The delete case is covered by the rescan-decision unit tests in
//! `triggers/file_watch.rs` (a deleted crewmate's key leaves the desired set, so its watcher stops).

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

/// Touch `name` until the trigger has fired `n` tasks; also returns how many writes it made. A
/// watcher (re)starts on a rescan and never sees a change made before it was watching, so the touch
/// repeats; only the hang detector bounds it.
async fn touch_until_fired(
    client: &HostClient,
    id: &str,
    watched: &Path,
    name: &str,
    n: usize,
) -> (Vec<Value>, usize) {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    let mut writes = 0;
    loop {
        touch(watched, name);
        writes += 1;
        let inner = std::time::Instant::now() + Duration::from_millis(600);
        while std::time::Instant::now() < inner {
            let ts = fired(client, id).await;
            if ts.len() >= n {
                return (ts, writes);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "expected {n} tasks of f1 after repeated touches of {name}"
        );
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

    set_file(&client, &id, &path, Some("*.md"), "md: {{event}}", true).await;
    let (ts, _) = touch_until_fired(&client, &id, &watched, "a.md", 1).await;
    assert!(
        ts[0]["prompt"].as_str().unwrap().starts_with("md: "),
        "{:?}",
        ts[0]
    );

    // Same trigger id, new glob and prompt.
    set_file(&client, &id, &path, Some("*.txt"), "txt: {{event}}", true).await;
    let (ts, b_writes) = touch_until_fired(&client, &id, &watched, "b.txt", 2).await;
    let second = ts
        .iter()
        .find(|t| t["prompt"].as_str().unwrap().starts_with("txt: "))
        .expect("the new glob must fire after the edit");
    assert!(
        second["prompt"].as_str().unwrap().contains("b.txt"),
        "{:?}",
        second
    );

    // The new watcher fired, so the rescan that aborted the old one already ran: the old pattern
    // must stay dead across a window of several rescans. `touch_until_fired` writes `b.txt` again
    // every 600 ms (longer than the 200 ms debounce) until the new watcher fires, so a write the new
    // watcher reports late is a real change and a legitimate `b.txt` task: the number of `b.txt`
    // tasks is not this test's subject (it can only be bounded by the writes, which says nothing
    // about which write fired). Every fire after the edit carries the stored prompt (`txt: `,
    // re-read when it fires), so a fire of the old watcher shows up as a `txt: ` task naming `c.md`
    // (or `a.md`): each one must name `b.txt`.
    touch(&watched, "c.md");
    quiet(1).await;
    let after_edit: Vec<String> = fired(&client, &id)
        .await
        .iter()
        .filter_map(|t| t["prompt"].as_str())
        .filter(|p| p.starts_with("txt: "))
        .map(str::to_string)
        .collect();
    assert!(
        !after_edit.is_empty()
            && after_edit.len() <= b_writes
            && after_edit.iter().all(|p| p.contains("b.txt")),
        "after the edit only the new glob may fire, only for b.txt and at most once per write \
         ({b_writes} writes): {after_edit:?}"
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

    set_file(&client, &id, &path, None, "old: {{event}}", true).await;
    touch_until_fired(&client, &id, &watched, "a.txt", 1).await;

    set_file(&client, &id, &path, None, "new: {{event}}", true).await;
    let (ts, _) = touch_until_fired(&client, &id, &watched, "b.txt", 2).await;
    assert!(
        ts.iter()
            .any(|t| t["prompt"].as_str().unwrap().starts_with("new: ")),
        "the edited prompt must reach the next task: {:?}",
        ts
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

    set_file(&client, &id, &path, None, "p: {{event}}", true).await;
    touch_until_fired(&client, &id, &watched, "a.txt", 1).await;

    set_file(&client, &id, &path, None, "p: {{event}}", false).await;
    // Let a rescan land (several periods), then change the file: nothing may fire.
    quiet(1).await;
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
