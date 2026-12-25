use std::path::{Path, PathBuf};

use super::*;
use crate::machine::why::Sample;

fn p(pid: u32, ppid: u32, command: &str) -> Sample {
    let name = command.split_whitespace().next().unwrap_or_default();
    Sample {
        pid,
        ppid,
        start: 1000 + u64::from(pid),
        name: name.rsplit('/').next().unwrap_or_default().into(),
        command: command.into(),
        cpu: 10.0,
        mem: 100,
        session: None,
        project: None,
    }
}

/// Everything runs in `/w/app/crates`, inside the project `/w/app`, whose atlas.yaml takes keys `t` and `b`.
fn found(samples: &[Sample], holders: &[u32]) -> Vec<Outside> {
    outside(
        samples,
        holders,
        &|_| Some(PathBuf::from("/w/app/crates")),
        &|_| PathBuf::from("/w/app"),
        &|path: &Path| {
            (path == Path::new("/w/app/atlas.yaml"))
                .then(|| "actions:\n  - { key: t, label: x, command: y }\n  - key: b\n".to_string())
        },
        2000,
    )
}

#[test]
fn test_suites_and_builds_without_a_slot_are_listed_once_with_all_they_started() {
    let samples = [
        p(10, 1, "omp"),
        p(20, 10, "/Users/x/.cargo/bin/cargo nextest run -p core"),
        p(21, 20, "/x/bin/cargo-nextest nextest run -p core"),
        p(22, 21, "rustc --crate-name core"),
        p(30, 10, "bun test src"),
        p(40, 10, "node /w/app/node_modules/.bin/vitest run"),
        p(
            50,
            10,
            "node /w/app/node_modules/typescript/bin/tsc --noEmit",
        ),
        p(60, 10, "go test ./..."),
        p(70, 10, "xcodebuild -scheme App build"),
    ];
    let got = found(&samples, &[]);
    let tools: Vec<(&str, &str, u32)> = got
        .iter()
        .map(|o| (o.tool.as_str(), o.kind, o.pid))
        .collect();
    assert_eq!(
        tools,
        [
            ("cargo nextest", "test", 20),
            ("bun test", "test", 30),
            ("vitest", "test", 40),
            ("tsc", "build", 50),
            ("go test", "test", 60),
            ("xcodebuild", "build", 70),
        ]
    );
    let cargo = &got[0];
    assert_eq!((cargo.processes, cargo.mem, cargo.cpu), (3, 300, 30.0));
    assert_eq!((cargo.since, cargo.seconds), (1020, 980));
    assert_eq!(cargo.project.as_deref(), Some("app"));
}

#[test]
fn what_descends_from_a_job_that_holds_a_slot_is_not_outside() {
    let samples = [
        p(10, 1, "atlas run --heavy -- sh -c x"),
        p(11, 10, "sh -c x"),
        p(12, 11, "cargo clippy"),
        p(20, 1, "cargo build"),
        // Waiting for its turn, it runs nothing yet; another job's slot does not cover it.
        p(30, 1, "atlas run --heavy -- bun test"),
    ];
    let pids: Vec<u32> = found(&samples, &[10]).iter().map(|o| o.pid).collect();
    assert_eq!(pids, [20]);
}

#[test]
fn what_is_no_suite_and_no_build_is_left_alone() {
    let samples = [
        p(1000, 1, "rust-analyzer"),
        p(1001, 1000, "cargo check --message-format=json"),
        p(2, 1, "cargo metadata"),
        p(3, 1, "bun run dev"),
        p(4, 1, "node server.js test"),
        p(5, 1, "go env"),
        p(6, 1, "git log --grep cargo test"),
        p(7, 1, "xcodebuild -version"),
        p(8, 1, "node /w/app/node_modules/.bin/tsc --lsp --stdio"),
    ];
    assert!(
        found(&samples, &[]).is_empty(),
        "{:?}",
        found(&samples, &[])
    );
}

#[test]
fn each_row_says_the_queued_command_and_the_line_for_atlas_yaml() {
    let samples = [
        p(
            20,
            1,
            "/Users/x/.cargo/bin/cargo test -p core -- --exact \"a b\"",
        ),
        p(30, 1, "node /w/app/node_modules/.bin/vitest run"),
    ];
    let got = found(&samples, &[]);
    assert_eq!(
        got[0].queued,
        "atlas run --heavy -- cargo test -p core -- --exact \"a b\""
    );
    assert_eq!(got[1].queued, "atlas run --heavy -- npx vitest run");
    // The action runs from the project's root, and takes a key the file does not use.
    assert_eq!(
        got[1].atlas_yaml,
        r#"- { key: u, label: "vitest", command: "cd crates && npx vitest run", heavy: true }"#
    );
}
