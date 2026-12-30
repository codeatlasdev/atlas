//! Two clones of one bare remote, as two computers.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::json;
use tempfile::TempDir;

use super::*;

fn sh(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Two {
    tmp: TempDir,
    a: PathBuf,
    b: PathBuf,
}

impl Two {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        sh(t, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        let clone = |name: &str| {
            sh(t, &["clone", "-q", "origin.git", name]);
            let dir = t.join(name);
            sh(&dir, &["config", "user.name", name]);
            sh(&dir, &["config", "user.email", &format!("{name}@t")]);
            dir
        };
        let (a, b) = (clone("a"), clone("b"));
        Self { tmp, a, b }
    }

    fn origin(&self) -> PathBuf {
        self.tmp.path().join("origin.git")
    }

    fn fetch(&self, dir: &Path) {
        assert_eq!(Refresh::start(dir).wait(Duration::from_secs(20)), None);
    }
}

fn person(name: &str) -> By {
    By {
        computer: format!("{name}-mac"),
        name: name.into(),
        private: true,
        ..By::default()
    }
}

fn agent(name: &str, session: &str) -> By {
    By {
        agent: true,
        session: Some(session.into()),
        ..person(name)
    }
}

#[test]
fn writers_at_the_same_time_lose_nothing() {
    let w = Two::new();
    let write = |dir: &Path, who: &str| {
        for i in 0..4 {
            claim(dir, &person(who), &[format!("{who}/{i}")], "", 3600).unwrap();
        }
    };
    std::thread::scope(|s| {
        s.spawn(|| write(&w.a, "a"));
        s.spawn(|| write(&w.b, "b"));
    });
    w.fetch(&w.a);
    let mut paths: Vec<String> = read(&w.a)
        .unwrap()
        .entries
        .iter()
        .flat_map(|e| e.paths.clone())
        .collect();
    paths.sort();
    let all: Vec<String> = ["a", "b"]
        .iter()
        .flat_map(|w| (0..4).map(move |i| format!("{w}/{i}")))
        .collect();
    assert_eq!(paths, all);
    // One commit, no history.
    assert_eq!(
        sh(&w.origin(), &["rev-list", "--count", "refs/atlas/board"]),
        "1"
    );
}

#[test]
fn an_agent_holds_two_hours_and_releases_only_its_own() {
    let w = Two::new();
    let bot = agent("a", "s1");
    let too_long = hold(&w.a, &bot, "main is red", AGENT_HOLD_S + 1).unwrap_err();
    assert_eq!(too_long.code, "board.hold_too_long");
    hold(&w.a, &person("a"), "release train", 24 * 3600).unwrap();

    let refusal = release(&w.b, &agent("b", "s2"), None).unwrap_err();
    assert_eq!(refusal.code, "board.not_yours");
    hold(&w.b, &agent("b", "s2"), "bisecting", 60).unwrap();
    assert_eq!(release(&w.b, &agent("b", "s2"), None).unwrap().len(), 1);
    // A person releases any.
    assert_eq!(release(&w.b, &person("b"), None).unwrap().len(), 1);
    w.fetch(&w.a);
    assert!(read(&w.a).unwrap().hold(now()).is_none());
}

#[test]
fn what_ended_no_longer_holds_and_leaves_at_the_next_write() {
    let w = Two::new();
    hold(&w.a, &person("a"), "short", 3).unwrap();
    std::thread::sleep(Duration::from_millis(3100));
    let board = read(&w.a).unwrap();
    assert!(board.hold(now()).is_none());
    assert_eq!(board.entries.len(), 1);
    claim(&w.a, &person("a"), &["src".into()], "", 3600).unwrap();
    assert_eq!(read(&w.a).unwrap().entries.len(), 1);
}

#[test]
fn the_board_is_bounded_and_keeps_the_holds() {
    let mut board = Board::default();
    let at = now();
    let one = |kind: &str, at: u64| Entry {
        kind: kind.into(),
        at,
        ..Entry::default()
    };
    board.entries.push(one(HOLD, 1));
    board.entries.extend((0..250).map(|i| one(CLAIM, 10 + i)));
    board.bound(at);
    assert_eq!(board.entries.len(), 200);
    assert_eq!(board.entries[0].kind, HOLD);
    assert_eq!(board.entries[1].at, 10 + 51);
}

#[test]
fn offline_the_last_copy_stands_and_a_write_says_why() {
    let w = Two::new();
    hold(&w.a, &person("a"), "main is red", 3600).unwrap();
    w.fetch(&w.b);
    std::fs::rename(w.origin(), w.tmp.path().join("gone.git")).unwrap();
    std::fs::remove_file(w.b.join(".git/atlas-board.fetched")).unwrap();
    let why = Refresh::start(&w.b).wait(Duration::from_secs(20));
    assert!(why.is_some());
    assert_eq!(read(&w.b).unwrap().hold(now()).unwrap().why, "main is red");
    let refusal = claim(&w.b, &person("b"), &["x".into()], "", 60).unwrap_err();
    assert_eq!(refusal.code, "board.unreachable");
}

#[test]
fn an_older_atlas_keeps_what_a_newer_one_wrote() {
    let w = Two::new();
    let newer: Board = serde_json::from_value(json!({
        "v": 1,
        "policy": {"quiet": true},
        "entries": [{"kind": "vote", "at": 1, "ballot": 7, "by": {"name": "n", "team": "core"}}],
    }))
    .unwrap();
    store::update(&w.a, &person("a"), |b| {
        *b = newer.clone();
        Ok(())
    })
    .unwrap();
    claim(&w.b, &person("b"), &["x".into()], "", 60).unwrap();
    let text = sh(
        &w.origin(),
        &["cat-file", "blob", "refs/atlas/board:board.json"],
    );
    let kept: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(kept["policy"]["quiet"], true);
    assert_eq!(kept["entries"][0]["ballot"], 7);
    assert_eq!(kept["entries"][0]["by"]["team"], "core");
    assert_eq!(kept["entries"].as_array().unwrap().len(), 2);
}

#[test]
fn a_remote_that_forbids_the_ref_is_named() {
    use std::os::unix::fs::PermissionsExt as _;
    let w = Two::new();
    let hook = w.origin().join("hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\necho 'custom refs are not allowed' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    sh(&w.origin(), &["config", "core.hooksPath", "hooks"]);
    let refusal = hold(&w.a, &person("a"), "x", 60).unwrap_err();
    assert_eq!(refusal.code, "board.refused");
    assert!(
        refusal.message.contains("custom refs"),
        "{}",
        refusal.message
    );
}

#[test]
fn a_claim_covers_its_folder_and_globs() {
    let e = Entry {
        paths: vec!["crates/atlas-host/".into(), "docs/*.md".into()],
        ..Entry::default()
    };
    assert!(e.covers(["crates/atlas-host/src/lib.rs"]));
    assert!(e.covers(["docs/cli.md"]));
    assert!(!e.covers(["crates/atlas-cli/src/main.rs"]));
}

#[test]
fn a_session_is_told_of_holds_and_of_claims_on_its_files() {
    let w = Two::new();
    claim(&w.a, &person("a"), &["src".into()], "moving it", 3600).unwrap();
    hold(&w.a, &person("a"), "red\n\u{1b}[31mmain", 3600).unwrap();
    w.fetch(&w.b);
    let caller = Caller::default();
    let note_of = |files: &[&str]| note(&w.b, files, &caller).unwrap();
    assert!(note_of(&["src/x.rs"]).contains("Claimed by a on a-mac"));
    assert!(!note_of(&["docs/x.md"]).contains("Claimed"));
    // What another wrote cannot break out of its line.
    let said = note_of(&[]);
    assert!(!said.contains('\u{1b}'), "{said}");
    assert_eq!(said.lines().count(), 2);
}

#[test]
fn a_known_failure_is_found_by_check_or_failing_test() {
    let w = Two::new();
    known(
        &w.a,
        &person("a"),
        "desktop::flaky_case",
        "#12 flake",
        Some(12),
        3600,
    )
    .unwrap();
    let board = read(&w.a).unwrap();
    let found = |id: &str, out: &str| board.known(now(), id, out).is_some();
    assert!(found("test", "test desktop::flaky_case ... FAILED"));
    assert!(found("desktop::flaky_case", ""));
    assert!(!found("test", "test desktop::flaky_case ... ok"));
}

#[test]
fn an_agent_cannot_push_the_board_by_hand() {
    use crate::guard::{Call, Ctx, decide};
    let w = Two::new();
    // Not this machine's own grant.
    let env = [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()));
    let ctx = Ctx::read(&w.a, env.into(), Some("s1"));
    let refused = |command: &str| {
        let call = Call::Bash {
            command: command.into(),
            cwd: None,
        };
        decide(&call, &ctx).is_some_and(|r| r.message.contains("written by Atlas only"))
    };
    for command in [
        "git push origin abc123:refs/atlas/board",
        "git push origin :refs/atlas/board",
        "gh api -X PATCH repos/o/r/git/refs/atlas/board -f sha=abc",
        "gh api repos/o/r/git/refs -f ref=refs/atlas/board -f sha=abc",
    ] {
        assert!(refused(command), "{command}");
    }
    assert!(!refused("gh api repos/o/r/git/refs/atlas/board"));
    assert!(!refused("git push -u origin feat/board"));
}

#[test]
fn a_board_anybody_can_read_names_no_computer_email_or_session() {
    let w = Two::new();
    let public = |session: Option<&str>| By {
        id: format!("writer-{}", u8::from(session.is_some())),
        computer: "adas-laptop".into(),
        name: "Ada".into(),
        email: "ada@example.com".into(),
        agent: session.is_some(),
        session: session.map(str::to_string),
        ..By::default()
    };
    claim(
        &w.a,
        &public(Some("secret-session")),
        &["src".into()],
        "",
        60,
    )
    .unwrap();
    hold(&w.a, &public(None), "red", 60).unwrap();

    let written = [
        sh(
            &w.origin(),
            &["cat-file", "blob", "refs/atlas/board:board.json"],
        ),
        sh(&w.origin(), &["cat-file", "commit", "refs/atlas/board"]),
    ]
    .concat();
    for told in ["adas-laptop", "ada@example.com", "secret-session\""] {
        assert!(!written.contains(told), "{told}: {written}");
    }
    assert!(written.contains("Ada"));
    // It still knows whose is whose.
    let mine = release(&w.a, &public(Some("secret-session")), Some("src")).unwrap();
    assert_eq!(mine.len(), 1);
}

#[test]
fn without_a_github_answer_a_repository_is_public() {
    let w = Two::new();
    assert!(!is_private(&w.a));
}

#[test]
fn durations() {
    assert_eq!(seconds("90m"), Some(5400));
    assert_eq!(seconds("1d"), Some(86400));
    for bad in ["", "h", "0h", "2", "2w", "-1h", "1é"] {
        assert_eq!(seconds(bad), None, "{bad}");
    }
}
