//! What `worktree_create` and `worktree_remove` run, on real git through a real hostd. Only the app
//! (events) is tauri's mock.
//!
//! The registry, the settings and the worktrees folder hang from `HOME`, so the test runs itself
//! again in a child process whose `HOME` is a temporary directory.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use atlas_host::server::ServeOpts;
use serde_json::json;

use super::create::create;
use super::manage::{remove, risk};
use crate::host::{HostFail, HostHub};
use crate::registry::{self, Entry};
use atlas_host::HostClient;

const CHILD: &str = "ATLAS_LIFECYCLE_CHILD";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn create_and_remove_on_real_git_keep_what_is_locked_or_dirty() {
    if std::env::var_os(CHILD).is_some() {
        tokio::runtime::Runtime::new().unwrap().block_on(run());
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".gitconfig");
    std::fs::write(
        &config,
        "[user]\n\tname = t\n\temail = t@t\n[commit]\n\tgpgsign = false\n",
    )
    .unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "worktree::lifecycle_tests::create_and_remove_on_real_git_keep_what_is_locked_or_dirty",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("HOME", home.path())
        .env("GIT_CONFIG_GLOBAL", &config)
        .env_remove("ATLAS_HOME")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn run() {
    let home = atlas_core::paths::canonical(&dirs::home_dir().unwrap()).unwrap();
    let repo = home.join("shop");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-qm", "one", "--allow-empty"]);
    registry::edit(|all| {
        all.push(Entry {
            id: "shop".into(),
            root: repo.to_string_lossy().into_owned(),
            pinned: false,
            added: "2026-01-01T00:00:00Z".into(),
            parent: None,
            port_offset: 0,
            branch: None,
            host: None,
            identity: None,
            project: false,
            order: None,
        });
        Ok(())
    })
    .unwrap();

    let dir = home.join("hostd");
    let (d, opts) = (
        dir.clone(),
        ServeOpts {
            no_mobile_relay: true,
            mobile_loopback: true,
            registry: Some(home.join(".atlas")),
            ..Default::default()
        },
    );
    tokio::spawn(async move { atlas_host::server::serve_with(&d, opts).await });
    let client = loop {
        if let Ok(c) = HostClient::connect_dir(&dir, "test").await {
            break c;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let hub = Arc::new(HostHub::default());
    hub.set(crate::host::LOCAL, Some(client)).await;
    let app = tauri::test::mock_app();

    let make = async |name: &str| {
        let args = serde_json::from_value(json!({"repoId": "shop", "name": name})).unwrap();
        let done = create(app.handle(), &hub, args, &|_, _| {}).await.unwrap();
        let id = done["worktree"]["id"].as_str().unwrap().to_string();
        registry::load()
            .unwrap()
            .into_iter()
            .find(|e| e.id == id)
            .unwrap()
    };
    let registered = |id: &str| registry::load().unwrap().iter().any(|e| e.id == id);
    let listed = |root: &str| {
        git(&repo, &["worktree", "list", "--porcelain"]).contains(&format!("worktree {root}\n"))
    };

    // Created: under its repository, locked by Atlas, with its own ports; removed: all of it goes.
    let clean = make("clean").await;
    assert_eq!(clean.parent.as_deref(), Some("shop"));
    assert_eq!(clean.port_offset, 100);
    assert_eq!(
        Path::new(&clean.root),
        home.join(".atlas/worktrees/shop/clean")
    );
    let list = git(&repo, &["worktree", "list", "--porcelain"]);
    assert!(list.contains("locked owner=app:atlas"), "{list}");
    remove(&hub, &clean.id, false, false).await.unwrap();
    assert!(!registered(&clean.id) && !listed(&clean.root));
    assert!(!Path::new(&clean.root).exists());

    // Uncommitted work: said before anybody is asked to confirm, refused without force, nothing lost.
    let dirty = make("dirty").await;
    std::fs::write(Path::new(&dirty.root).join("work.txt"), "mine").unwrap();
    assert_eq!(risk(&hub, &dirty.id).await.unwrap()["kept"], "dirty");
    assert!(remove(&hub, &dirty.id, false, false).await.is_err());
    assert!(registered(&dirty.id) && listed(&dirty.root));
    assert!(Path::new(&dirty.root).join("work.txt").is_file());

    // Locked by somebody else: refused even with force.
    let held = make("held").await;
    git(&repo, &["worktree", "unlock", &held.root]);
    git(
        &repo,
        &[
            "worktree",
            "lock",
            "--reason",
            "owner=session:x",
            &held.root,
        ],
    );
    let said = risk(&hub, &held.id).await.unwrap();
    assert_eq!(
        (&said["kept"], &said["owner"]),
        (&json!("locked"), &json!("session:x"))
    );
    match remove(&hub, &held.id, true, false).await {
        Err(HostFail::Coded(c)) => assert_eq!(c.code, "worktree.locked"),
        other => panic!("{:?}", other.map_err(String::from)),
    }
    assert!(registered(&held.id) && listed(&held.root));
    assert!(Path::new(&held.root).is_dir());
}
