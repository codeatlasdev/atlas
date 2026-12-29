//! Cost of reading a big session through the real hostd (#1567). Ignored: it writes hundreds of MB.
//! `cargo test -p atlas-host --lib measure_big_session -- --ignored --nocapture`, sizes by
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

fn base64_of(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// Footprint of this process in MB (hostd runs in it). On Linux, what is dirtied or swapped: the resident size also
/// counts the pages of the binary.
fn footprint() -> f64 {
    #[cfg(target_os = "linux")]
    let bytes = std::fs::read_to_string("/proc/self/smaps_rollup")
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("Private_Dirty:") || l.starts_with("Swap:"))
        .filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        .sum::<u64>()
        * 1024;
    #[cfg(not(target_os = "linux"))]
    let bytes = atlas_core::sys::mem_footprint(std::process::id()).unwrap();
    bytes as f64 / f64::from(1 << 20)
}

/// The session's transcript, with its subagents beside it.
fn fixture(dir: &Path, main_mb: usize, subs: usize, sub_kb: usize) -> std::path::PathBuf {
    let file = dir.join("s.jsonl");
    transcript(&file, main_mb << 20);
    let under = dir.join("s");
    std::fs::create_dir(&under).unwrap();
    for i in 0..subs {
        transcript(&under.join(format!("Sub{i}.jsonl")), sub_kb << 10);
        std::fs::write(under.join(format!("Sub{i}.md")), "done").unwrap();
    }
    file
}

/// Type one key at a time into `cat` until told to stop; the sorted times to its echo.
async fn echo_times(
    typing: crate::client::HostClient,
    mut events: tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
    pty: String,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
) -> Vec<std::time::Duration> {
    let mut times = Vec::new();
    let mut n = 0u8;
    while stopped.try_recv().is_err() {
        n = (n + 1) % 26;
        let data = base64_of(&[b'a' + n]);
        let t = Instant::now();
        typing
            .call("pty_write", json!({"pty": pty, "data": data}))
            .await
            .unwrap();
        while events.recv().await.unwrap()["ev"] != "pty_output" {}
        times.push(t.elapsed());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    times.sort();
    times
}

/// Two clients polling for `secs`, as two phones with the chat open.
async fn two_clients_poll(c: &crate::client::HostClient, dir: &Path, secs: u64) {
    let second = crate::client::HostClient::connect_dir(dir, "second")
        .await
        .unwrap();
    let start = Instant::now();
    while start.elapsed().as_secs() < secs {
        for c in [c, &second] {
            for cmd in ["agent_history", "agent_tree", "agents_overview"] {
                c.call(cmd, json!({"pane": "p1", "rev": ""})).await.unwrap();
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// Polls of a settled session with its own revision: time and size.
async fn nothing_new(c: &crate::client::HostClient) {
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
        assert!(of[0].1 < 200, "a poll with nothing new is over 200 bytes");
        println!(
            "nothing new, {cmd}: median {:?}, max {:?}, {} bytes",
            of[of.len() / 2].0,
            of[of.len() - 1].0,
            of[0].1
        );
    }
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
    let file = fixture(tmp.path(), main_mb, subs, sub_kb);
    crate::mobile::tests::hook(
        tmp.path(),
        json!({"event": "agent_start", "session_file": file.to_string_lossy()}),
    );
    // A terminal, to time a keystroke's echo while the first read runs.
    let pty = c
        .call("pty_create", json!({"argv": ["cat"], "cwd": tmp.path()}))
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let typing = crate::client::HostClient::connect_dir(tmp.path(), "typing")
        .await
        .unwrap();
    let events = typing.events();
    typing
        .call("pty_attach", json!({"pty": pty, "replay": false}))
        .await
        .unwrap();
    let before = footprint();
    println!("main {main_mb} MB, {subs} subagents of {sub_kb} KB; footprint before {before:.0} MB");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let echo = tokio::spawn(echo_times(typing, events, pty, stopped));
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
    stop.send(()).unwrap();
    let times = echo.await.unwrap();
    println!(
        "echo while reading: {} keys, median {:?}, p99 {:?}",
        times.len(),
        times[times.len() / 2],
        times[times.len() * 99 / 100]
    );
    eprintln!(
        "BUDGET big_session_echo_p99_ms {:.1}",
        times[times.len() * 99 / 100].as_secs_f64() * 1000.0
    );
    assert!(
        times[times.len() * 99 / 100].as_millis() < 50,
        "echo p99 over 50 ms"
    );
    two_clients_poll(&c, tmp.path(), env("MEASURE_POLL_SECS", 60) as u64).await;
    let polled = footprint();
    println!(
        "footprint after polling {polled:.0} MB (grew {:.0})",
        polled - before
    );
    nothing_new(&c).await;
    let after = footprint();
    let grew = after - before;
    println!("footprint after {after:.0} MB, grew {grew:.0} MB");
    eprintln!("BUDGET big_session_growth_mb {:.1}", grew.max(0.0));
    assert!(grew < 50.0, "hostd grew by 50 MB or more");
    c.call("shutdown", json!({})).await.ok();
}

/// `agents_overview` with 40 live agents, one of them a 300 MB session still in its first read.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes hundreds of MB; a measurement, not a check"]
async fn measure_overview() {
    let tmp = tempfile::tempdir().unwrap();
    let c = crate::mobile::tests::daemon(tmp.path()).await;
    let big = fixture(tmp.path(), 300, 500, 200);
    for i in 0..40 {
        let file = if i == 0 {
            big.clone()
        } else {
            let file = tmp.path().join(format!("a{i}.jsonl"));
            transcript(&file, 64 << 10);
            file
        };
        crate::mobile::tests::post_hook(
            tmp.path(),
            "/hook/omp",
            json!({"pane_key": format!("p{i}"), "payload": {"event": "agent_start",
                   "session_file": file.to_string_lossy(), "cwd": tmp.path().to_string_lossy()}}),
        );
    }
    let mut rev = json!("");
    let (mut during, mut after) = (Vec::new(), Vec::new());
    let started = Instant::now();
    while after.len() < 50 {
        let t = Instant::now();
        let v = c
            .call("agents_overview", json!({"rev": rev}))
            .await
            .unwrap();
        let took = (t.elapsed(), v.to_string().len());
        rev = v["rev"].clone();
        // Unchanged replies say nothing of who is being read: ask whole.
        let all = c.call("agents_overview", json!({})).await.unwrap();
        let reading = all["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["reading"] == true);
        if reading {
            during.push((took, all.to_string().len()));
        } else {
            after.push((took, all.to_string().len()));
        }
        assert!(started.elapsed().as_secs() < 120, "never settled");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    println!("first reads done after {:?}", started.elapsed());
    for (name, mut of) in [("while reading", during), ("settled", after)] {
        of.sort();
        let ((median, _), whole) = of[of.len() / 2];
        let ((max, _), _) = of[of.len() - 1];
        let ((_, bytes), _) = of[of.len() / 2];
        println!(
            "overview {name}: {} polls, median {median:?}, max {max:?}, {bytes} bytes (whole {whole})",
            of.len()
        );
    }
    c.call("shutdown", json!({})).await.ok();
}
