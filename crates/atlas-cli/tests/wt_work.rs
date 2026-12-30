//! `atlas work` with Atlas Desktop closed (#1494): the binary, a real repository, a HOME of its own.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

fn run(home: &Path, dir: &Path, bin: &str, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("USER", "ada")
        .env_remove("PI_SESSION_ID")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CODEX_SANDBOX")
        .env_remove("CLAUDECODE")
        .env_remove("OMPCODE")
        .output()
        .unwrap()
}

#[test]
fn a_new_worktree_ends_in_the_home_and_a_refusal_names_the_next_command() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let repo = home.join("shop");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Ada"],
        &["config", "user.email", "a@b"],
        &[
            "commit",
            "-q",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            "base",
        ],
    ] {
        assert!(run(&home, &repo, "git", args).status.success(), "{args:?}");
    }
    let atlas = env!("CARGO_BIN_EXE_atlas");

    let made = run(&home, &repo, atlas, &["wt", "new", "fix"]);
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let path = String::from_utf8_lossy(&made.stdout).trim().to_string();
    assert_eq!(Path::new(&path), home.join(".atlas/worktrees/shop/fix"));

    std::fs::write(Path::new(&path).join("new.txt"), "x").unwrap();
    let kept = run(&home, &repo, atlas, &["wt", "done", "fix", "--json"]);
    assert_eq!(kept.status.code(), Some(1));
    let doc: serde_json::Value = serde_json::from_slice(&kept.stdout).unwrap();
    assert_eq!(
        (&doc["ok"], &doc["code"], &doc["next"]),
        (
            &serde_json::json!(false),
            &serde_json::json!("wt.untracked"),
            &serde_json::json!("atlas work save fix")
        )
    );
}
