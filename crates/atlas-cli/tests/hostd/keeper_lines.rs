//! #1568: what a `kill -9` of hostd may lose of the output, and what it may not.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::common::*;
use crate::keeper::{Sandbox, alive, create, kill9, pids, scrollback};
use std::process::Command;

/// The last bytes of a scrollback, enough to read the number it stopped at.
fn end_of(text: &str) -> String {
    let from = text.len().saturating_sub(16);
    text.get(from..).unwrap_or_default().to_string()
}

/// The numbers printed, one per line, with how many are missing between the first and the last. `cut` is where the
/// file stood when hostd died: the line across it joins the start of one number to the end of another one.
fn missing(text: &str, cut: usize) -> (u64, u64) {
    let (before, after) = text.split_at(cut);
    // What each side holds whole: the last line before the cut may be half a line, and so may the first after it.
    let whole = |part: &str| part.rsplit_once('\n').map_or(0, |x| x.0.len() + 1);
    let after = &after[after.find('\n').map_or(after.len(), |i| i + 1)..];
    let mut last = 0;
    let mut lost = 0;
    for line in before[..whole(before)]
        .lines()
        .chain(after[..whole(after)].lines())
    {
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
    // 100 lines, then 2 ms of rest, until LINES: some 300 KB/s each, so the kill lands in the middle of output. The
    // last 100 wait until hostd is dead: what it had read and not written is lost, and a program that had finished
    // could have lost its last line that way.
    let go = sb.dir().join("go");
    let script = format!(
        "$|=1; for (1..{LINES}) {{ if ($_ == {LINES} - 99) {{ select(undef,undef,undef,0.01) until -e '{}' }} \
         print \"$_\\n\"; select(undef,undef,undef,0.002) unless $_ % 100 }} sleep 600",
        go.display()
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
    std::fs::write(&go, "").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        before.iter().all(|&p| alive(p)),
        "a program died with hostd"
    );

    // Where each file stood when hostd died.
    let at_kill: Vec<(usize, String)> = ptys
        .iter()
        .map(|p| {
            let text = scrollback(sb.dir(), p);
            (text.len(), end_of(&text))
        })
        .collect();
    // The same start with nothing to take back, now: what this machine needs for it as busy as it is.
    let empty = Sandbox::new();
    let t0 = Instant::now();
    let _bare = empty.start().await;
    let bare = t0.elapsed();
    let t0 = Instant::now();
    let (_d2, c2) = sb.start().await;
    let after = pids(&sb, &c2, &ptys).await;
    let took = t0.elapsed();
    assert_eq!(after, before);
    assert!(
        took < Duration::from_secs(2).max(bare * 4),
        "taken back in {took:?}, an empty hostd starts in {bare:?}"
    );

    let complete = |p: &String| scrollback(sb.dir(), p).contains(&format!("\n{LINES}\r\n"));
    let started = Instant::now();
    let mut report = String::new();
    while !ptys.iter().all(complete) {
        // Late is a slow machine, never is a lost line: what is where is taken at 10 s, and the wait goes on.
        if report.is_empty() && started.elapsed() > Duration::from_secs(10) {
            for (i, p) in ptys.iter().enumerate().filter(|(_, p)| !complete(p)) {
                let ring = c2.call("pty_read", json!({"pty": p, "lines": 2})).await;
                let ps = Command::new("ps")
                    .args(["-o", "stat=,time=", "-p", &before[i].to_string()])
                    .output()
                    .unwrap();
                report += &format!(
                    "terminal {i}: file at kill {:?}, file now {:?}, ring {ring:?}, program {}\n",
                    at_kill[i],
                    end_of(&scrollback(sb.dir(), p)),
                    String::from_utf8_lossy(&ps.stdout).trim(),
                );
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "lines that never came; at 10 s:\n{report}now: {:?}",
            ptys.iter()
                .map(|p| end_of(&scrollback(sb.dir(), p)))
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if !report.is_empty() {
        eprintln!(
            "SLOW, not lost: {:?} in all; at 10 s:\n{report}",
            started.elapsed()
        );
    }
    let lost: Vec<u64> = ptys
        .iter()
        .zip(&at_kill)
        .map(|(p, (cut, _))| {
            let (last, lost) = missing(&scrollback(sb.dir(), p), *cut);
            assert_eq!(last, LINES);
            lost
        })
        .collect();
    eprintln!(
        "MEASURED taken back in {took:?} (empty {bare:?}); lines lost per terminal at kill -9: {lost:?}"
    );
    // What hostd had read and not written: under 8 KiB and one read (1024 bytes on macOS, 16 KiB on Linux), at
    // seven bytes a line.
    let most = if cfg!(target_os = "macos") {
        1400
    } else {
        3600
    };
    assert!(lost.iter().all(|&l| l <= most), "{lost:?}");
}
