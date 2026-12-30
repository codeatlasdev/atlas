//! `atlas work status` on real clones, with a `gh` that answers in gh's own shapes.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use super::*;

/// A primary checkout with an `origin`, its own HOME, and a `gh` that prints the files of `answers/`.
struct Repo {
    root: tempfile::TempDir,
    main: PathBuf,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("XDG_CONFIG_HOME")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn commit(dir: &Path, file: &str, text: &str) {
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-qm", file]);
}

impl Repo {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let at = atlas_core::paths::canonical(root.path()).unwrap();
        let origin = at.join("origin.git");
        std::fs::create_dir(&origin).unwrap();
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        let main = at.join("repo");
        std::fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(
            &main,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        commit(&main, "a.txt", "one\ntwo\n");
        git(&main, &["push", "-q", "-u", "origin", "main"]);
        std::fs::create_dir(at.join("answers")).unwrap();
        let gh = at.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\nd=$(dirname \"$0\")\n[ -f \"$d/down\" ] && { echo 'error connecting to api.github.com' >&2; exit 1; }\ncase \"$*\" in\n'pr list --state open'*) f=open ;;\n'pr list --state merged'*) f=merged ;;\n'run list'*) f=runs ;;\n'api '*) f=annotations ;;\nesac\ncat \"$d/answers/$f\" 2>/dev/null || echo '[]'\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { root, main }
    }

    fn at(&self) -> PathBuf {
        atlas_core::paths::canonical(self.root.path()).unwrap()
    }

    /// A worktree on a new branch from the first commit of main, locked for another session.
    fn tree(&self, name: &str) -> PathBuf {
        let dir = self.at().join(name);
        git(
            &self.main,
            &[
                "worktree",
                "add",
                "-q",
                "--lock",
                "--reason",
                "owner=session:0123456789 other",
                "-b",
                name,
                dir.to_str().unwrap(),
                "main",
            ],
        );
        dir
    }

    /// A worktree with one pushed commit that changes `file`.
    fn pushed(&self, name: &str, file: &str) -> (PathBuf, String) {
        let dir = self.tree(name);
        commit(&dir, file, &format!("{name}\n"));
        git(&dir, &["push", "-q", "-u", "origin", name]);
        let head = git(&dir, &["rev-parse", "HEAD"]);
        git(&self.main, &["worktree", "unlock", dir.to_str().unwrap()]);
        (dir, head)
    }

    fn answer(&self, what: &str, json: serde_json::Value) {
        std::fs::write(self.at().join("answers").join(what), json.to_string()).unwrap();
    }

    async fn status_as(&self, edit: impl FnOnce(&mut Options)) -> Document {
        let mut opts = Options::new(Ok(Vec::new()), Ok(Vec::new()));
        opts.gh = self.at().join("gh");
        opts.home = self.at();
        opts.caller = Caller {
            user: "me".into(),
            ..Caller::default()
        };
        edit(&mut opts);
        status(&self.main, opts).await.unwrap()
    }

    async fn status(&self) -> Document {
        self.status_as(|_| {}).await
    }
}

fn row<'a>(d: &'a Document, branch: &str) -> &'a Row {
    d.rows
        .iter()
        .find(|r| r.branch.as_deref() == Some(branch))
        .unwrap_or_else(|| panic!("no row {branch}"))
}

fn said<'a>(d: &'a Document, branch: &str) -> (&'a str, Option<&'a str>, bool) {
    let r = row(d, branch);
    (r.why_code, r.next.as_deref(), r.needs_person)
}

fn pr(
    number: u64,
    branch: &str,
    head: &str,
    draft: bool,
    checks: &[(&str, &str)],
) -> serde_json::Value {
    let checks: Vec<_> = checks
        .iter()
        .enumerate()
        .map(|(i, (name, end))| {
            serde_json::json!({
                "__typename": "CheckRun", "name": name,
                "status": if end.is_empty() { "IN_PROGRESS" } else { "COMPLETED" },
                "conclusion": end,
                "detailsUrl": format!("https://github.com/o/r/actions/runs/7/job/{i}"),
            })
        })
        .collect();
    serde_json::json!({
        "number": number, "url": "u", "headRefName": branch, "headRefOid": head, "isDraft": draft,
        "mergeable": "MERGEABLE", "isCrossRepository": false, "statusCheckRollup": checks,
    })
}

/// The rows of the table that git alone decides.
#[tokio::test]
async fn local_work_decides_before_github_does() {
    let r = Repo::new();
    r.tree("fresh");
    let free = r.tree("free");
    git(&r.main, &["worktree", "unlock", free.to_str().unwrap()]);
    let dirty = r.tree("dirty");
    std::fs::write(dirty.join("new.txt"), "x").unwrap();
    let squashed = r.tree("squashed");
    commit(&squashed, "s.txt", "done\n");
    let conflict = r.tree("conflict");
    commit(&conflict, "a.txt", "mine\n");
    let unpushed = r.tree("unpushed");
    commit(&unpushed, "u.txt", "u\n");
    let detached = r.tree("detached");
    commit(&detached, "d.txt", "d\n");
    git(&detached, &["checkout", "-q", "--detach"]);
    commit(&r.main, "a.txt", "theirs\n");
    commit(&r.main, "s.txt", "done\n");
    git(&r.main, &["push", "-q"]);

    let d = r.status().await;
    assert_eq!(said(&d, "main"), ("primary", None, false));
    assert_eq!(said(&d, "fresh"), ("no_commit", None, false));
    assert_eq!(
        said(&d, "free"),
        ("no_commit", Some("atlas work done free"), false)
    );
    assert_eq!(
        said(&d, "dirty"),
        ("uncommitted", Some("atlas work save dirty"), false)
    );
    assert_eq!(said(&d, "squashed"), ("landed", None, false));
    assert_eq!(
        row(&d, "conflict").conflicts.as_deref(),
        Some(&["a.txt".to_string()][..])
    );
    let merge = format!("git -C {} merge origin/main", conflict.display());
    assert_eq!(
        said(&d, "conflict"),
        ("conflicts", Some(merge.as_str()), false)
    );
    let push = format!("git -C {} push -u origin unpushed", unpushed.display());
    assert_eq!(
        said(&d, "unpushed"),
        ("unpushed", Some(push.as_str()), false)
    );
    let loose = d.rows.iter().find(|r| r.branch.is_none()).unwrap();
    assert_eq!(loose.why_code, "detached");

    // Held by this session: its own to remove.
    let d = r
        .status_as(|o| o.caller.session = Some("0123456789".into()))
        .await;
    assert_eq!(
        said(&d, "squashed"),
        ("landed", Some("atlas work done squashed"), false)
    );
    assert_eq!(said(&d, "fresh"), ("no_commit_yet", None, false));

    // A worktree git cannot read stays a row, and says so.
    std::fs::write(dirty.join(".git"), "gitdir: /nowhere").unwrap();
    let d = r.status().await;
    let broken = d
        .rows
        .iter()
        .find(|x| {
            x.worktree
                .as_ref()
                .is_some_and(|w| w.path == dirty.to_string_lossy())
        })
        .unwrap();
    assert_eq!(
        (broken.why_code, broken.needs_person),
        ("unreadable", false)
    );
    assert!(
        d.missing.iter().any(|m| m.source == "git"),
        "{:?}",
        d.missing
    );
}

/// The rows of the table that GitHub decides.
#[tokio::test]
async fn pushed_work_is_decided_by_its_pull_request_and_ci() {
    let r = Repo::new();
    let mut open = Vec::new();
    for (n, name, draft, checks) in [
        (
            1,
            "red",
            false,
            &[("Rust", "FAILURE"), ("CI", "FAILURE")][..],
        ),
        (2, "lost", false, &[("Mac", "FAILURE")][..]),
        (3, "cancelled", false, &[("Rust", "CANCELLED")][..]),
        (
            4,
            "running",
            false,
            &[("Rust", ""), ("Lint", "SUCCESS")][..],
        ),
        (5, "nochecks", false, &[][..]),
        (6, "draft", true, &[("Rust", "SUCCESS")][..]),
        (7, "ready", false, &[("Rust", "SUCCESS")][..]),
    ] {
        let (_, head) = r.pushed(name, &format!("{name}.txt"));
        open.push(pr(n, name, &head, draft, checks));
    }
    // One pull request with no worktree here.
    open.push(pr(
        8,
        "remote-only",
        &"0".repeat(40),
        false,
        &[("Rust", "SUCCESS")],
    ));
    r.answer("open", open.into());
    r.answer(
        "annotations",
        serde_json::json!([{"annotation_level": "failure", "message": "The hosted runner lost communication with the server."}]),
    );
    let (_, green) = r.pushed("green", "green.txt");
    let (_, none) = r.pushed("noci", "noci.txt");
    r.answer(
        "runs",
        serde_json::json!([{"databaseId": 9, "headSha": green, "status": "completed", "conclusion": "success", "workflowName": "CI"}]),
    );
    assert_ne!(green, none);
    let d = r.status().await;
    // The annotations say the runner was lost for every job asked about.
    assert_eq!(
        said(&d, "lost"),
        ("runner_lost", Some("gh run rerun 7 --failed"), false)
    );
    assert_eq!(
        said(&d, "cancelled"),
        ("ci_cancelled", Some("gh run rerun 7 --failed"), false)
    );
    assert_eq!(
        said(&d, "running"),
        ("ci_running", Some("gh pr checks 4"), false)
    );
    assert_eq!(
        said(&d, "nochecks"),
        ("no_checks", Some("gh pr checks 5"), false)
    );
    assert_eq!(
        said(&d, "draft"),
        ("green_draft", Some("gh pr ready 6"), true)
    );
    assert_eq!(
        said(&d, "ready"),
        ("ready", Some("atlas work land 7 --dry-run"), true)
    );
    assert_eq!(
        said(&d, "remote-only"),
        ("ready", Some("atlas work land 8 --dry-run"), true)
    );
    assert!(row(&d, "remote-only").worktree.is_none());
    assert_eq!(
        said(&d, "green"),
        ("unproven", Some("atlas work check"), false)
    );
    assert_eq!(
        said(&d, "noci"),
        ("unproven", Some("atlas work check"), false)
    );

    r.answer("annotations", serde_json::json!([{"annotation_level": "failure", "message": "Process completed with exit code 1."}]));
    commit(&r.main, "moved.txt", "m\n");
    git(&r.main, &["push", "-q"]);
    let d = r.status().await;
    assert_eq!(said(&d, "red"), ("ci_red", Some("gh pr checks 1"), true));
    assert_eq!(row(&d, "red").why, "red: Rust");
    assert_eq!(
        said(&d, "ready"),
        ("green_behind", Some("atlas work land 7"), false)
    );

    // GitHub down: unread, never "no pull request".
    std::fs::write(r.at().join("down"), "").unwrap();
    let d = r.status().await;
    assert_eq!(
        said(&d, "ready"),
        ("github_unread", Some("gh auth status"), false)
    );
    assert!(row(&d, "ready").pr.is_none());
    assert!(
        d.missing
            .iter()
            .any(|m| m.source == "github" && m.detail.contains("error connecting"))
    );
}

/// A squash whose lines main changed again still counts as landed when GitHub says that exact head merged.
#[tokio::test]
async fn a_merged_pull_request_of_this_head_is_landed() {
    let r = Repo::new();
    let (_, head) = r.pushed("done", "a.txt");
    commit(&r.main, "a.txt", "rewritten\n");
    git(&r.main, &["push", "-q"]);
    r.answer(
        "merged",
        serde_json::json!([{"headRefOid": head, "baseRefName": "main"}]),
    );
    assert_eq!(row(&r.status().await, "done").why_code, "landed");
}

/// Branches that went into main inside one batch pull request, never pushed under their own names.
#[tokio::test]
async fn a_branch_inside_a_merged_batch_has_landed() {
    let r = Repo::new();
    let part = r.tree("part");
    commit(&part, "a.txt", "part\n");
    let other = r.tree("other");
    commit(&other, "o.txt", "o\n");
    let apart = r.tree("apart");
    commit(&apart, "p.txt", "p\n");
    let batch = r.tree("batch");
    git(&batch, &["merge", "-q", "--no-edit", "part", "other"]);
    commit(&batch, "a.txt", "fixed in the batch\n");
    let batch_head = git(&batch, &["rev-parse", "HEAD"]);
    git(&r.main, &["merge", "-q", "--squash", "batch"]);
    git(&r.main, &["commit", "-qm", "batch"]);
    commit(&r.main, "o.txt", "changed again\n");
    git(&r.main, &["push", "-q"]);
    for dir in [&part, &other] {
        git(&r.main, &["worktree", "unlock", dir.to_str().unwrap()]);
    }
    assert_eq!(row(&r.status().await, "part").why_code, "conflicts");

    // A merge into some other branch lands nothing.
    let merged = |into: &str| {
        serde_json::json!([
            {"headRefOid": "1".repeat(40), "baseRefName": "main"},
            {"headRefOid": batch_head, "baseRefName": into},
        ])
    };
    r.answer("merged", merged("release/1"));
    assert_eq!(row(&r.status().await, "part").why_code, "conflicts");
    r.answer("merged", merged("main"));
    let d = r.status().await;
    for branch in ["part", "other"] {
        assert_eq!(said(&d, branch).0, "landed", "{branch}");
        assert_eq!(row(&d, branch).group, Group::CanGo);
        assert_eq!(row(&d, branch).conflicts.as_deref(), Some(&[][..]));
    }
    assert_eq!(said(&d, "apart").0, "unpushed");
    // Once known it stays, with GitHub silent about it.
    r.answer("merged", serde_json::json!([]));
    assert_eq!(said(&r.status().await, "part").0, "landed");
}

#[tokio::test]
async fn worktrees_that_edit_the_same_line_name_each_other_and_the_file() {
    let r = Repo::new();
    let one = r.tree("one");
    commit(&one, "a.txt", "one\nfrom one\n");
    let two = r.tree("two");
    commit(&two, "a.txt", "one\nfrom two\n");
    let apart = r.tree("apart");
    commit(&apart, "other.txt", "x\n");
    let loose = r.tree("loose");
    std::fs::write(loose.join("a.txt"), "not committed\n").unwrap();

    let d = r.status().await;
    let with = |branch: &str| {
        let mut all: Vec<_> = row(&d, branch)
            .overlaps
            .iter()
            .map(|o| {
                (
                    o.branch.clone().unwrap(),
                    o.files.clone(),
                    o.uncommitted.clone(),
                    o.conflicts.clone().unwrap(),
                )
            })
            .collect();
        all.sort();
        all
    };
    let a = || vec!["a.txt".to_string()];
    assert_eq!(
        with("one"),
        [
            ("loose".into(), a(), a(), vec![]),
            ("two".into(), a(), vec![], a())
        ]
    );
    assert_eq!(with("two")[1], ("one".into(), a(), vec![], a()));
    assert!(with("apart").is_empty());
    // A second reading takes the merge answers from the cache and says the same.
    assert!(r.main.join(".git/atlas-status-cache.json").is_file());
    let again = r.status().await;
    for branch in ["one", "two", "apart", "loose"] {
        assert_eq!(
            serde_json::to_value(row(&again, branch)).unwrap()["overlaps"],
            serde_json::to_value(row(&d, branch)).unwrap()["overlaps"],
        );
        assert_eq!(row(&again, branch).why_code, row(&d, branch).why_code);
    }
}

#[tokio::test]
async fn a_row_says_who_holds_it_what_they_do_and_what_the_machine_is_missing() {
    let r = Repo::new();
    r.tree("held");
    let agent = Agent {
        agent: "claude".into(),
        state: "working".into(),
        project: Some("repo".into()),
        worktree: Some("held".into()),
        ..Agent::default()
    };
    let d = r.status_as(|o| o.agents = Ok(vec![agent])).await;
    let held = row(&d, "held");
    assert_eq!(held.agents[0].agent, "claude");
    assert!(row(&d, "main").agents.is_empty());
    let tree = held.worktree.as_ref().unwrap();
    assert_eq!(
        tree.holder.as_ref().map(|h| (h.kind, h.id.as_deref())),
        Some(("session", Some("0123456789")))
    );
    assert_eq!(tree.alive, Some(true));
    assert!(d.missing.is_empty(), "{:?}", d.missing);

    // No agent, no process, no transcript on this machine: unknown, not dead.
    let d = r
        .status_as(|o| {
            o.agents = Err("hostd is not running".into());
            o.failed_services = Err("unreadable status file".into());
        })
        .await;
    assert_eq!(row(&d, "held").worktree.as_ref().unwrap().alive, None);
    let missing: Vec<_> = d.missing.iter().map(|m| m.source).collect();
    assert_eq!(missing, ["hostd", "services"]);
    assert!(d.machine.failed_services.is_none());
}

#[test]
fn a_session_hears_only_of_worktrees_in_its_own_folders() {
    let r = Repo::new();
    let me = r.tree("me");
    let near = r.tree("near");
    commit(&near, "src/api/b.rs", "b\n");
    let far = r.tree("far");
    commit(&far, "docs/c.md", "c\n");
    let note_of = |dir: &Path, budget| note::within(dir.to_path_buf(), r.at(), budget);
    let session_note = |dir: &Path| note_of(dir, std::time::Duration::from_secs(60));
    assert_eq!(session_note(&me), None);
    std::fs::create_dir_all(me.join("src/api")).unwrap();
    std::fs::write(me.join("src/api/a.rs"), "a\n").unwrap();
    let note = session_note(&me).unwrap();
    assert!(
        note.contains("near: src/api/b.rs") && !note.contains("far"),
        "{note}"
    );
    assert!(
        note.lines().count() <= 5 && note.contains("atlas work status"),
        "{note}"
    );
    // Out of time it says nothing, never half a thought.
    assert_eq!(note_of(&me, std::time::Duration::ZERO), None);
    for i in 0..5 {
        let more = r.tree(&format!("more{i}"));
        commit(&more, "src/api/m.rs", "m\n");
    }
    let note = session_note(&me).unwrap();
    assert_eq!(note.lines().count(), 5, "{note}");
    assert!(!note.contains("more. "), "{note}");

    // Untouched for two days and nobody inside: not somebody to tell about.
    for name in ["near", "more0", "more1", "more2", "more3", "more4"] {
        let dir = r.at().join(name);
        git(&r.main, &["worktree", "unlock", dir.to_str().unwrap()]);
        age(&dir, 2);
    }
    assert_eq!(session_note(&me), None);
}

/// Makes a worktree look untouched for `days`. The index stays new, as after anybody's `git status`.
fn age(dir: &Path, days: u64) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86400);
    let admin = PathBuf::from(git(dir, &["rev-parse", "--absolute-git-dir"]));
    let mut paths = vec![admin.join("logs/HEAD")];
    let loose = git(dir, &["status", "--porcelain", "--untracked-files=all"]);
    paths.extend(
        loose
            .lines()
            .filter_map(|l| l.split_whitespace().last())
            .map(|f| dir.join(f)),
    );
    for path in paths {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(then))
            .unwrap();
    }
}

/// A transcript of `session` last written `hours` ago.
fn transcript(home: &Path, session: &str, hours: u64) {
    let dir = home.join(".claude/projects/p");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(format!("{session}.jsonl"))).unwrap();
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3600);
    file.set_times(std::fs::FileTimes::new().set_modified(then))
        .unwrap();
}

#[tokio::test]
async fn rows_are_grouped_by_who_is_there_and_how_old_the_work_is() {
    let r = Repo::new();
    let held_by = |name: &str, session: &str| {
        let dir = r.tree(name);
        let path = dir.to_str().unwrap().to_string();
        git(&r.main, &["worktree", "unlock", &path]);
        if !session.is_empty() {
            let reason = format!("owner=session:{session}");
            git(&r.main, &["worktree", "lock", "--reason", &reason, &path]);
        }
        dir
    };
    // Somebody alive, with a conflict: theirs to solve.
    let busy = held_by("busy", "aaaaaaaa-live");
    commit(&busy, "a.txt", "busy\n");
    transcript(&r.at(), "aaaaaaaa-live", 0);
    // Its session went quiet with commits only on this disk, long ago.
    let left = held_by("left", "bbbbbbbb-gone");
    commit(&left, "left.txt", "x\n");
    transcript(&r.at(), "bbbbbbbb-gone", 48);
    age(&left, 30);
    // Old, pushed, conflicting: nothing is lost by leaving it.
    let old = held_by("old", "");
    commit(&old, "a.txt", "old\n");
    git(&old, &["push", "-q", "-u", "origin", "old"]);
    age(&old, 8);
    let landed = held_by("landed", "");
    // Nobody can tell whether this one's holder is there.
    let unsure = held_by("unsure", "cccccccc-unknown");
    std::fs::write(unsure.join("new.txt"), "x").unwrap();
    // A conflict in a worktree of somebody who may still be there is not the reader's.
    let theirs = held_by("theirs", "dddddddd-unknown");
    commit(&theirs, "a.txt", "also\n");
    commit(&r.main, "a.txt", "theirs\n");
    git(&r.main, &["push", "-q"]);

    let d = r.status().await;
    let got = ["main", "busy", "left", "old", "landed", "unsure", "theirs"]
        .map(|b| (b, row(&d, b).group, row(&d, b).needs_person));
    assert_eq!(
        got,
        [
            ("main", Group::Here, false),
            ("busy", Group::Working, false),
            ("left", Group::NeedsYou, true),
            ("old", Group::Idle, false),
            ("landed", Group::CanGo, false),
            ("unsure", Group::Idle, false),
            ("theirs", Group::Idle, false),
        ]
    );
    let order: Vec<Group> = d.rows.iter().map(|r| r.group).collect();
    assert!(order.is_sorted(), "{order:?}");
    assert!(row(&d, "old").last_activity < row(&d, "busy").last_activity);
    // "here" is the worktree asked from, not the primary.
    let mut opts = Options::new(Ok(Vec::new()), Ok(Vec::new()));
    opts.gh = r.at().join("gh");
    opts.home = r.at();
    let d = status(&landed, opts).await.unwrap();
    assert_eq!(row(&d, "landed").group, Group::Here);
}

#[tokio::test]
async fn only_work_somebody_may_still_be_doing_is_merged_and_only_live_answers_are_kept() {
    let r = Repo::new();
    let mut dirs = Vec::new();
    for name in ["one", "two", "old", "gone"] {
        let dir = r.tree(name);
        commit(&dir, "a.txt", &format!("{name}\n"));
        dirs.push(dir);
    }
    age(&dirs[2], 8);
    // Landed, and still being edited.
    git(&r.main, &["merge", "-q", "--squash", "gone"]);
    git(&r.main, &["commit", "-qm", "gone"]);
    git(&r.main, &["push", "-q"]);
    std::fs::write(dirs[3].join("a.txt"), "again\n").unwrap();
    for dir in &dirs[..2] {
        std::fs::create_dir(dir.join("fresh")).unwrap();
        std::fs::write(dir.join("fresh/f.txt"), "x").unwrap();
    }

    let d = r.status().await;
    let with = |branch: &str| -> Vec<String> {
        row(&d, branch)
            .overlaps
            .iter()
            .filter_map(|o| o.branch.clone())
            .collect()
    };
    assert_eq!(with("one"), ["two"]);
    assert!(with("old").is_empty() && with("gone").is_empty());
    // A folder nobody added yet is compared file by file.
    assert_eq!(row(&d, "one").overlaps[0].files, ["a.txt", "fresh/f.txt"]);

    let kept = || std::fs::read_to_string(r.main.join(".git/atlas-status-cache.json")).unwrap();
    let before = git(&dirs[0], &["rev-parse", "HEAD"]);
    assert!(kept().contains(&before));
    commit(&dirs[0], "b.txt", "b\n");
    r.status().await;
    assert!(
        !kept().contains(&before),
        "a commit that is no head is dropped"
    );
}

#[tokio::test]
async fn looking_never_writes_to_the_index_of_another_worktree() {
    let r = Repo::new();
    let other = r.tree("other");
    let index = PathBuf::from(git(&other, &["rev-parse", "--absolute-git-dir"])).join("index");
    // Same bytes, another mtime: what makes a plain `git status` rewrite the index.
    let file = std::fs::File::options()
        .write(true)
        .open(other.join("a.txt"))
        .unwrap();
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    file.set_times(std::fs::FileTimes::new().set_modified(then))
        .unwrap();
    let before = std::fs::read(&index).unwrap();
    r.status().await;
    note::within(r.main.clone(), r.at(), std::time::Duration::from_secs(60));
    assert!(
        std::fs::read(&index).unwrap() == before,
        "the index was rewritten"
    );
    git(&other, &["status"]);
    assert!(
        std::fs::read(&index).unwrap() != before,
        "the control: git itself does"
    );
}

#[test]
fn a_subagent_is_the_session_that_started_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root.jsonl");
    std::fs::write(&root, r#"{"type":"session","id":"root"}"#).unwrap();
    let child = dir.path().join("child.jsonl");
    let header = serde_json::json!({"type": "session", "id": "child", "forkTrigger": "task", "parentSession": root});
    std::fs::write(&child, format!("{{\"type\":\"title\"}}\n{header}\n")).unwrap();
    assert_eq!(holder::root_session("child".into(), Some(&child)), "root");
    assert_eq!(holder::root_session("root".into(), Some(&root)), "root");
    assert_eq!(holder::root_session("x".into(), None), "x");
}

/// A whole `atlas work check` of the tree of HEAD turns "check it" into "land it", for as long as it counts.
#[tokio::test]
async fn a_proved_tree_is_ready_to_land() {
    let r = Repo::new();
    let (dir, _) = r.pushed("proved", "p.txt");
    let tree = git(&dir, &["rev-parse", "HEAD^{tree}"]);
    let ask = || async {
        let mut opts = Options::new(Ok(Vec::new()), Ok(Vec::new()));
        opts.gh = r.at().join("gh");
        opts.home = r.at();
        status(&dir, opts).await.unwrap()
    };
    let d = ask().await;
    assert_eq!(
        said(&d, "proved"),
        ("unproven", Some("atlas work check"), false)
    );

    let proofs = r.main.join(".git/atlas-proofs");
    std::fs::create_dir(&proofs).unwrap();
    let write = |at: std::time::SystemTime| {
        let at = atlas_core::time::utc_rfc3339(at);
        let body = serde_json::json!({"by": dir, "at": at, "id": "x"});
        std::fs::write(proofs.join(format!("gate-{tree}.json")), body.to_string()).unwrap();
    };
    write(std::time::SystemTime::now());
    let d = ask().await;
    assert_eq!(
        said(&d, "proved"),
        ("proven", Some("atlas work land proved"), false)
    );
    assert!(row(&d, "proved").proof.as_ref().unwrap().fresh);

    write(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86400));
    let d = ask().await;
    assert_eq!(said(&d, "proved").0, "unproven");
    assert!(!row(&d, "proved").proof.as_ref().unwrap().fresh);
}

#[tokio::test]
async fn what_another_computer_claimed_is_in_the_status_and_an_offline_remote_is_named() {
    let r = Repo::new();
    git(&r.at(), &["clone", "-q", "origin.git", "other"]);
    let by = crate::board::By {
        name: "ana".into(),
        ..Default::default()
    };
    crate::board::claim(&r.at().join("other"), &by, &["docs".into()], "", 3600).unwrap();
    // The fetch may outlive the first command; the next one reads it.
    let mut claims = Vec::new();
    for _ in 0..100 {
        claims = r.status().await.board;
        if !claims.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(claims[0].paths, ["docs"]);

    std::fs::rename(r.at().join("origin.git"), r.at().join("gone.git")).unwrap();
    std::fs::remove_file(r.main.join(".git/atlas-board.fetched")).unwrap();
    let mut d = r.status().await;
    for _ in 0..100 {
        if d.missing.iter().any(|m| m.source == "board") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        d = r.status().await;
    }
    assert!(
        d.missing.iter().any(|m| m.source == "board"),
        "{:?}",
        d.missing
    );
    assert_eq!(d.board.len(), 1, "the last known copy stands");
}
