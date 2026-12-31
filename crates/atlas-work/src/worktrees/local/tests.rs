use super::*;
use std::process::Command;

/// A sandbox: `base` plays `~/.atlas` (registry + settings), `repo` is a real git repo with an
/// `origin` that has the pushed main branch.
struct Box {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    repo: PathBuf,
    remote: PathBuf,
    id: String,
}

const NOTHING_RUNS: Stop<'static> = &|_| std::boxed::Box::pin(async {});

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=Ada Lovelace",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn sandbox() -> Box {
    let tmp = tempfile::tempdir().unwrap();
    // Canonical: macOS temp dirs are symlinks (/var → /private/var) and git resolves them.
    let root = tmp.path().canonicalize().unwrap();
    let base = root.join("atlas");
    let repo = root.join("shop");
    let remote = root.join("remote.git");
    std::fs::create_dir_all(&repo).unwrap();
    git(&root, &["init", "-q", "--bare", "remote.git"]);
    git(&repo, &["init", "-q", "."]);
    std::fs::write(repo.join("f.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    git(
        &repo,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    git(&repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    git(&repo, &["remote", "set-head", "origin", "main"]);
    let id = registry::id_for(&repo);
    std::fs::create_dir_all(base.join("desktop")).unwrap();
    std::fs::write(
        base.join("desktop/projects.json"),
        json!([{"id": id, "root": repo, "pinned": false, "added": "x"}]).to_string(),
    )
    .unwrap();
    // Worktrees go inside the sandbox, never ~/.atlas/worktrees.
    std::fs::write(
        base.join("desktop/settings.json"),
        json!({"workspaceDir": root.join("worktrees"), "branchPrefix": "none"}).to_string(),
    )
    .unwrap();
    Box {
        _tmp: tmp,
        base,
        repo,
        remote,
        id,
    }
}

#[tokio::test]
async fn create_makes_a_real_worktree_in_the_desktop_layout_and_registers_it() {
    let b = sandbox();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("Fix: Login bug!".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let wt = &v["worktree"];
    let path = PathBuf::from(wt["path"].as_str().unwrap());
    // <workspaceDir>/<repo>/<slug>, same as the desktop
    assert_eq!(
        path,
        b.repo
            .parent()
            .unwrap()
            .join("worktrees/shop/fix-login-bug")
    );
    assert!(path.join("f.txt").is_file(), "checked out");
    assert_eq!(wt["branch"], "fix-login-bug");
    assert_eq!(wt["base"], "origin/main");
    assert_eq!(wt["portOffset"], 100);
    assert_eq!(wt["name"], "fix-login-bug");
    assert_eq!(wt["repoId"], b.id);
    // git agrees, and the desktop's per-branch base config is set like it does
    assert_eq!(
        git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "fix-login-bug"
    );
    assert_eq!(
        git(&path, &["config", "branch.fix-login-bug.base"]).trim(),
        "origin/main"
    );
    // the registry the desktop reads now has it, as a child of the repo
    let all = registry::load_at(&registry::path_in(&b.base)).unwrap();
    let e = all
        .iter()
        .find(|e| e.id == wt["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(e.parent.as_deref(), Some(b.id.as_str()));
    assert_eq!(e.branch.as_deref(), Some("fix-login-bug"));
    assert_eq!(e.port_offset, 100);
}

#[tokio::test]
async fn an_empty_name_gets_a_sea_name_and_a_taken_one_a_suffix() {
    let b = sandbox();
    let a = create(&b.base, &b.id, CreateReq::default()).await.unwrap();
    assert!(!a["worktree"]["name"].as_str().unwrap().is_empty());
    let one = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("same".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let two = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("same".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    assert!(
        one["worktree"]["path"]
            .as_str()
            .unwrap()
            .ends_with("/shop/same")
    );
    assert!(
        two["worktree"]["path"]
            .as_str()
            .unwrap()
            .ends_with("/shop/same-2")
    );
    // the second dir got a branch of its own (git refuses two worktrees on one branch)
    assert_ne!(one["worktree"]["id"], two["worktree"]["id"]);
    assert_eq!(two["worktree"]["portOffset"], 300, "100 and 200 are taken");
}

#[tokio::test]
async fn base_must_be_an_existing_ref_never_an_option() {
    let b = sandbox();
    let bad = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("x".into()),
            base: Some("--upload-pack=touch /tmp/pwned".into()),
        },
    )
    .await;
    assert!(bad.is_err(), "an option-looking base is refused");
    let missing = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("x".into()),
            base: Some("no-such-ref".into()),
        },
    )
    .await;
    assert!(missing.is_err());
    assert!(
        registry::load_at(&registry::path_in(&b.base))
            .unwrap()
            .len()
            == 1,
        "a failed create registers nothing"
    );
    let ok = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("y".into()),
            base: Some("origin/main".into()),
        },
    )
    .await;
    assert!(ok.is_ok(), "{ok:?}");
}

#[tokio::test]
async fn create_honors_worktree_shared_seed_and_setup_from_atlas_yaml() {
    let b = sandbox();
    std::fs::write(b.repo.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
    std::fs::write(b.repo.join(".env"), "SECRET=1").unwrap();
    std::fs::write(
        b.repo.join("atlas.yaml"),
        "name: shop\nservices:\n  api: { command: 'true' }\nworktree:\n  shared: ['.env']\n  seed: []\n  setup: 'echo \"$ATLAS_WORKSPACE_NAME:$ATLAS_PORT_OFFSET\" > setup.out'\n",
    )
    .unwrap();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("hooks".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(path.join(".env")).unwrap(),
        "SECRET=1",
        "shared file copied"
    );
    assert_eq!(
        std::fs::read_to_string(path.join("setup.out"))
            .unwrap()
            .trim(),
        "hooks:100",
        "setup ran in the worktree with the desktop's env"
    );
    assert_eq!(v["setup"]["ok"], true);
}

#[tokio::test]
async fn a_failing_setup_is_reported_but_keeps_the_worktree() {
    let b = sandbox();
    std::fs::write(
        b.repo.join("atlas.yaml"),
        "name: shop\nservices:\n  api: { command: 'true' }\nworktree:\n  setup: 'echo boom >&2; exit 3'\n",
    )
    .unwrap();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("bad".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(v["setup"]["ok"], false);
    assert!(v["setup"]["output"].as_str().unwrap().contains("boom"));
    assert!(PathBuf::from(v["worktree"]["path"].as_str().unwrap()).is_dir());
}

#[tokio::test]
async fn list_shows_the_repo_and_its_worktrees_with_git_state() {
    let b = sandbox();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("a".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let wt_id = v["worktree"]["id"].as_str().unwrap().to_string();
    let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    let l = list(&b.base, &b.id).await.unwrap();
    let rows = l["worktrees"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["main"], true);
    assert_eq!(rows[0]["id"], b.id);
    let w = rows.iter().find(|r| r["id"] == wt_id).unwrap();
    assert_eq!(
        (w["main"].clone(), w["branch"].clone()),
        (json!(false), json!("a"))
    );
    assert_eq!(w["dirty"], false);
    // listing reads git live: a dirty tree shows
    std::fs::write(path.join("new.txt"), "x").unwrap();
    let l = list(&b.base, &b.id).await.unwrap();
    let w = l["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == wt_id)
        .unwrap()
        .clone();
    assert_eq!(w["dirty"], true);
    // asking with a worktree's id answers for its repo (the phone may hold either)
    assert_eq!(
        list(&b.base, &wt_id).await.unwrap()["worktrees"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(list(&b.base, "nope").await.is_err());
}

#[tokio::test]
async fn remove_deletes_a_clean_pushed_worktree_and_keeps_its_branch() {
    let b = sandbox();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("done".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let id = v["worktree"]["id"].as_str().unwrap();
    let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    let r = remove(&b.base, id, NOTHING_RUNS).await.unwrap();
    assert_eq!(r["removed"], true);
    assert!(!path.exists(), "directory gone");
    assert!(
        registry::load_at(&registry::path_in(&b.base))
            .unwrap()
            .iter()
            .all(|e| e.id != id)
    );
    // like the desktop's auto clean: the branch stays so the work can be restored
    assert!(git(&b.repo, &["branch", "--list", "done"]).contains("done"));
}

/// What `git worktree list --porcelain` says of the worktree at `path`: its lock reason.
fn lock_reason(repo: &Path, path: &Path) -> Option<String> {
    atlas_core::worktree_lock::reason_in(
        &git(repo, &["worktree", "list", "--porcelain"]),
        &path.to_string_lossy(),
    )
}

// The incident (#1413): a loop of `git worktree remove --force` took 29 worktrees in use. Atlas's trees are
// locked at birth, so that one command fails; Atlas's own removal still works.
#[tokio::test]
async fn created_worktrees_are_locked_by_atlas_and_only_atlas_removes_them() {
    let b = sandbox();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("held".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    assert_eq!(
        lock_reason(&b.repo, &path).as_deref(),
        Some("owner=app:atlas held")
    );
    let forced = Command::new("git")
        .arg("-C")
        .arg(&b.repo)
        .args(["worktree", "remove", "--force"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(!forced.status.success(), "a forced removal must be refused");
    assert!(String::from_utf8_lossy(&forced.stderr).contains("locked"));
    assert!(path.exists());

    let r = remove(&b.base, v["worktree"]["id"].as_str().unwrap(), NOTHING_RUNS)
        .await
        .unwrap();
    assert_eq!(r["removed"], true);
    assert!(!path.exists());
}

#[tokio::test]
async fn remove_refuses_a_worktree_locked_by_someone_else_and_names_the_lock() {
    let b = sandbox();
    for (name, reason) in [
        ("agent", "owner=session:abc guard work"),
        ("person", "do not touch"),
    ] {
        let v = create(
            &b.base,
            &b.id,
            CreateReq {
                name: Some(name.into()),
                base: None,
            },
        )
        .await
        .unwrap();
        let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
        // Whoever else works in it takes the lock over from Atlas.
        git(&b.repo, &["worktree", "unlock", path.to_str().unwrap()]);
        git(
            &b.repo,
            &[
                "worktree",
                "lock",
                "--reason",
                reason,
                path.to_str().unwrap(),
            ],
        );
        let id = v["worktree"]["id"].as_str().unwrap();
        let Err(Failure::Coded(c)) = remove(&b.base, id, NOTHING_RUNS).await else {
            panic!("{name}: a lock of someone else is a coded refusal");
        };
        assert_eq!(c.code, "worktree.locked", "{name}");
        assert_eq!(c.args["reason"], reason, "{name}");
        assert!(c.message.contains(reason), "{name}: {}", c.message);
        assert!(path.exists(), "{name}: nothing deleted");
        assert_eq!(lock_reason(&b.repo, &path).as_deref(), Some(reason));
        assert!(
            registry::load_at(&registry::path_in(&b.base))
                .unwrap()
                .iter()
                .any(|e| e.id == id),
            "{name}: still registered"
        );
    }
}

// Worktrees made before Atlas locked its trees are not migrated: they have no lock and are removed as always.
#[tokio::test]
async fn a_worktree_from_before_the_locks_is_removed_as_always() {
    let b = sandbox();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("old".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    git(&b.repo, &["worktree", "unlock", path.to_str().unwrap()]);
    let r = remove(&b.base, v["worktree"]["id"].as_str().unwrap(), NOTHING_RUNS)
        .await
        .unwrap();
    assert_eq!(r["removed"], true);
    assert!(!path.exists());
}

#[tokio::test]
async fn remove_refuses_dirty_untracked_secrets_and_unpushed_work() {
    let b = sandbox();
    for (what, reason) in [
        ("tracked", "dirty"),
        ("untracked", "dirty"),
        ("secret", "secrets"),
        ("commit", "unpushed"),
    ] {
        let v = create(
            &b.base,
            &b.id,
            CreateReq {
                name: Some(what.into()),
                base: None,
            },
        )
        .await
        .unwrap();
        let id = v["worktree"]["id"].as_str().unwrap();
        let path = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
        match what {
            "tracked" => std::fs::write(path.join("f.txt"), "edit\n").unwrap(),
            "untracked" => std::fs::write(path.join("new.txt"), "x").unwrap(),
            "secret" => {
                std::fs::write(path.join(".gitignore"), ".env*\n").unwrap();
                git(&path, &["add", ".gitignore"]);
                git(&path, &["commit", "-qm", "ignore"]);
                git(&path, &["push", "-q", "origin", "HEAD"]);
                std::fs::write(path.join(".env.local"), "S=1").unwrap();
            }
            _ => {
                git(
                    &path,
                    &["commit", "-q", "--allow-empty", "-m", "local only"],
                );
            }
        }
        let r = remove(&b.base, id, NOTHING_RUNS).await.unwrap();
        assert_eq!(r["kept"], reason, "{what}");
        assert!(path.exists(), "{what}: nothing deleted");
        assert!(
            registry::load_at(&registry::path_in(&b.base))
                .unwrap()
                .iter()
                .any(|e| e.id == id),
            "{what}: still registered"
        );
    }
}

#[tokio::test]
async fn remove_never_touches_a_main_checkout_or_an_unknown_id() {
    let b = sandbox();
    assert!(
        String::from(remove(&b.base, &b.id, NOTHING_RUNS).await.unwrap_err())
            .contains("main checkout")
    );
    assert!(
        String::from(remove(&b.base, "nope", NOTHING_RUNS).await.unwrap_err())
            .contains("unknown worktree")
    );
    assert!(b.repo.join("f.txt").is_file());
}

#[tokio::test]
async fn remove_runs_the_archive_hook_before_deleting() {
    let b = sandbox();
    let marker = b.repo.parent().unwrap().join("archived.txt");
    std::fs::write(
        b.repo.join("atlas.yaml"),
        format!(
            "name: shop\nservices:\n  api: {{ command: 'true' }}\nworktree:\n  archive: 'cp f.txt {}'\n",
            marker.display()
        ),
    )
    .unwrap();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("arch".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    remove(&b.base, v["worktree"]["id"].as_str().unwrap(), NOTHING_RUNS)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        "base\n",
        "archive ran inside the worktree"
    );
}

#[tokio::test]
async fn dir_of_resolves_worktrees_and_repos_but_not_strangers() {
    let b = sandbox();
    let v = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("d".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let wt = PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    assert_eq!(
        dir_of(&b.base, v["worktree"]["id"].as_str().unwrap()).unwrap(),
        wt
    );
    assert_eq!(dir_of(&b.base, &b.id).unwrap(), b.repo);
    assert!(dir_of(&b.base, "/etc").is_err(), "an id, never a path");
    let _ = &b.remote;
}

/// SSH checkouts belong to the desktop: hostd neither lists nor removes them.
#[tokio::test]
async fn ssh_entries_are_invisible_to_hostd() {
    let b = sandbox();
    let mut all = registry::load_at(&registry::path_in(&b.base)).unwrap();
    all.push(Entry {
        id: "rem".into(),
        root: "/srv/x".into(),
        pinned: false,
        added: "x".into(),
        parent: Some(b.id.clone()),
        port_offset: 100,
        branch: Some("b".into()),
        host: Some("ssh:box".into()),
        identity: None,
        project: false,
        order: None,
    });
    std::fs::write(
        registry::path_in(&b.base),
        serde_json::to_string(&all).unwrap(),
    )
    .unwrap();
    assert_eq!(
        list(&b.base, &b.id).await.unwrap()["worktrees"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(remove(&b.base, "rem", NOTHING_RUNS).await.is_err());
    assert!(dir_of(&b.base, "rem").is_err());
}

/// The phone parses these payloads (`apps/mobile/test/worktree_test.dart`): they are the REAL output of `list`
/// and `create` on a real repo, with the temp paths and the registry hashes pinned. `ATLAS_UPDATE_FIXTURES=1`
/// rewrites them.
#[tokio::test]
async fn the_phone_fixtures_are_the_real_payloads() {
    let b = sandbox();
    let made = create(
        &b.base,
        &b.id,
        CreateReq {
            name: Some("phone task".into()),
            base: None,
        },
    )
    .await
    .unwrap();
    let wt_id = made["worktree"]["id"].as_str().unwrap().to_string();
    let tmp_root = b.repo.parent().unwrap().to_string_lossy().into_owned();
    let pin = |v: &Value| {
        serde_json::to_string_pretty(v)
            .unwrap()
            .replace(&b.id, "repo0000000a")
            .replace(&wt_id, "wt00000000b1")
            .replace(&tmp_root, "/Users/me")
    };
    std::fs::write(
        PathBuf::from(made["worktree"]["path"].as_str().unwrap()).join("new.txt"),
        "x",
    )
    .unwrap();
    let listed = list(&b.base, &b.id).await.unwrap();
    for (name, v) in [
        ("worktree_create.json", &made),
        ("worktree_list.json", &listed),
    ] {
        let text = pin(v);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/mobile/test/fixtures")
            .join(name);
        if std::env::var_os("ATLAS_UPDATE_FIXTURES").is_some() {
            std::fs::write(&fixture, format!("{text}\n")).unwrap();
        }
        let want: Value =
            serde_json::from_str(&std::fs::read_to_string(&fixture).unwrap_or_default())
                .unwrap_or(Value::Null);
        assert_eq!(
            want,
            serde_json::from_str::<Value>(&text).unwrap(),
            "{name} changed shape: rerun with ATLAS_UPDATE_FIXTURES=1 and update the phone"
        );
    }
}

#[tokio::test]
async fn a_repository_of_the_same_name_elsewhere_gets_a_folder_of_its_own() {
    let a = sandbox();
    let b = sandbox();
    // The second repository, with the first one's worktree folder.
    std::fs::copy(
        a.base.join("desktop/settings.json"),
        b.base.join("desktop/settings.json"),
    )
    .unwrap();
    let req = || CreateReq {
        name: Some("x".into()),
        base: None,
    };
    let first = create(&a.base, &a.id, req()).await.unwrap();
    let second = create(&b.base, &b.id, req()).await.unwrap();
    let path = |v: &Value| PathBuf::from(v["worktree"]["path"].as_str().unwrap());
    let folder = |v: &Value| {
        path(v)
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(folder(&first), "shop");
    assert!(folder(&second).starts_with("shop-"), "{}", folder(&second));
    assert_eq!(path(&second).file_name().unwrap(), "x");
}

/// With no setting the folder is `~/.atlas/worktrees/<repo>`.
#[test]
fn with_no_setting_worktrees_go_under_atlas_home() {
    assert_eq!(
        parent_for(&serde_json::Map::new(), Path::new("/nowhere/never-a-repo")),
        atlas_core::paths::atlas_home().join("worktrees/never-a-repo")
    );
}

/// The desktop calls these same functions (`worktree/create.rs`), so one layout rules both: the settings
/// the desktop's Settings writes decide the folder, and the hook env keeps the names `atlas.yaml` hooks use.
#[test]
fn layout_settings_and_hook_env_are_the_ones_the_desktop_uses() {
    let none = serde_json::Map::new();
    assert_eq!(
        workspace_dir(&none),
        atlas_core::paths::atlas_home().join("worktrees")
    );
    let mut s = serde_json::Map::new();
    s.insert("workspaceDir".into(), json!("/w"));
    s.insert("empty".into(), json!(""));
    assert_eq!(workspace_dir(&s), PathBuf::from("/w"));
    assert_eq!(setting(&s, "workspaceDir").as_deref(), Some("/w"));
    assert_eq!(setting(&s, "empty"), None, "blank means unset");
    let env = hook_env(Path::new("/r"), Path::new("/w/x"), "x", 300);
    assert_eq!(
        env.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "ATLAS_PORT_OFFSET",
            "ATLAS_ROOT_PATH",
            "ATLAS_WORKSPACE_NAME",
            "ATLAS_WORKTREE_PATH"
        ]
    );
    assert_eq!(env["ATLAS_PORT_OFFSET"], "300");
}
