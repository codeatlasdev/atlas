//! `memory.md` stays bounded (#1066): its size is on `crewmate_list`, the owner can move the oldest sections to
//! `memory.archive.md`, and a task that starts on a memory past the cap finds it moved down. Incident: files of 334, 103,
//! 93, 82 and 56 KB where the docs promise 64 KiB. Real hostd; the text of the archive is checked against the text of
//! the memory it came from.

use std::path::Path;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state,
};
use crate::HostClient;
use crate::crew::memory::{CAP_BYTES, TARGET_BYTES};
use crate::crew::store::CrewStore;

/// `n` sections of about `body` bytes: what an agent appends round after round.
fn rounds(n: usize, body: usize) -> String {
    (0..n)
        .map(|i| {
            format!(
                "## round {i}\n{}\n",
                "- noted something about this work\n".repeat(body / 34)
            )
        })
        .collect()
}

async fn listed(client: &HostClient, id: &str) -> Value {
    client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()
        .clone()
}

async fn audit(client: &HostClient, id: &str, kind: &str) -> Vec<Value> {
    client
        .call(
            "crewmate_audit",
            json!({"id": id, "limit": 200, "kind": kind}),
        )
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

/// The archive's text without the line hostd puts before each batch.
fn without_markers(archive: &str) -> String {
    archive
        .lines()
        .filter(|l| !l.starts_with("<!-- archived "))
        .map(|l| format!("{l}\n"))
        .collect::<String>()
        .trim_start_matches('\n')
        .to_string()
}

/// Fails naming each section of `original` that is in none of `parts` (memory.md and the archive after a move).
fn assert_no_section_lost(original: &str, parts: &[&str]) {
    let all = parts.concat();
    let lost: Vec<&str> = original
        .lines()
        .filter(|l| l.starts_with("## ") && !all.contains(&format!("{l}\n")))
        .collect();
    assert!(
        lost.is_empty(),
        "text lost: {lost:?} is in neither memory.md nor the archive"
    );
}

fn put(dir: &Path, id: &str, text: &str) {
    std::fs::write(CrewStore::new(dir).memory_path(id), text).unwrap();
}

// The size is on the crewmate, with the cap, and says when it is over; `crewmate_memory` carries the same next to the text.
#[tokio::test(flavor = "multi_thread")]
async fn the_size_of_the_memory_is_listed_and_warns_above_the_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Big").await;
    put(&dir, &id, "- small\n");
    let m = listed(&client, &id).await["memory"].clone();
    assert_eq!(
        m,
        json!({"bytes": 8, "cap": CAP_BYTES, "over": false, "archive_bytes": 0})
    );

    let big = rounds(10, 12_000);
    put(&dir, &id, &big);
    let m = listed(&client, &id).await["memory"].clone();
    assert_eq!(
        (m["bytes"].as_u64(), m["over"].as_bool()),
        (Some(big.len() as u64), Some(true)),
        "{m}"
    );
    let read = client
        .call("crewmate_memory", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(read["memory"], m);
    assert_eq!(read["text"], big.as_str());
    client.call("shutdown", json!({})).await.ok();
}

// On demand: the oldest sections go to the archive verbatim, the memory lands under the target, the newest section stays,
// both are on record, and the owner can read what moved.
#[tokio::test(flavor = "multi_thread")]
async fn archiving_moves_the_oldest_sections_and_loses_no_text() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Log").await;
    let original = rounds(12, 9_000);
    put(&dir, &id, &original);
    assert!(original.len() > CAP_BYTES);

    let r = client
        .call("crewmate_memory_archive", json!({"id": id}))
        .await
        .unwrap();
    let kept = std::fs::read_to_string(CrewStore::new(&dir).memory_path(&id)).unwrap();
    assert!(kept.len() <= TARGET_BYTES, "{}", kept.len());
    assert!(kept.contains("## round 11\n"), "the newest section stays");
    assert!(!kept.contains("## round 0\n"));
    assert_eq!(r["kept_bytes"], kept.len());

    let archive = client
        .call("crewmate_memory", json!({"id": id, "archive": true}))
        .await
        .unwrap();
    let moved = without_markers(archive["text"].as_str().unwrap());
    assert_no_section_lost(&original, &[&kept, &moved]);
    assert_eq!(
        format!("{moved}{kept}"),
        original,
        "text was lost or reordered"
    );
    assert_eq!(r["moved_bytes"], moved.len());
    let on_disk = std::fs::read_to_string(CrewStore::new(&dir).memory_archive_path(&id)).unwrap();
    assert_eq!(archive["text"], on_disk.as_str());

    let m = listed(&client, &id).await["memory"].clone();
    assert_eq!(
        (m["over"].as_bool(), m["archive_bytes"].as_u64()),
        (Some(false), Some(on_disk.len() as u64))
    );
    let lines = audit(&client, &id, "memory_archived").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        (
            lines[0]["trigger"].as_str(),
            lines[0]["moved_bytes"].as_u64(),
            lines[0]["actor"]["id"].as_str()
        ),
        (Some("owner"), Some(moved.len() as u64), Some("owner"))
    );
    // The move changed the file by hostd's hand: the digest is the new one, so no task is blamed for it later.
    let changed = audit(&client, &id, "memory_changed").await;
    assert_eq!(changed[0]["bytes"], kept.len(), "{changed:?}");

    // Nothing left to move: said, and the files stay.
    let again = client
        .call("crewmate_memory_archive", json!({"id": id}))
        .await;
    assert!(again.is_err());
    assert_eq!(
        std::fs::read_to_string(CrewStore::new(&dir).memory_path(&id)).unwrap(),
        kept
    );
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance of the issue: a task that starts on a memory over the cap reads a file within it. The fake agent measures
// `memory.md` at its start; the move is audited as hostd's own, and the agent is not blamed for it afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_starting_on_a_memory_over_the_cap_finds_it_moved_down() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Auto").await;
    let original = rounds(14, 9_000);
    put(&dir, &id, &original);
    let mem = CrewStore::new(&dir).memory_path(&id);
    let seen = tmp.path().join("seen");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script_after(&format!(
            "wc -c < '{}' > '{}'",
            mem.display(),
            seen.display()
        )),
    ));
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let bytes: usize = std::fs::read_to_string(&seen)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        bytes <= CAP_BYTES,
        "the agent started on {bytes} bytes of memory"
    );

    let lines = audit(&client, &id, "memory_archived").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        (lines[0]["trigger"].as_str(), lines[0]["task_id"].as_str()),
        (Some("auto"), Some(task.as_str()))
    );
    let blamed: Vec<_> = audit(&client, &id, "memory_changed")
        .await
        .into_iter()
        .filter(|l| l["actor"]["kind"] == "agent")
        .collect();
    assert!(
        blamed.is_empty(),
        "the agent was blamed for hostd's move: {blamed:?}"
    );
    let moved = without_markers(
        &std::fs::read_to_string(CrewStore::new(&dir).memory_archive_path(&id)).unwrap(),
    );
    let kept = std::fs::read_to_string(&mem).unwrap();
    assert_no_section_lost(&original, &[&kept, &moved]);
    assert_eq!(format!("{moved}{kept}"), original);

    // A memory within the cap is left alone at the next start.
    let before = std::fs::read_to_string(&mem).unwrap();
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "again", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(std::fs::read_to_string(&mem).unwrap(), before);
    assert_eq!(audit(&client, &id, "memory_archived").await.len(), 1);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// While a task of the crewmate runs its agent may be appending: a move now would rewrite the file under it, so it is
// refused, coded, and nothing changes.
#[tokio::test(flavor = "multi_thread")]
async fn archiving_is_refused_while_a_task_of_the_crewmate_runs() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = tmp.path().join("hang");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &format!(
            "while [ -e '{}' ]; do sleep 0.05; done\nexit 0",
            hang.display()
        ),
    ));
    std::fs::write(&hang, "").unwrap();
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Busy").await;
    let original = rounds(12, 9_000);
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "hold", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    put(&dir, &id, &original);

    let err = client
        .call("crewmate_memory_archive", json!({"id": id}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("running"), "{err}");
    assert_eq!(
        std::fs::read_to_string(CrewStore::new(&dir).memory_path(&id)).unwrap(),
        original
    );
    assert!(!CrewStore::new(&dir).memory_archive_path(&id).exists());
    std::fs::remove_file(&hang).unwrap();
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The agent's own prompt never names the archive, and tells it to keep the memory in headed sections.
#[tokio::test(flavor = "multi_thread")]
async fn the_task_prompt_asks_for_sections_and_never_names_the_archive() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let seen = tmp.path().join("prompt");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done("ok")
            .script_after(&format!("printf '%s' \"$*\" > '{}'", seen.display())),
    ));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Prompt").await;
    put(&dir, &id, &rounds(14, 9_000));
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let prompt = std::fs::read_to_string(&seen).unwrap();
    assert!(prompt.contains("memory.md"), "{prompt}");
    assert!(prompt.contains("64 KiB"), "{prompt}");
    assert!(
        !prompt.contains("archive"),
        "the prompt names the archive: {prompt}"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// An agent appends while hostd moves: between hostd's read and its rewrite. Rewriting from the stale read would drop that
// line for good, so the move is cancelled, the archive is cut back, and both files are as they were plus the line.
#[tokio::test(flavor = "multi_thread")]
async fn an_append_that_lands_during_the_move_is_never_lost() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Racer").await;
    let original = rounds(12, 9_000);
    put(&dir, &id, &original);
    let mem = CrewStore::new(&dir).memory_path(&id);
    let appended = "## round 12\nLATE-LINE-FROM-THE-AGENT\n";
    let (m, late) = (mem.clone(), appended.to_string());
    crate::crew::memory::TEST_AFTER_ARCHIVE.set(Some(std::sync::Arc::new(move || {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&m)
            .unwrap()
            .write_all(late.as_bytes())
            .unwrap();
    })));

    let reply = client
        .call("crewmate_memory_archive", json!({"id": id}))
        .await;
    crate::crew::memory::TEST_AFTER_ARCHIVE.set(None);
    let now = std::fs::read_to_string(&mem).unwrap();
    assert!(
        now.contains("LATE-LINE-FROM-THE-AGENT"),
        "text lost: the agent's line LATE-LINE-FROM-THE-AGENT is gone from memory.md ({} bytes left)",
        now.len()
    );
    assert!(
        reply.is_err(),
        "the move went on over a changed memory: {reply:?}"
    );
    assert_eq!(now, format!("{original}{appended}"));
    assert_eq!(
        CrewStore::new(&dir).memory_archive_len(&id),
        0,
        "a cancelled move left text in the archive"
    );
    client.call("shutdown", json!({})).await.ok();
}
