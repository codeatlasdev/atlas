//! The "Done when" of `atlas work` (#1494) against real repositories: a bare `origin`, a sandboxed `~/.atlas`, no `gh`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use super::clean::Out;
use super::repo::{Caller, Ctx, Gh, Refusal, Repo};
use super::{adopt, done, gc, journal, new, save};

pub(super) fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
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

pub(super) fn identify(repo: &Path) {
    for (k, v) in [
        ("user.name", "Ada"),
        ("user.email", "a@b"),
        ("commit.gpgsign", "false"),
    ] {
        git(repo, &["config", k, v]);
    }
}

pub(super) fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn no_gh() -> Gh {
    Box::new(|_| {
        Box::pin(async {
            Ok(Out {
                code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        })
    })
}

pub(super) struct World {
    _tmp: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) repo: PathBuf,
    pub(super) ctx: Ctx,
}

fn ctx_at(base: PathBuf, workspace: &Path) -> Ctx {
    std::fs::create_dir_all(base.join("desktop")).unwrap();
    std::fs::write(
        base.join("desktop/settings.json"),
        json!({"workspaceDir": workspace, "branchPrefix": "none"}).to_string(),
    )
    .unwrap();
    Ctx {
        base,
        caller: Caller {
            session: None,
            agent: false,
            user: "ada".into(),
        },
        gh: no_gh(),
    }
}

pub(super) fn world() -> World {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let repo = root.join("shop");
    std::fs::create_dir_all(&repo).unwrap();
    git(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&repo, &["init", "-q", "-b", "main"]);
    identify(&repo);
    write(
        &repo,
        ".gitignore",
        ".env*\n*.local\nnode_modules/\ncache/\n.wrangler/\ndist/\nbuild/\ncoverage/\n.logs/\n",
    );
    write(&repo, "kept.txt", "base\n");
    write(&repo, "gone.txt", "base\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    let origin = root.join("origin.git");
    git(
        &repo,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["remote", "set-head", "origin", "main"]);
    let ctx = ctx_at(root.join("home/.atlas"), &root.join("worktrees"));
    World {
        _tmp: tmp,
        root,
        repo,
        ctx,
    }
}

impl World {
    pub(super) async fn open(&self) -> Repo {
        Repo::open(&self.repo).await.unwrap()
    }

    pub(super) async fn make(&self, name: &str) -> PathBuf {
        let repo = self.open().await;
        let made = new::new(
            &self.ctx,
            &repo,
            new::New {
                name,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        PathBuf::from(made.path)
    }

    pub(super) async fn done(&self, name: &str) -> Result<done::Done, Refusal> {
        done::done(&self.ctx, &self.open().await, name, false).await
    }

    pub(super) async fn refused(&self, name: &str, wt: &Path) -> &'static str {
        let e = self.done(name).await.unwrap_err();
        assert!(wt.join("kept.txt").is_file(), "nothing removed");
        e.code
    }

    pub(super) async fn save(&self, name: &str) -> save::Saved {
        let repo = self.open().await;
        save::save(repo.get(name).unwrap(), false, false)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn new_registers_an_unknown_repository_locks_for_the_caller_and_answers_the_same_one_again() {
    let w = world();
    let wt = w.make("fix").await;
    assert_eq!(wt, w.root.join("worktrees/shop/fix"));
    assert!(git(&w.repo, &["worktree", "list", "--porcelain"]).contains("locked human:ada fix"));
    let repo = w.open().await;
    let again = new::new(
        &w.ctx,
        &repo,
        new::New {
            name: "fix",
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!((PathBuf::from(again.path), again.created), (wt, false));
    let rows = super::repo::ls(&w.ctx.base, &repo).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[1]["known"].clone(), rows[1]["port_offset"].clone()),
        (json!(true), json!(100))
    );
}

#[tokio::test]
async fn a_saved_worktree_comes_back_with_the_same_tree_on_a_fresh_clone() {
    let w = world();
    let wt = w.make("feat/x").await;
    write(&wt, "kept.txt", "changed\n");
    write(&wt, "new.txt", "new\n");
    std::fs::remove_file(wt.join("gone.txt")).unwrap();
    write(&wt, ".env.local", "SECRET");
    let index = std::fs::read(
        git(&wt, &["rev-parse", "--absolute-git-dir"])
            .trim()
            .to_string()
            + "/index",
    )
    .unwrap();
    let before = git(&wt, &["status", "--porcelain"]);

    let saved = w.save("feat/x").await;
    assert_eq!(saved.reference, "refs/heads/backup/feat/x");
    assert_eq!(saved.not_sent, [".env.local"]);
    assert_eq!(git(&wt, &["status", "--porcelain"]), before);
    assert_eq!(
        std::fs::read(
            git(&wt, &["rev-parse", "--absolute-git-dir"])
                .trim()
                .to_string()
                + "/index"
        )
        .unwrap(),
        index,
        "the index did not move"
    );
    let sent = git(
        &w.root.join("origin.git"),
        &["ls-tree", "-r", "--name-only", "backup/feat/x"],
    );
    assert!(
        !sent.contains(".env.local") && sent.contains("new.txt"),
        "{sent}"
    );
    assert_eq!(
        w.save("feat/x").await.commit,
        saved.commit,
        "saving again changes nothing"
    );

    std::fs::remove_dir_all(&wt).unwrap();
    let clone = w.root.join("fresh/shop");
    git(&w.root, &["clone", "-q", "origin.git", "fresh/shop"]);
    identify(&clone);
    let ctx = ctx_at(w.root.join("other/.atlas"), &w.root.join("other/worktrees"));
    let repo = Repo::open(&clone).await.unwrap();
    let back = journal::restore(&ctx, &repo, "feat/x", false)
        .await
        .unwrap();
    let back_dir = PathBuf::from(&back.path);
    assert_eq!(back.from, "backup");
    assert_eq!(save::snapshot(&back_dir).await.unwrap().tree, saved.tree);
    assert!(!back_dir.join("gone.txt").exists());
    assert_eq!(
        std::fs::read_to_string(back_dir.join("new.txt")).unwrap(),
        "new\n"
    );
}

#[tokio::test]
async fn done_refuses_an_untracked_file() {
    let w = world();
    let wt = w.make("a").await;
    write(&wt, "new.txt", "x");
    assert_eq!(w.refused("a", &wt).await, "wt.untracked");
}

#[tokio::test]
async fn done_refuses_an_unpushed_commit() {
    let w = world();
    let wt = w.make("a").await;
    write(&wt, "kept.txt", "work\n");
    git(&wt, &["commit", "-qam", "work"]);
    assert_eq!(w.refused("a", &wt).await, "wt.unpushed");
}

#[tokio::test]
async fn done_refuses_an_env_file_even_after_a_save() {
    let w = world();
    let wt = w.make("a").await;
    write(&wt, "apps/api/.env", "SECRET");
    w.save("a").await;
    assert_eq!(w.refused("a", &wt).await, "wt.env");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn done_refuses_a_process_inside() {
    let w = world();
    let wt = w.make("a").await;
    let mut child = Command::new("cat")
        .current_dir(&wt)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let code = w.refused("a", &wt).await;
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(code, "wt.process");
}

#[tokio::test]
async fn done_refuses_another_owners_lock() {
    let w = world();
    let wt = w.make("a").await;
    let path = wt.to_string_lossy().into_owned();
    git(&w.repo, &["worktree", "unlock", &path]);
    git(
        &w.repo,
        &["worktree", "lock", "--reason", "owner=session:x", &path],
    );
    assert_eq!(w.refused("a", &wt).await, "wt.locked");
}

#[tokio::test]
async fn done_then_restore_gives_back_every_byte() {
    let w = world();
    let wt = w.make("a").await;
    write(&wt, "kept.txt", "changed\r\n");
    write(&wt, "new.txt", "new");
    std::fs::remove_file(wt.join("gone.txt")).unwrap();
    write(&wt, "notes.local", "only here");
    write(&wt, "cache/deep/blob", "\u{1}\u{2}");
    write(&wt, "node_modules/x/index.js", "rebuildable");
    let tree = save::snapshot(&wt).await.unwrap().tree;
    w.save("a").await;

    let out = w.done("a").await.unwrap();
    assert_eq!(out.proof, done::Proof::Saved);
    assert!(!wt.exists());
    assert!(
        git(&w.repo, &["branch", "--list", "a"]).contains('a'),
        "the branch stays"
    );

    let repo = w.open().await;
    let back = journal::restore(&w.ctx, &repo, "a", false).await.unwrap();
    assert_eq!(
        (back.from, PathBuf::from(&back.path)),
        ("journal", wt.clone())
    );
    for (rel, text) in [
        ("kept.txt", "changed\r\n"),
        ("new.txt", "new"),
        ("notes.local", "only here"),
        ("cache/deep/blob", "\u{1}\u{2}"),
    ] {
        assert_eq!(
            std::fs::read_to_string(wt.join(rel)).unwrap(),
            text,
            "{rel}"
        );
    }
    assert!(!wt.join("gone.txt").exists());
    assert_eq!(save::snapshot(&wt).await.unwrap().tree, tree);
}

#[tokio::test]
async fn gc_changes_nothing_without_apply_and_removes_only_what_landed() {
    let w = world();
    let landed = w.make("landed").await;
    write(&landed, "kept.txt", "landed\n");
    git(&landed, &["commit", "-qam", "work"]);
    git(&landed, &["push", "-q", "origin", "HEAD:main"]);
    let idle = w.make("idle").await;
    write(&idle, "node_modules/x/index.js", "x");
    write(&idle, "new.txt", "work in progress");

    let repo = w.open().await;
    git(&w.repo, &["fetch", "-q", "origin"]);
    let rows = gc::gc(
        &w.ctx,
        &repo,
        false,
        std::time::Duration::ZERO,
        None,
        &|_| {},
    )
    .await
    .unwrap();
    let seen: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.action)).collect();
    assert_eq!(
        seen,
        [("landed", gc::Action::Remove), ("idle", gc::Action::Trim)]
    );
    assert!(landed.is_dir() && idle.join("node_modules/x/index.js").is_file());

    gc::gc(
        &w.ctx,
        &repo,
        true,
        std::time::Duration::ZERO,
        None,
        &|_| {},
    )
    .await
    .unwrap();
    assert!(!landed.exists());
    assert!(!idle.join("node_modules").exists());
    assert!(idle.join("new.txt").is_file());
}

#[tokio::test]
async fn adopt_moves_a_worktree_made_elsewhere_into_the_home() {
    let w = world();
    let outside = w.root.join("shop-wt-old");
    git(
        &w.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "old",
            &outside.to_string_lossy(),
        ],
    );
    let repo = w.open().await;
    let (_, rows) = adopt::adopt(&w.ctx, &repo, true, false).await.unwrap();
    assert!(!rows[0].moved && outside.is_dir());
    let (_, rows) = adopt::adopt(&w.ctx, &repo, false, false).await.unwrap();
    assert!(rows[0].moved, "{:?}", rows[0].reasons);
    assert!(w.root.join("worktrees/shop/old/kept.txt").is_file());
}

/// A branch that went in inside one batch pull request: never on the remote under its own name, and git sees unmerged
/// commits. The merged head that contains it is the proof, for `done` and for `gc`.
#[tokio::test]
async fn a_branch_inside_a_merged_batch_is_done() {
    let mut w = world();
    let part = w.make("part").await;
    let fresh = w.make("fresh").await;
    write(&part, "kept.txt", "part\n");
    git(&part, &["commit", "-qam", "part"]);
    let batch = w.make("batch").await;
    git(&batch, &["merge", "-q", "--no-edit", "part"]);
    write(&batch, "kept.txt", "fixed in the batch\n");
    git(&batch, &["commit", "-qam", "batch"]);
    let head = git(&batch, &["rev-parse", "HEAD"]).trim().to_string();
    git(&w.repo, &["merge", "-q", "--squash", "batch"]);
    git(&w.repo, &["commit", "-qm", "batch"]);
    write(&w.repo, "kept.txt", "changed again\n");
    git(&w.repo, &["commit", "-qam", "later"]);
    git(&w.repo, &["push", "-q", "origin", "main"]);
    assert_eq!(w.done("part").await.unwrap_err().code, "wt.unpushed");

    let merged =
        json!([{"headRefName": "batch", "headRefOid": head, "baseRefName": "main"}]).to_string();
    w.ctx.gh = Box::new(move |args| {
        let (code, stdout) = match (args[1].as_str(), args.contains(&"merged".into())) {
            ("list", true) => (0, merged.clone()),
            ("list", false) => (0, "[]".into()),
            _ => (1, String::new()),
        };
        Box::pin(async move {
            Ok(Out {
                code: Some(code),
                stdout,
                stderr: String::new(),
            })
        })
    });
    let repo = w.open().await;
    let rows = gc::gc(
        &w.ctx,
        &repo,
        false,
        std::time::Duration::from_secs(3600),
        None,
        &|_| {},
    )
    .await
    .unwrap();
    let action = |name: &str| rows.iter().find(|r| r.name == name).unwrap().action;
    assert_eq!(action("part"), gc::Action::Remove);
    // In the history of the batch too, but it has nothing of its own to have landed.
    assert_eq!(action("fresh"), gc::Action::Keep);
    assert!(fresh.is_dir());
    let gone = w.done("part").await.unwrap();
    assert_eq!(gone.proof, done::Proof::MergedPr);
    assert!(!part.exists());
}
