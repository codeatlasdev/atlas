//! When may a worktree be removed without losing work (#58 auto clean up), as one rule shared by the
//! desktop (`worktree_auto_remove`) and hostd (`worktree_remove` for the phone). Generic over a [`Run`]
//! so the tests drive it against real temp repos.

use std::future::Future;
use std::pin::Pin;

use atlas_core::progress::Coded;
use atlas_core::worktree_lock::{Lock, locked, reason_in};

/// The future of one git invocation. Owned: nothing borrows the caller.
pub type Fut = Pin<Box<dyn Future<Output = Result<Out, String>> + Send>>;
/// Runs `git <args>` in a worktree.
pub type Run<'a> = &'a (dyn Fn(Vec<String>) -> Fut + Send + Sync);

pub struct Out {
    pub code: Option<i64>,
    pub stdout: String,
    pub stderr: String,
}

async fn git(run: Run<'_>, args: &[&str]) -> Result<Out, String> {
    run(args.iter().map(|s| s.to_string()).collect()).await
}

/// stdout of a git command that must succeed.
async fn ok(run: Run<'_>, args: &[&str]) -> Result<String, String> {
    let o = git(run, args).await?;
    if o.code == Some(0) {
        Ok(o.stdout)
    } else {
        Err(format!("git {}: {}", args.join(" "), o.stderr.trim()))
    }
}

/// Head sha of the branch's PR when `gh` says it is MERGED; `None` for anything else (open, closed, no PR, no gh).
pub async fn merged_head(gh: Run<'_>, branch: &str) -> Option<String> {
    let o = git(gh, &["pr", "view", branch, "--json", "state,headRefOid"])
        .await
        .ok()?;
    if o.code != Some(0) {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&o.stdout).ok()?;
    let sha = v["headRefOid"].as_str()?;
    (v["state"] == "MERGED" && sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| sha.to_string())
}

/// Why auto clean up must keep this worktree (`"dirty"`, `"secrets"`, `"unpushed"`), or `None` when removing it
/// loses nothing. Gitignored `.env*` files count as work: `git worktree remove` deletes ignored files silently.
/// `pushed` is the head sha of a merged PR: commits up to it are on GitHub even if the remote branch is gone.
/// Commits the main checkout has too are not this worktree's work, pushed or not.
/// Anything git cannot answer (an unknown tip) counts as unpushed.
pub async fn keep_reason(
    run: Run<'_>,
    pushed: Option<&str>,
) -> Result<Option<&'static str>, String> {
    if pushed.is_some_and(|t| t.len() != 40 || !t.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("the PR head is not a commit sha".into());
    }
    if !ok(
        run,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=all",
        ],
    )
    .await?
    .trim()
    .is_empty()
    {
        return Ok(Some("dirty"));
    }
    let env = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--",
        ":(glob).env*",
        ":(glob)**/.env*",
    ];
    if !ok(run, &env).await?.trim().is_empty() {
        return Ok(Some("secrets"));
    }
    let mut args = vec!["rev-list", "--count", "HEAD", "--not", "--remotes"];
    args.extend(pushed);
    if none(&git(run, &args).await?) {
        return Ok(None);
    }
    // In the main checkout itself that comparison would be with itself, and always empty.
    let dirs = ok(run, &["rev-parse", "--git-dir", "--git-common-dir"]).await?;
    let mut dirs = dirs.lines();
    if dirs.next() != dirs.next() {
        args.push("main-worktree/HEAD");
        if none(&git(run, &args).await?) {
            return Ok(None);
        }
    }
    Ok(Some("unpushed"))
}

/// `rev-list --count` answered, and found no commit.
fn none(o: &Out) -> bool {
    o.code == Some(0) && o.stdout.trim() == "0"
}

/// Where a new worktree's branch comes from.
pub enum AddFrom<'a> {
    /// The local branch exists: check it out.
    Branch,
    /// Only `origin/<branch>` exists: a local branch tracking it.
    Remote(&'a str),
    /// A new branch (no upstream) from this ref.
    Base(&'a str),
}

/// `git worktree add` for a worktree Atlas creates, locked with `reason` (`owner=app:atlas <name>`) from the
/// start, so there is no moment when somebody else's `git worktree remove --force` would win. `in_root` runs git in
/// the repository.
pub async fn add(
    in_root: Run<'_>,
    reason: &str,
    dir: &str,
    branch: &str,
    from: AddFrom<'_>,
) -> Result<(), String> {
    // All cores write the checkout: half the time of git's default on a large tree.
    let mut args = vec![
        "-c",
        "checkout.workers=0",
        "worktree",
        "add",
        "--lock",
        "--reason",
        reason,
    ];
    match from {
        AddFrom::Branch => args.extend([dir, branch]),
        AddFrom::Remote(r) => args.extend(["--track", "-b", branch, dir, r]),
        AddFrom::Base(b) => args.extend(["--no-track", "-b", branch, dir, b]),
    }
    ok(in_root, &args).await.map(|_| ())
}

/// Who holds the lock of the worktree `in_wt` runs in (a `git` runner whose cwd is that worktree).
pub async fn lock_of(in_wt: Run<'_>) -> Result<Lock, String> {
    let top = ok(in_wt, &["rev-parse", "--show-toplevel"]).await?;
    let list = ok(in_wt, &["worktree", "list", "--porcelain"]).await?;
    Ok(Lock::of(reason_in(&list, top.trim()).as_deref()))
}

/// Why [`remove`] did not remove: another owner's lock (coded, with the reason), or git's own refusal.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    Locked(Coded),
    Git(String),
}

impl From<Refused> for String {
    fn from(r: Refused) -> Self {
        match r {
            Refused::Locked(c) => c.message,
            Refused::Git(e) => e,
        }
    }
}

/// `git worktree remove [--force] <wt>` for a worktree Atlas manages. `in_wt` runs git inside it, `in_root` in the
/// repository that owns it. Atlas's own lock (`owner=app:atlas`) is released for the removal and put back when git
/// refuses it (a dirty tree without `force`); a worktree locked by anyone else is never touched: the refusal is
/// [`Refused::Locked`] and carries the reason. A worktree created before Atlas locked its trees is simply unlocked.
pub async fn remove(
    in_wt: Run<'_>,
    in_root: Run<'_>,
    wt: &str,
    force: bool,
) -> Result<(), Refused> {
    let held = match lock_of(in_wt).await.map_err(Refused::Git)? {
        Lock::Other(reason) => return Err(Refused::Locked(locked(wt, &reason))),
        Lock::App(reason) => {
            ok(in_root, &["worktree", "unlock", wt])
                .await
                .map_err(Refused::Git)?;
            Some(reason)
        }
        Lock::Free => None,
    };
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(wt);
    match ok(in_root, &args).await {
        Ok(_) => Ok(()),
        Err(e) => {
            if let Some(reason) = held {
                let _ = ok(in_root, &["worktree", "lock", "--reason", &reason, wt]).await;
            }
            Err(Refused::Git(e))
        }
    }
}

/// A worktree whose directory is gone: release Atlas's own lock on it so `git worktree prune` (which skips locked
/// entries) can drop git's record. Another owner's lock stays: prune leaves it, and it is theirs.
pub async fn prune_missing(in_root: Run<'_>, wt: &str) -> Result<(), String> {
    let list = ok(in_root, &["worktree", "list", "--porcelain"]).await?;
    if matches!(Lock::of(reason_in(&list, wt).as_deref()), Lock::App(_)) {
        ok(in_root, &["worktree", "unlock", wt]).await?;
    }
    let _ = ok(in_root, &["worktree", "prune"]).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    struct Repo {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
    }

    fn git_in(dir: &Path, args: &[&str]) -> Out {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.email=a@b",
                "-c",
                "user.name=n",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .unwrap();
        Out {
            code: o.status.code().map(i64::from),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let o = git_in(dir, args);
        assert_eq!(o.code, Some(0), "git {args:?}: {}", o.stderr);
        o.stdout
    }

    impl Repo {
        fn new() -> Repo {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("repo");
            std::fs::create_dir(&dir).unwrap();
            sh(&dir, &["init", "-q", "."]);
            std::fs::write(dir.join("f.txt"), "base\n").unwrap();
            sh(&dir, &["add", "."]);
            sh(&dir, &["commit", "-qm", "base"]);
            Repo { _tmp: tmp, dir }
        }
        fn git(&self, args: &[&str]) -> String {
            sh(&self.dir, args)
        }
    }

    fn runner(dir: PathBuf) -> impl Fn(Vec<String>) -> Fut + Send + Sync {
        move |args| {
            let dir = dir.clone();
            Box::pin(async move {
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                Ok(git_in(&dir, &a))
            })
        }
    }

    fn block<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    // #58 auto clean up: a worktree is only removed when nothing in it would be lost. Dirty (tracked or untracked)
    // and commits on no remote are kept; a merged PR whose head the local branch matches is safe even after the
    // remote branch was deleted (squash merge + fetch --prune), which `--remotes` alone would call unpushed.
    #[test]
    fn auto_clean_keeps_dirty_and_unpushed_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        sh(tmp.path(), &["init", "-q", "--bare", "remote.git"]);
        let r = Repo::new();
        r.git(&["remote", "add", "origin", &remote.to_string_lossy()]);
        r.git(&["push", "-q", "origin", "HEAD:refs/heads/main"]);
        r.git(&["fetch", "-q", "origin"]);
        let run = runner(r.dir.clone());
        assert_eq!(block(keep_reason(&run, None)), Ok(None), "clean and pushed");

        // Gitignored secrets are not in `status` and `git worktree remove` deletes them: a `.env` anywhere keeps it.
        std::fs::write(r.dir.join(".gitignore"), ".env*\nbuild/\n").unwrap();
        r.git(&["add", ".gitignore"]);
        r.git(&["commit", "-qm", "ignore"]);
        r.git(&["push", "-q", "origin", "HEAD:refs/heads/main"]);
        r.git(&["fetch", "-q", "origin"]);
        std::fs::create_dir_all(r.dir.join("build/app")).unwrap();
        std::fs::write(r.dir.join("build/app/out.js"), "x").unwrap();
        assert_eq!(
            block(keep_reason(&run, None)),
            Ok(None),
            "build output is disposable"
        );
        std::fs::create_dir_all(r.dir.join("apps/api")).unwrap();
        std::fs::write(r.dir.join("apps/api/.env.local"), "SECRET=1").unwrap();
        assert_eq!(
            block(keep_reason(&run, None)),
            Ok(Some("secrets")),
            "nested .env.local"
        );
        std::fs::remove_dir_all(r.dir.join("apps")).unwrap();

        std::fs::write(r.dir.join("new.txt"), "x").unwrap();
        assert_eq!(
            block(keep_reason(&run, None)),
            Ok(Some("dirty")),
            "untracked file"
        );
        std::fs::remove_file(r.dir.join("new.txt")).unwrap();
        std::fs::write(r.dir.join("f.txt"), "edit\n").unwrap();
        assert_eq!(
            block(keep_reason(&run, None)),
            Ok(Some("dirty")),
            "tracked edit"
        );

        r.git(&["commit", "-qam", "local only"]);
        assert_eq!(block(keep_reason(&run, None)), Ok(Some("unpushed")));
        let tip = r.git(&["rev-parse", "HEAD"]).trim().to_string();
        assert_eq!(
            block(keep_reason(&run, Some(&tip))),
            Ok(None),
            "HEAD is the merged PR head"
        );

        r.git(&["commit", "-q", "--allow-empty", "-m", "after the PR"]);
        assert_eq!(
            block(keep_reason(&run, Some(&tip))),
            Ok(Some("unpushed")),
            "work after the merged head"
        );
        assert!(
            block(keep_reason(&run, Some("--all"))).is_err(),
            "a tip is a sha, never an option"
        );
        assert_eq!(
            block(keep_reason(&run, Some(&"0".repeat(40)))),
            Ok(Some("unpushed")),
            "unknown tip"
        );
    }

    /// A real linked worktree of `r`, locked with `reason` (none: unlocked), in a sibling temp dir.
    fn linked(r: &Repo, name: &str, reason: Option<&str>) -> PathBuf {
        let wt = r.dir.parent().unwrap().join(name);
        let wt_s = wt.to_string_lossy().into_owned();
        let mut args = vec!["worktree", "add", "-q"];
        if let Some(reason) = reason {
            args.extend(["--lock", "--reason", reason]);
        }
        args.extend(["-b", name, &wt_s]);
        r.git(&args);
        // The path git prints: macOS temp dirs are symlinks; on Windows `canonicalize` is a `\\?\` path git never prints.
        if cfg!(windows) {
            wt
        } else {
            wt.canonicalize().unwrap()
        }
    }

    // A copy just made in a repository with no remote, or from a `main` that is ahead of it, said "unpushed commits" with
    // none of its own, and the button that removes the empty ones never offered it.
    #[test]
    fn commits_the_main_checkout_has_too_are_not_work_of_the_copy() {
        let r = Repo::new();
        let wt = linked(&r, "copy", None);
        let run = runner(wt.clone());
        assert_eq!(block(keep_reason(&run, None)), Ok(None), "no commit yet");

        r.git(&["commit", "-q", "--allow-empty", "-m", "main goes on"]);
        assert_eq!(
            block(keep_reason(&run, None)),
            Ok(None),
            "behind the main checkout"
        );

        sh(&wt, &["commit", "-q", "--allow-empty", "-m", "of the copy"]);
        assert_eq!(block(keep_reason(&run, None)), Ok(Some("unpushed")));

        // Another copy on the same commit does not make it safe: each would be called empty because of the other.
        r.git(&["branch", "twin", "copy"]);
        assert_eq!(block(keep_reason(&run, None)), Ok(Some("unpushed")));
    }

    // Both creators (hostd and the desktop) add through `add`: each way a branch can come is locked from the start.
    #[test]
    fn a_worktree_atlas_adds_is_locked_in_each_of_the_three_ways() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        sh(tmp.path(), &["init", "-q", "--bare", "remote.git"]);
        let r = Repo::new();
        r.git(&["remote", "add", "origin", &remote.to_string_lossy()]);
        r.git(&[
            "push",
            "-q",
            "origin",
            "HEAD:refs/heads/main",
            "HEAD:refs/heads/up",
        ]);
        r.git(&["fetch", "-q", "origin"]);
        r.git(&["branch", "local"]);
        let root = runner(r.dir.clone());
        let parent = r.dir.parent().unwrap().to_path_buf();
        let cases = [
            ("local", AddFrom::Branch),
            ("up", AddFrom::Remote("origin/up")),
            ("fresh", AddFrom::Base("origin/main")),
        ];
        for (name, from) in cases {
            let dir = parent.join(name);
            let dir_s = dir.to_string_lossy().into_owned();
            let reason = atlas_core::worktree_lock::reason_for_app(name);
            block(add(&root, &reason, &dir_s, name, from)).unwrap();
            let in_wt = runner(dir.clone());
            assert_eq!(
                block(lock_of(&in_wt)),
                Ok(Lock::App(format!("owner=app:atlas {name}"))),
                "{name}"
            );
            let forced = git_in(&r.dir, &["worktree", "remove", "--force", &dir_s]);
            assert_ne!(
                forced.code,
                Some(0),
                "{name}: git's forced removal is refused"
            );
            assert!(forced.stderr.contains("locked"), "{}", forced.stderr);
            assert!(dir.exists(), "{name}");
            assert_eq!(
                block(remove(&in_wt, &root, &dir_s, false)),
                Ok(()),
                "{name}"
            );
            assert!(!dir.exists(), "{name}: Atlas's own removal works");
        }
    }

    // The lock is what stops `git worktree remove --force` (and an agent's loop of them) on a tree in use; Atlas's own
    // removal must still work, on its own locks only.
    #[test]
    fn atlas_removes_its_own_locked_worktree_and_nobody_elses() {
        let r = Repo::new();
        let root = runner(r.dir.clone());

        let mine = linked(&r, "mine", Some("owner=app:atlas mine"));
        let (mine_s, in_mine) = (mine.to_string_lossy().into_owned(), runner(mine.clone()));
        assert_eq!(
            block(lock_of(&in_mine)),
            Ok(Lock::App("owner=app:atlas mine".into()))
        );
        assert_ne!(
            git_in(&r.dir, &["worktree", "remove", "--force", &mine_s]).code,
            Some(0)
        );
        assert!(
            mine.exists(),
            "git's own forced removal is refused by the lock"
        );
        assert_eq!(block(remove(&in_mine, &root, &mine_s, false)), Ok(()));
        assert!(!mine.exists());

        let theirs = linked(&r, "theirs", Some("owner=session:x doing a thing"));
        let (theirs_s, in_theirs) = (
            theirs.to_string_lossy().into_owned(),
            runner(theirs.clone()),
        );
        let Err(Refused::Locked(c)) = block(remove(&in_theirs, &root, &theirs_s, true)) else {
            panic!("another owner's lock must refuse, even with force");
        };
        assert_eq!(
            (c.code, c.args["owner"].as_str()),
            ("worktree.locked", Some("session:x"))
        );
        assert_eq!(c.args["reason"], "owner=session:x doing a thing");
        assert!(theirs.exists());
        assert_eq!(
            block(lock_of(&in_theirs)),
            Ok(Lock::Other("owner=session:x doing a thing".into())),
            "still locked by its owner"
        );

        let human = linked(&r, "human", Some("do not touch"));
        let in_human = runner(human.clone());
        assert!(matches!(
            block(remove(&in_human, &root, &human.to_string_lossy(), false)),
            Err(Refused::Locked(_))
        ));

        // A worktree made before Atlas locked its trees has no lock and keeps working.
        let old = linked(&r, "old", None);
        let in_old = runner(old.clone());
        assert_eq!(block(lock_of(&in_old)), Ok(Lock::Free));
        assert_eq!(
            block(remove(&in_old, &root, &old.to_string_lossy(), false)),
            Ok(())
        );
        assert!(!old.exists());
    }

    // Git refuses to remove a dirty tree without --force: the lock Atlas released for the attempt goes back.
    #[test]
    fn a_refused_removal_puts_atlas_lock_back() {
        let r = Repo::new();
        let root = runner(r.dir.clone());
        let wt = linked(&r, "dirty", Some("owner=app:atlas dirty"));
        std::fs::write(wt.join("new.txt"), "work").unwrap();
        let (wt_s, in_wt) = (wt.to_string_lossy().into_owned(), runner(wt.clone()));
        assert!(matches!(
            block(remove(&in_wt, &root, &wt_s, false)),
            Err(Refused::Git(_))
        ));
        assert_eq!(
            block(lock_of(&in_wt)),
            Ok(Lock::App("owner=app:atlas dirty".into()))
        );
        assert_eq!(block(remove(&in_wt, &root, &wt_s, true)), Ok(()));
        assert!(!wt.exists());
    }

    // A tree deleted from disk keeps git's record while it is locked; Atlas drops its own record, never another's.
    #[test]
    fn a_missing_worktree_of_atlas_is_pruned_and_another_owners_stays() {
        let r = Repo::new();
        let root = runner(r.dir.clone());
        let mine = linked(&r, "gone", Some("owner=app:atlas gone"));
        let theirs = linked(&r, "kept", Some("owner=session:x"));
        for p in [&mine, &theirs] {
            std::fs::remove_dir_all(p).unwrap();
        }
        let list = |r: &Repo| r.git(&["worktree", "list", "--porcelain"]);
        assert!(list(&r).contains("/gone"));
        block(prune_missing(&root, &mine.to_string_lossy())).unwrap();
        block(prune_missing(&root, &theirs.to_string_lossy())).unwrap();
        let after = list(&r);
        assert!(!after.contains("/gone"), "{after}");
        assert!(after.contains("/kept"), "{after}");
    }

    // #58: Rust reads the merged PR itself; the frontend only says "merged mode". Only a MERGED PR with a sha head is
    // trusted, so an open PR (or a caller passing HEAD's sha for an unmerged branch) can never mark commits pushed.
    #[test]
    fn merged_head_trusts_only_a_merged_pr_from_gh() {
        let sha = "a".repeat(40);
        let gh = |code: i64, out: String| {
            move |args: Vec<String>| -> Fut {
                // `merged_head` must ask for the branch's PR, nothing else (the runner prefixes `gh`).
                assert_eq!(args[..3], ["pr", "view", "feat"], "{args:?}");
                let out = out.clone();
                Box::pin(async move {
                    Ok(Out {
                        code: Some(code),
                        stdout: out,
                        stderr: String::new(),
                    })
                })
            }
        };
        let merged = gh(0, format!(r#"{{"state":"MERGED","headRefOid":"{sha}"}}"#));
        assert_eq!(block(merged_head(&merged, "feat")), Some(sha.clone()));
        let open = gh(0, format!(r#"{{"state":"OPEN","headRefOid":"{sha}"}}"#));
        assert_eq!(block(merged_head(&open, "feat")), None);
        let bad = gh(0, r#"{"state":"MERGED","headRefOid":"--all"}"#.into());
        assert_eq!(block(merged_head(&bad, "feat")), None);
        let none = gh(1, "no pull requests found".into());
        assert_eq!(block(merged_head(&none, "feat")), None);
    }
}
