//! What hostd costs, as numbers: each is printed as `BUDGET <id> <value>` for `bun run hostd:faults`.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::common::*;
use crate::keeper::{Sandbox, create, kill9, list, own_memory, pids, scrollback};

/// The numbers of scripts/hostd-budgets.json (#1571), of the debug build the tests run: each is printed as
/// `BUDGET <id> <value>` and `bun run hostd:faults` holds it to its limit.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn measure_hostd_budgets() {
    let mb = |bytes: u64| bytes as f64 / f64::from(1 << 20);
    let sb = Sandbox::new();
    // macOS checks a program the first time it runs, and cargo has just written this one: up to 2 s that are not hostd's.
    hostd_cmd(sb.dir(), &["--help"]);
    let started = Instant::now();
    let (mut d, c) = sb.start().await;
    c.call("info", json!({})).await.unwrap();
    eprintln!(
        "BUDGET start_to_first_answer_ms {}",
        started.elapsed().as_millis()
    );
    let hostd = d.0.id();
    let mut ptys = Vec::new();
    for _ in 0..4 {
        ptys.push(create(&c, sb.dir(), &["cat"]).await);
    }
    pids(&sb, &c, &ptys).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let four = own_memory(hostd);
    eprintln!("BUDGET footprint_4_terminals_mb {:.1}", mb(four));
    let cpu = || atlas_core::sys::cpu_ms(hostd).unwrap();
    let (before, window) = (cpu(), Duration::from_secs(10));
    tokio::time::sleep(window).await;
    eprintln!(
        "BUDGET idle_cpu_percent {:.3}",
        (cpu() - before) as f64 * 100.0 / window.as_millis() as f64
    );
    // Four more, each with its 2 MB buffer full.
    let full = "head -c 3000000 /dev/zero | tr '\\0' a; echo END; exec sleep 600";
    for _ in 0..4 {
        ptys.push(create(&c, sb.dir(), &["sh", "-c", full]).await);
    }
    wait_for("the buffers", || {
        ptys[4..]
            .iter()
            .all(|p| scrollback(sb.dir(), p).ends_with("END\r\n"))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    eprintln!(
        "BUDGET footprint_per_terminal_mb {:.2}",
        mb(own_memory(hostd).saturating_sub(four)) / 4.0
    );
    for _ in 0..12 {
        ptys.push(create(&c, sb.dir(), &["cat"]).await);
    }
    let were = pids(&sb, &c, &ptys).await;
    kill9(hostd);
    d.0.wait().unwrap();
    let killed = Instant::now();
    let (_d2, c2) = sb.start().await;
    loop {
        let now = list(&c2).await;
        if ptys
            .iter()
            .all(|p| now.iter().any(|e| e["pty"] == p.as_str()))
        {
            break;
        }
        assert!(killed.elapsed() < Duration::from_secs(60), "{now:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    eprintln!(
        "BUDGET recover_20_terminals_ms {}",
        killed.elapsed().as_millis()
    );
    assert_eq!(pids(&sb, &c2, &ptys).await, were, "a program was lost");
}
