//! `atlas clone --json` end to end: the real binary, its own hostd in a scratch home and a git repository on this disk.

#![cfg(unix)]

use std::path::Path;
use std::process::Command;

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.email=a@b.c", "-c", "user.name=a"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

/// A scratch home with its own hostd, ended with it.
struct Home(tempfile::TempDir);

impl Home {
    fn run(&self, args: &[&str]) -> (i32, Value) {
        let out = Command::new(BIN)
            .args(args)
            .current_dir(self.0.path())
            .env("HOME", self.0.path())
            .env("ATLAS_HOSTD_DIR", self.0.path().join("h"))
            .env("ATLAS_HOSTD_IDLE_SECS", "2")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let doc = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "{args:?}: not one JSON document ({e}): {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        });
        (out.status.code().unwrap_or(-1), doc)
    }
}

#[test]
fn clone_says_what_it_did_and_why_it_did_not_in_one_json_document() {
    // A short path: the hostd socket lives under it.
    let home = Home(tempfile::tempdir_in("/tmp").unwrap());
    let root = atlas_core::paths::canonical(home.0.path()).unwrap();
    let src = root.join("src/shop");
    std::fs::create_dir_all(&src).unwrap();
    git(&src, &["init", "-q"]);
    std::fs::write(src.join("README.md"), "shop\n").unwrap();
    git(&src, &["add", "README.md"]);
    git(&src, &["commit", "-qm", "first"]);
    let src = src.to_str().unwrap();
    let dest = root.join("work/shop");
    let dest = dest.to_str().unwrap();

    let (code, plan) = home.run(&["clone", src, dest, "--dry-run", "--json"]);
    assert_eq!((code, &plan["ok"]), (0, &Value::Bool(true)), "{plan}");
    assert_eq!(plan["dest"], dest);
    assert!(!Path::new(dest).exists(), "a dry run made it");

    let (code, done) = home.run(&["clone", src, dest, "--json"]);
    assert_eq!((code, &done["ok"]), (0, &Value::Bool(true)), "{done}");
    assert_eq!(done["path"], dest);
    assert!(Path::new(dest).join("README.md").exists());
    let projects = std::fs::read_to_string(root.join(".atlas/desktop/projects.json")).unwrap();
    assert!(projects.contains(dest), "not added to the projects");

    let again = root.join("work/other");
    let (code, refused) = home.run(&["clone", src, again.to_str().unwrap(), "--json"]);
    assert_eq!(
        (code, refused["code"].as_str()),
        (1, Some("clone.already_cloned"))
    );
    assert_eq!(refused["path"], dest);
    assert!(!again.exists());

    let (code, refused) = home.run(&["clone", "--json", "--", "--upload-pack=id"]);
    assert_eq!(
        (code, refused["code"].as_str()),
        (1, Some("clone.bad_source")),
        "{refused}"
    );
}
