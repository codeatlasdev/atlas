//! One pane stops getting what its program writes while the others do not (#1573), over a real hostd.

use std::path::Path;

use atlas_host::HostClient;
use serde_json::json;

use super::*;
use crate::test_hostd::{real_hostd, real_hostd_on};

const COLS: u16 = 100;
const ROWS: u16 = 50;

/// A program that redraws its screen ten times a second, like an agent's animation, and shows the keys it got.
async fn animating(c: &HostClient, dir: &Path) -> String {
    let keys = dir.join("keys");
    std::fs::write(&keys, "").unwrap();
    let script = format!(
        "stty raw -echo; exec 3<&0; (cat <&3 >'{keys}') & i=0; while :; do i=$((i+1)); \
         printf '\\033[H\\033[2J'; printf 'frame=%d keys=[%s]\\r\\n' $i \"$(cat '{keys}')\"; \
         head -c 4000 /dev/zero | tr '\\0' .; sleep 0.1; done",
        keys = keys.display()
    );
    let r = c
        .call(
            "pty_create",
            json!({"cwd": dir, "argv": ["sh", "-c", script], "cols": COLS, "rows": ROWS}),
        )
        .await
        .unwrap();
    r["pty"].as_str().unwrap().to_string()
}

fn frame_of(text: &str) -> u64 {
    text.rsplit("frame=")
        .next()
        .and_then(|t| t.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// How long until `ok`, at most `within`.
async fn until(within: Duration, ok: impl Fn() -> bool) -> Option<Duration> {
    let from = Instant::now();
    while !ok() {
        if from.elapsed() > within {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Some(from.elapsed())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_hostd_cut_comes_back_with_the_screen_and_the_keys_typed_meanwhile() {
    let (tmp, c) = real_hostd().await;
    let dir = tmp.path().join("hostd");
    let (one, two) = (tmp.path().join("one"), tmp.path().join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let cut = animating(&c, &one).await;
    let fine = animating(&c, &two).await;
    let stalled = atlas_host::client::attach_raw(&dir, &cut, true)
        .await
        .unwrap();
    let other = Shared::for_test(COLS, ROWS);
    let raw = atlas_host::client::attach_raw(&dir, &fine, true)
        .await
        .unwrap();
    let other_reader = spawn_reader(other.clone(), dir.clone(), fine.clone(), raw);

    // The pane takes nothing for longer than hostd waits; its program goes on and takes what is typed.
    tokio::time::sleep(Duration::from_secs(8)).await;
    let data = "YWJj"; // abc
    c.call("pty_write", json!({"pty": cut, "data": data}))
        .await
        .unwrap();
    let now = frame_of(&c.call("pty_read", json!({"pty": cut})).await.unwrap()["text"].to_string());
    assert!(now > 30, "the program stopped with its view: frame {now}");
    // Waited for, not read once: between a clear and its redraw the screen is empty.
    until(Duration::from_secs(20), || frame_of(&other.vt.text()) > 30)
        .await
        .expect("the other pane stopped too");

    let sh = Shared::for_test(COLS, ROWS);
    let reader = spawn_reader(sh.clone(), dir, cut.clone(), stalled);
    let back = until(Duration::from_secs(20), || {
        let text = sh.vt.text();
        frame_of(&text) > now && text.contains("keys=[abc]")
    })
    .await;
    reader.abort();
    other_reader.abort();
    for pty in [cut, fine] {
        c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    }
    let back = back.expect("the pane stayed dead");
    eprintln!("cut pane back after {} ms", back.as_millis());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_that_is_open_and_brings_nothing_is_opened_again() {
    let (tmp, c) = real_hostd().await;
    let dir = tmp.path().join("hostd");
    let pty = animating(&c, tmp.path()).await;
    // The fault: a stream that stays open and carries nothing (another terminal's, which never prints).
    let silent = c
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["sleep", "60"]}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let raw = atlas_host::client::attach_raw(&dir, &silent, false)
        .await
        .unwrap();
    let sh = Shared::for_test(COLS, ROWS);
    let mut events = c.events();
    c.call("pty_attach", json!({"pty": pty, "output": false}))
        .await
        .unwrap();
    // What `host::serve_client` does with hostd's word.
    let (watched, id) = (sh.clone(), pty.clone());
    let word = tokio::spawn(async move {
        while let Ok(ev) = events.recv().await {
            if ev["ev"] == "pty_activity" && ev["pty"] == id.as_str() {
                watched.activity();
            }
        }
    });
    let reader = spawn_reader(sh.clone(), dir, pty.clone(), raw);
    let back = until(Duration::from_secs(20), || frame_of(&sh.vt.text()) > 0).await;
    reader.abort();
    word.abort();
    for pty in [pty, silent] {
        c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    }
    let back = back.expect("the pane stayed dead");
    eprintln!("unpumped pane back after {} ms", back.as_millis());
}

// Seen in the real app after a crash that took everything: the new shell ran and took the keys, but the view stayed on
// the old screen, and the shell waited 10 s for an answer to what it asks of its terminal.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_kept_through_a_crash_shows_the_new_shell_and_answers_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (left, id) = (tmp.path().join("hostd/hostd/scrollback"), "lost-one");
    std::fs::create_dir_all(&left).unwrap();
    // A shell that asks what terminal it has and says what it heard.
    let shell = tmp.path().join("sh");
    std::fs::write(
        &shell,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[c'\nheard=$(dd bs=1 count=5 2>/dev/null | tr -d '\\033')\n\
         printf 'new shell heard=%s' \"$heard\"\nsleep 60\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    gone.wait().unwrap();
    let (cwd, pid) = (tmp.path().to_str().unwrap(), gone.id());
    let file = |ext: &str, text: String| {
        std::fs::write(left.join(format!("{id}.{ext}")), text).unwrap();
    };
    file("bin", "old screen\x1b[c".into());
    file(
        "json",
        json!({"cwd": cwd, "argv": [shell], "scope": {}, "created_at": 1, "created_ms": 1000, "pid": pid})
            .to_string(),
    );
    file(
        "return",
        json!({"v": 1, "boot": "earlier", "pid": pid, "start": 1, "cwd": cwd, "cols": COLS, "rows": ROWS,
               "title": "t", "shell": [shell], "fg": [], "ended": false})
        .to_string(),
    );
    let (tmp, c) = real_hostd_on(tmp).await;
    let dir = tmp.path().join("hostd");

    let raw = atlas_host::client::attach_raw(&dir, id, true)
        .await
        .unwrap();
    assert!(
        !raw.info["exited"].is_null(),
        "the lost terminal: {}",
        raw.info
    );
    let (writer, mut typed) = tokio::sync::mpsc::unbounded_channel();
    let sh = Arc::new(Shared::with_writer(COLS, ROWS, writer));
    let reader = spawn_reader(sh.clone(), dir, id.into(), raw);
    until(Duration::from_secs(20), || sh.ended.load(Ordering::Relaxed))
        .await
        .expect("the old screen");
    assert!(sh.vt.text().contains("old screen"), "{}", sh.vt.text());
    let writer = c.clone();
    let answers = tokio::spawn(async move {
        while let Some(b) = typed.recv().await {
            use base64::Engine;
            let data = base64::engine::general_purpose::STANDARD.encode(b);
            writer
                .call("pty_write", json!({"pty": id, "data": data}))
                .await
                .unwrap();
        }
    });
    let mut events = c.events();
    c.call("pty_return", json!({"pty": id})).await.unwrap();
    // What `host::serve_client` does with hostd's word.
    tokio::time::timeout(Duration::from_secs(20), async {
        while events.recv().await.unwrap()["ev"] != "pty_returned" {}
    })
    .await
    .expect("hostd says it came back");
    sh.pumped.returned.notify_one();
    let shown = until(Duration::from_secs(20), || {
        sh.vt.text().contains("new shell heard=[?6c")
    })
    .await;
    let text = sh.vt.text();
    reader.abort();
    answers.abort();
    c.call("pty_kill", json!({"pty": id})).await.unwrap();
    shown.unwrap_or_else(|| panic!("the view never showed the new shell: {text}"));
    assert!(!sh.ended.load(Ordering::Relaxed), "it takes keys again");
}
