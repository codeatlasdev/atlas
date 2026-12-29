//! The incremental reader and what `agent_sessions` answers over it (#1567).

#[cfg(unix)]
#[path = "reader_fault_tests.rs"]
mod faults;
#[cfg(target_os = "macos")]
#[path = "reader_measure_tests.rs"]
mod measure;

use std::io::Write;
use std::path::Path;

use serde_json::json;

use super::reader::{Budget, Readers, Stat};

fn said(text: &str) -> String {
    json!({"type": "message", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
        .to_string()
        + "\n"
}

fn append(path: &Path, text: &str) {
    std::fs::File::options()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

/// The texts of the conversation and the bytes the reader has read so far.
fn texts(readers: &Readers, path: &Path) -> (Vec<String>, u64) {
    let stat = Stat::of(&std::fs::metadata(path).unwrap());
    let (entry, reading) = readers
        .refresh(path, stat, true, &mut Budget::all(), true)
        .unwrap();
    assert!(!reading);
    let e = entry.lock();
    let t = e.timeline.as_ref().unwrap();
    let texts = t
        .since(0)
        .1
        .map(|i| i["text"].as_str().unwrap_or_default().to_string())
        .collect();
    (texts, e.read)
}

#[test]
fn only_what_was_appended_is_read_and_nothing_when_nothing_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("s.jsonl");
    std::fs::write(&file, said("one")).unwrap();
    let readers = Readers::default();
    let (_, first) = texts(&readers, &file);
    assert_eq!(first, said("one").len() as u64);
    assert_eq!(texts(&readers, &file).1, first, "nothing new reads 0 bytes");
    append(&file, &said("two"));
    let (got, read) = texts(&readers, &file);
    assert_eq!(got, ["one", "two"]);
    assert_eq!(read - first, said("two").len() as u64);
}

#[test]
fn a_line_cut_in_the_middle_is_read_once_when_it_is_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("s.jsonl");
    let line = said("whole");
    std::fs::write(&file, said("one") + &line[..20]).unwrap();
    let readers = Readers::default();
    assert_eq!(texts(&readers, &file).0, ["one"]);
    append(&file, &line[20..]);
    assert_eq!(texts(&readers, &file).0, ["one", "whole"]);
}

#[test]
fn a_truncated_a_replaced_and_a_rewritten_file_are_read_from_the_start() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("s.jsonl");
    std::fs::write(&file, said("one") + &said("two")).unwrap();
    let readers = Readers::default();
    texts(&readers, &file);
    std::fs::write(&file, said("cut")).unwrap();
    assert_eq!(texts(&readers, &file).0, ["cut"], "shorter");
    let next = tmp.path().join("next");
    std::fs::write(&next, said("new") + &said("longer than before")).unwrap();
    std::fs::rename(&next, &file).unwrap();
    assert_eq!(
        texts(&readers, &file).0,
        ["new", "longer than before"],
        "renamed over"
    );
    std::fs::write(
        &file,
        said("NEWER") + &said("longer than before") + &said("x"),
    )
    .unwrap();
    assert_eq!(
        texts(&readers, &file).0,
        ["NEWER", "longer than before", "x"],
        "rewritten in place"
    );
}

/// The chat and the terminal hand a session over by counting its items: none may be dropped.
#[test]
fn hand_over_reads_every_item_of_a_session_past_what_a_reader_keeps() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("s.jsonl");
    std::fs::write(
        &file,
        (0..3000)
            .map(|i| said(&format!("n{i}")))
            .collect::<String>(),
    )
    .unwrap();
    let all = super::history::read(&file.to_string_lossy(), usize::MAX).unwrap();
    assert_eq!(all["items"].as_array().unwrap().len(), 3000);
}

/// Through a real hostd (its test helpers are Unix only).
#[cfg(unix)]
mod over_hostd {
    use std::path::PathBuf;

    use serde_json::Value;

    use super::*;
    use crate::agents::serve::REPLY_BYTES;
    use crate::client::HostClient;
    use crate::mobile::tests::{daemon, hook};

    fn call(id: &str) -> String {
        json!({"type": "message", "message": {"role": "assistant", "model": "m",
               "content": [{"type": "toolCall", "id": id, "name": "bash", "intent": "Listing", "arguments": {"command": "ls"}}]}})
            .to_string()
            + "\n"
    }

    fn result(id: &str, output: &str) -> String {
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id,
               "content": [{"type": "text", "text": output}]}})
        .to_string()
            + "\n"
    }

    /// A session of pane `p1` in a hostd of its own.
    async fn session(dir: &Path, text: &str) -> (HostClient, PathBuf) {
        let c = daemon(dir).await;
        let file = dir.join("s.jsonl");
        std::fs::write(&file, text).unwrap();
        hook(
            dir,
            json!({"event": "agent_start", "session_file": file.to_string_lossy(), "cwd": dir.to_string_lossy()}),
        );
        (c, file)
    }

    async fn history(c: &HostClient, args: Value) -> Value {
        let mut all = json!({"pane": "p1"});
        for (k, v) in args.as_object().unwrap() {
            all[k] = v.clone();
        }
        c.call("agent_history", all).await.unwrap()
    }

    /// Every reply of cap `agent_sessions`, as the phone reads it: `testdata/hostd/agent_sessions/`.
    /// `UPDATE_FIXTURES=1` rewrites them.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_wire_shapes_of_agent_sessions_are_the_published_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let title = json!({"type": "title", "title": "Fix the sheet"}).to_string() + "\n";
        let spawn = json!({"type": "message", "message": {"role": "assistant", "content": [
            {"type": "toolCall", "id": "t", "name": "task", "arguments": {"tasks": [{"name": "Scout", "agent": "scout", "task": "Map it"}]}}]}})
        .to_string()
            + "\n";
        let (c, file) = session(tmp.path(), &(title + &said("first") + &spawn + &call("a"))).await;
        std::fs::create_dir(tmp.path().join("s")).unwrap();
        std::fs::write(tmp.path().join("s/Scout.jsonl"), call("s1")).unwrap();
        let mut events = c.events();

        let mut shapes: Vec<(&str, Value)> = Vec::new();
        let first = history(&c, json!({"rev": "", "limit": 50})).await;
        assert_eq!(first["total"], 3);
        assert_eq!(first["start"], 0);
        shapes.push(("history_first", first.clone()));
        let same = history(&c, json!({"rev": first["rev"]})).await;
        assert_eq!(same, json!({"unchanged": true, "rev": first["rev"]}));
        shapes.push(("history_unchanged", same));

        // The result changes item 2, which the client has; a new item follows.
        append(&file, &(result("a", "ok") + &said("done")));
        let pushed = tokio::time::timeout(atlas_core::scaling::HANG, async {
            loop {
                let ev = events.recv().await.unwrap();
                if ev["ev"] == "agent_session" {
                    return (*ev).clone();
                }
            }
        })
        .await
        .expect("no agent_session push");
        assert_eq!(pushed["pane"], "p1");
        shapes.push(("push", pushed));
        let delta = history(&c, json!({"rev": first["rev"]})).await;
        assert_eq!(delta["from"], 2);
        assert_eq!(delta["total"], 4);
        assert_eq!(delta["items"][0]["status"], "ok");
        assert_eq!(delta["items"][1]["text"], "done");
        shapes.push(("history_delta", delta));
        let older = history(&c, json!({"before": 2, "limit": 1})).await;
        assert_eq!(older["start"], 1);
        assert_eq!(older["items"][0]["id"], "t");
        shapes.push(("history_older", older));
        shapes.push(("history_sub", history(&c, json!({"sub": "Scout"})).await));

        let tree = c.call("agent_tree", json!({"pane": "p1"})).await.unwrap();
        let again = c
            .call("agent_tree", json!({"pane": "p1", "rev": tree["rev"]}))
            .await
            .unwrap();
        assert_eq!(again, json!({"unchanged": true, "rev": tree["rev"]}));
        shapes.push(("tree", tree));
        shapes.push(("tree_unchanged", again));

        let all = c.call("agents_overview", json!({})).await.unwrap();
        let a = &all["agents"][0];
        assert_eq!(
            (a["pane"].as_str(), a["title"].as_str()),
            (Some("p1"), Some("Fix the sheet"))
        );
        assert_eq!(a["subs"]["running"], 1, "{all}");
        let same = c
            .call("agents_overview", json!({"rev": all["rev"]}))
            .await
            .unwrap();
        assert_eq!(same, json!({"unchanged": true, "rev": all["rev"]}));
        shapes.push(("overview", all));
        shapes.push(("overview_unchanged", same));

        for (name, args) in [
            ("error_session_missing", json!({"pane": "nobody"})),
            ("error_sub_missing", json!({"pane": "p1", "sub": "Nobody"})),
        ] {
            let e = c.call("agent_history", args).await.unwrap_err();
            let e = e
                .downcast_ref::<atlas_core::progress::Coded>()
                .expect("coded");
            assert_eq!(e.code, "agent.session_missing");
            // The whole reply line, as the phone receives it.
            let line = crate::protocol::reply_failure(1, Err(e.clone().into()));
            shapes.push((name, serde_json::from_str(&line).unwrap()));
        }

        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/hostd/agent_sessions");
        for (name, mut v) in shapes {
            pin(&mut v);
            let path = dir.join(format!("{name}.json"));
            if std::env::var_os("UPDATE_FIXTURES").is_some() {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            let want: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_default())
                    .unwrap_or_else(|_| panic!("{name} missing: UPDATE_FIXTURES=1"));
            assert_eq!(
                want, v,
                "{name} changed: UPDATE_FIXTURES=1, then the phone's test"
            );
        }
        c.call("shutdown", json!({})).await.ok();
    }

    /// Revisions, clocks and temp folders differ from run to run.
    fn pin(v: &mut Value) {
        match v {
            Value::Object(m) => {
                for (k, v) in m.iter_mut() {
                    match k.as_str() {
                        "rev" => *v = json!("rev-1"),
                        "updated_at" | "since_ms" | "at" if v.is_number() => {
                            *v = json!(1_700_000_000_000u64)
                        }
                        "duration_ms" | "active_ms" if v.is_number() => *v = json!(60_000),
                        "project" if v.is_string() => *v = json!("shop"),
                        _ => pin(v),
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(pin),
            _ => {}
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_reply_is_over_512_kib_and_start_says_from_where() {
        let tmp = tempfile::tempdir().unwrap();
        let text: String = (0..800)
            .map(|i| said(&format!("{i} {}", "é\n".repeat(700))))
            .collect();
        let (c, _) = session(tmp.path(), &text).await;
        let v = history(&c, json!({"limit": 1000})).await;
        assert!(
            v.to_string().len() <= REPLY_BYTES,
            "{}",
            v.to_string().len()
        );
        let start = v["start"].as_u64().unwrap();
        assert!(start > 0 && v["truncated"] == true);
        assert_eq!(v["items"].as_array().unwrap().len() as u64, 800 - start);
        // Scrolling back from there reaches the items just before.
        let older = history(&c, json!({"before": start, "limit": 2})).await;
        assert!(
            older["items"][1]["text"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{} ", start - 1))
        );
        // One item larger than a reply is clipped, not dropped.
        let huge = said(&"x".repeat(2 << 20));
        let tmp = tempfile::tempdir().unwrap();
        let (c2, _) = session(tmp.path(), &huge).await;
        let v = history(&c2, json!({})).await;
        assert!(v.to_string().len() <= REPLY_BYTES);
        assert!(v["items"][0]["text"].as_str().unwrap().ends_with('…'));
        c.call("shutdown", json!({})).await.ok();
        c2.call("shutdown", json!({})).await.ok();
    }

    /// Items past what a reader keeps in memory are read again by range.
    #[tokio::test(flavor = "multi_thread")]
    async fn items_older_than_the_ones_kept_are_read_back() {
        let tmp = tempfile::tempdir().unwrap();
        let text: String = (0..3000).map(|i| said(&format!("n{i}"))).collect();
        let (c, _) = session(tmp.path(), &text).await;
        let v = history(&c, json!({"before": 250, "limit": 3})).await;
        let got: Vec<&str> = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["text"].as_str().unwrap())
            .collect();
        assert_eq!(got, ["n247", "n248", "n249"]);
        assert_eq!(
            (v["start"].as_u64(), v["total"].as_u64()),
            (Some(247), Some(3000))
        );
        c.call("shutdown", json!({})).await.ok();
    }
}
