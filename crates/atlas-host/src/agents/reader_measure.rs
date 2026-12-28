//! Cost of reading a big session through the real hostd (#1567). Ignored: it writes hundreds of MB.
//! `cargo test -p atlas-host measure_big_session -- --ignored --nocapture`, sizes by
//! `MEASURE_MAIN_MB`, `MEASURE_SUBS`, `MEASURE_SUB_KB`.

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

/// `n` turns of a transcript (a thought, a tool call, its intent and a 4 KB result) up to `bytes`.
fn transcript(path: &Path, bytes: usize) {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let output = "line of output\n".repeat(280);
    let (mut written, mut n) = (0, 0);
    while written < bytes {
        let id = format!("c{n}");
        for line in [
            json!({"type": "message", "timestamp": "2026-10-25T10:00:00.000Z", "message": {"role": "assistant",
                   "model": "m", "stopReason": "toolUse", "usage": {"totalTokens": 100, "cost": {"total": 0.001}},
                   "content": [{"type": "text", "text": format!("step {n}")},
                               {"type": "toolCall", "id": id, "name": "bash", "arguments": {"command": "ls"}}]}}),
            json!({"type": "custom", "customType": "tool_execution_start", "data": {"toolCallId": id, "intent": "Listing"}}),
            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id,
                   "content": [{"type": "text", "text": output}]}}),
        ] {
            let line = line.to_string();
            written += line.len() + 1;
            writeln!(out, "{line}").unwrap();
        }
        n += 1;
    }
}

/// `(now, peak)` physical footprint of this process in MB (hostd runs in it).
fn footprint() -> (f64, f64) {
    let out = std::process::Command::new("/usr/bin/footprint")
        .arg(std::process::id().to_string())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let read = |key: &str| {
        let line = text.lines().find(|l| l.trim().starts_with(key)).unwrap();
        let mut words = line.split(':').nth(1).unwrap().split_whitespace();
        let n: f64 = words.next().unwrap().parse().unwrap();
        match words.next().unwrap() {
            "KB" => n / 1024.0,
            "GB" => n * 1024.0,
            _ => n,
        }
    };
    (read("phys_footprint:"), read("phys_footprint_peak:"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes hundreds of MB; a measurement, not a check"]
async fn measure_big_session() {
    let env = |k: &str, d: usize| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (main_mb, subs, sub_kb) = (
        env("MEASURE_MAIN_MB", 300),
        env("MEASURE_SUBS", 500),
        env("MEASURE_SUB_KB", 100),
    );
    let tmp = tempfile::tempdir().unwrap();
    let c = crate::mobile::tests::daemon(tmp.path()).await;
    let file = tmp.path().join("s.jsonl");
    transcript(&file, main_mb << 20);
    let dir = tmp.path().join("s");
    std::fs::create_dir(&dir).unwrap();
    for i in 0..subs {
        transcript(&dir.join(format!("Sub{i}.jsonl")), sub_kb << 10);
        std::fs::write(dir.join(format!("Sub{i}.md")), "done").unwrap();
    }
    crate::mobile::tests::hook(
        tmp.path(),
        json!({"event": "agent_start", "session_file": file.to_string_lossy()}),
    );
    let before = footprint();
    println!(
        "main {main_mb} MB, {subs} subagents of {sub_kb} KB; footprint before {:.0} MB",
        before.0
    );
    let mut revs: [Value; 2] = [json!(""), json!("")];
    for round in 0..3 {
        for (i, cmd) in ["agent_history", "agent_tree"].into_iter().enumerate() {
            let t = Instant::now();
            let args = json!({"pane": "p1", "rev": revs[i]});
            let v = c.call(cmd, args).await.unwrap();
            println!(
                "{round} {cmd}: {:?}, {} bytes, reading={}, unchanged={}",
                t.elapsed(),
                v.to_string().len(),
                v["reading"],
                v["unchanged"]
            );
            revs[i] = v["rev"].clone();
        }
    }
    // Wait until the whole session is read.
    let t = Instant::now();
    while c.call("agent_tree", json!({"pane": "p1"})).await.unwrap()["reading"] == true
        || c.call("agent_history", json!({"pane": "p1", "limit": 1}))
            .await
            .unwrap()["reading"]
            == true
    {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    println!("all read after {:?} more", t.elapsed());
    let mut idle = Vec::new();
    let h = c
        .call("agent_history", json!({"pane": "p1", "rev": ""}))
        .await
        .unwrap();
    let tr = c
        .call("agent_tree", json!({"pane": "p1", "rev": ""}))
        .await
        .unwrap();
    println!(
        "settled: history {} bytes, tree {} bytes",
        h.to_string().len(),
        tr.to_string().len()
    );
    for _ in 0..20 {
        for (cmd, rev) in [("agent_history", &h["rev"]), ("agent_tree", &tr["rev"])] {
            let t = Instant::now();
            let v = c
                .call(cmd, json!({"pane": "p1", "rev": rev}))
                .await
                .unwrap();
            idle.push((t.elapsed(), v.to_string().len(), cmd));
        }
    }
    idle.sort();
    for cmd in ["agent_history", "agent_tree"] {
        let of: Vec<_> = idle.iter().filter(|i| i.2 == cmd).collect();
        println!(
            "nothing new, {cmd}: median {:?}, max {:?}, {} bytes",
            of[of.len() / 2].0,
            of[of.len() - 1].0,
            of[0].1
        );
    }
    let after = footprint();
    println!(
        "footprint after {:.0} MB (peak {:.0} MB), grew {:.0} MB",
        after.0,
        after.1,
        after.0 - before.0
    );
    c.call("shutdown", json!({})).await.ok();
}
