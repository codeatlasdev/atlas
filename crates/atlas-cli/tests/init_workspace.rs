//! `atlas init` on a JavaScript workspace, end to end (#879): the real binary detects one service per package, wires
//! the peer its `.env.example` names, and the file it writes runs: `atlas dev --ci` reaches every service healthy.
//! npm workspaces with a python web server (`common::WEB_SERVER`) as each package's `dev`, because every CI runner has
//! python (bun is not installed where the Rust tests run).

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

mod common;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

fn atlas(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .env("ATLAS_LANG", "en")
        .env("ATLAS_PROXY", "0")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn write(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn init_on_a_workspace_writes_one_service_per_package_that_atlas_dev_runs_healthy() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("demo");
    let serve = r#"{ "name": "@demo/NAME", "scripts": { "dev": "python3 ../../web.py $PORT" } }"#;
    write(&root, "web.py", common::WEB_SERVER);
    write(
        &root,
        "package.json",
        r#"{ "name": "demo", "private": true, "workspaces": ["apps/*"] }"#,
    );
    write(
        &root,
        "apps/web/package.json",
        &serve.replace("NAME", "web"),
    );
    write(
        &root,
        "apps/web/.env.example",
        "API_URL=http://localhost:3000\n",
    );
    write(
        &root,
        "apps/api/package.json",
        &serve.replace("NAME", "api"),
    );
    let dir = root.to_str().unwrap();

    // An agent first asks what it would write: nothing is written, every service says why.
    let out = atlas(home.path(), &["init", "--dry-run", "--json", "--dir", dir]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["written"], false);
    assert!(!root.join("atlas.yaml").exists());
    let services: Vec<(&str, &str, &str)> = v["detection"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap(),
                s["dir"].as_str().unwrap(),
                s["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        services,
        [
            ("api", "apps/api", "apps/api/package.json script dev"),
            ("web", "apps/web", "apps/web/package.json script dev"),
        ]
    );
    assert_eq!(
        v["detection"]["services"][1]["env"]["API_URL"],
        "${api.url}"
    );

    let out = atlas(home.path(), &["init", "--dir", dir]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = atlas(
        home.path(),
        &["dev", "--ci", "--timeout", "60", "--dir", dir],
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    assert!(
        out.status.success() && report["ok"] == true,
        "{report}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let states: Vec<(&str, &str)> = report["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["name"].as_str().unwrap(), s["state"].as_str().unwrap()))
        .collect();
    assert_eq!(states, [("api", "running"), ("web", "running")], "{report}");
}
