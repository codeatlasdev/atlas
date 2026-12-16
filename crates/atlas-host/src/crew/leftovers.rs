//! The `crew/<crewmate-id>/leftover-<task-id>` branches (#802, #835): what a task left in a crewmate's tree is committed
//! on one of them, and this module takes them away again once nobody needs them.
//!
//! A leftover branch is kept for [`KEEP_SECS`] (30 days) from when it was saved, and for as long as the task that left
//! it is live (queued, running, waiting for an answer): the later of the two. Of one crewmate's leftover branches only
//! the newest [`KEEP_MAX`] stay, whatever their age. The prune runs when a task starts, in the tree that is already
//! prepared (git as the crewmate, through the spawn helper, for an isolated one).
//!
//! What was saved is written down when it is saved, in `crew/<id>/leftovers.json` (a file of its own, in hostd's store,
//! never in the crewmate's repository): the branch, the commit it was saved at, when, and the task that left it. A branch
//! with no such line (made by hand, or saved before this existed) is never touched, and neither is one that:
//!
//! - has been pushed (an upstream, or a remote-tracking branch of the same name): someone may be working from it;
//! - is checked out in any tree of the repository;
//! - is not at the commit that was saved (someone committed on it, or moved it, by hand).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::crew::gitrun::Git;
use crate::crew::project::git_out;
use crate::crew::store::{CrewStore, now_s};
use crate::paths;

/// How long a leftover branch is kept at least (30 days), unless the newest [`KEEP_MAX`] are others.
pub(crate) const KEEP_SECS: u64 = 30 * 24 * 3600;
/// The most leftover branches one crewmate keeps: the newest.
pub(crate) const KEEP_MAX: usize = 50;
/// `crew/<id>/leftovers.json`
const FILE: &str = "leftovers.json";
/// One writer of every `leftovers.json` of the process: a load-change-save is never split by another.
static BOOK_LOCK: Mutex<()> = Mutex::new(());

/// What the save of one leftover branch wrote down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    /// The commit the branch was saved at.
    tip: String,
    /// Unix seconds.
    saved_at: u64,
    /// The task that left it (the one in the branch name).
    task_id: String,
}

/// Branch name → what was written down for it.
type Book = BTreeMap<String, Saved>;

/// The leftover branch that holds what `task_id` left (the newest, when it left more than one): the line of `leftovers.json`
/// the task's save wrote. `None` for a task that left nothing, and for one whose branch the prune took away (the line goes with it).
pub(crate) fn branch_of(store: &CrewStore, crewmate_id: &str, task_id: &str) -> Option<String> {
    load(store, crewmate_id)
        .into_iter()
        .filter(|(_, saved)| saved.task_id == task_id)
        .max_by_key(|(branch, saved)| (saved.saved_at, branch.clone()))
        .map(|(branch, _)| branch)
}

/// A leftover branch that was taken away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pruned {
    pub task_id: String,
    pub branch: String,
}

fn load(store: &CrewStore, crewmate_id: &str) -> Book {
    // tree-access: leftovers.json in the crew store's own dir (hostd's, never the crewmate's work tree)
    std::fs::read(store.crewmate_dir(crewmate_id).join(FILE))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// Load, change and save the book of `crewmate_id`; nothing for a crewmate whose directory is gone (it was deleted).
fn update(store: &CrewStore, crewmate_id: &str, change: impl FnOnce(&mut Book)) {
    let _one_writer = BOOK_LOCK.lock();
    let dir = store.crewmate_dir(crewmate_id);
    // tree-access: stat of the crew store's own dir for this crewmate
    if !dir.is_dir() {
        return;
    }
    let mut book = load(store, crewmate_id);
    change(&mut book);
    let result = serde_json::to_vec_pretty(&book)
        .map_err(std::io::Error::other)
        .and_then(|data| paths::write_private(&dir.join(FILE), &data));
    if let Err(e) = result {
        // i18n-ignore: log
        eprintln!("atlas crew: crewmate {crewmate_id}: leftovers.json not written ({e})");
    }
}

/// Write down that `branch` (in `repo`, run by `git`) was saved now by `task_id`, at the commit it is on.
pub(crate) async fn record(
    store: &CrewStore,
    git: &Git,
    repo: &Path,
    crewmate_id: &str,
    branch: &str,
    task_id: &str,
) {
    record_at(store, git, repo, crewmate_id, branch, task_id, now_s()).await;
}

async fn record_at(
    store: &CrewStore,
    git: &Git,
    repo: &Path,
    crewmate_id: &str,
    branch: &str,
    task_id: &str,
    saved_at: u64,
) {
    let tip = git_out(
        git,
        Some(repo),
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        false,
    )
    .await;
    match tip {
        Ok(tip) => update(store, crewmate_id, |book| {
            book.insert(
                branch.to_string(),
                Saved {
                    tip,
                    saved_at,
                    task_id: task_id.to_string(),
                },
            );
        }),
        // i18n-ignore: log
        Err(e) => eprintln!(
            "atlas crew: crewmate {crewmate_id}: the leftover branch {branch} was not written down ({e})"
        ),
    }
}

/// `git <args>` in `repo`, no network.
async fn out(git: &Git, repo: &Path, args: &[&str]) -> Result<String, String> {
    git_out(git, Some(repo), args, false).await
}

/// Take away the leftover branches of `crewmate_id` that are no longer kept (see the module), as of `now`. `is_live`
/// says whether a task is still queued, running or waiting. Returns what was removed. A branch that git refuses to
/// delete stays, and so does its line.
pub(crate) async fn prune(
    store: &CrewStore,
    git: &Git,
    repo: &Path,
    crewmate_id: &str,
    now: u64,
    is_live: impl Fn(&str) -> bool,
) -> Result<Vec<Pruned>, String> {
    let book = load(store, crewmate_id);
    if book.is_empty() {
        return Ok(vec![]);
    }

    let pattern = format!("refs/heads/crew/{crewmate_id}/leftover-*");
    let listed = out(
        git,
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(upstream)",
            &pattern,
        ],
    )
    .await?;
    // branch → (commit it is on, has an upstream)
    let mut present: BTreeMap<&str, (&str, bool)> = BTreeMap::new();
    for line in listed.lines() {
        let mut f = line.split('\t');
        if let (Some(name), Some(sha)) = (f.next(), f.next())
            && let Some(name) = name.strip_prefix("refs/heads/")
        {
            present.insert(name, (sha, f.next().is_some_and(|u| !u.is_empty())));
        }
    }
    let checked_out: HashSet<String> = out(git, repo, &["worktree", "list", "--porcelain"])
        .await?
        .lines()
        .filter_map(|l| l.strip_prefix("branch refs/heads/"))
        .map(str::to_string)
        .collect();
    // The names remote-tracking branches have on their remote: a branch that was pushed is on one of them.
    let on_a_remote: HashSet<String> = out(
        git,
        repo,
        &["for-each-ref", "--format=%(refname)", "refs/remotes"],
    )
    .await?
    .lines()
    .filter_map(|l| l.strip_prefix("refs/remotes/")?.split_once('/'))
    .map(|(_, name)| name.to_string())
    .collect();

    // Newest first: the first KEEP_MAX are within the cap.
    let mut kept: Vec<(&String, &Saved)> = book
        .iter()
        .filter(|(b, _)| present.contains_key(b.as_str()))
        .collect();
    kept.sort_by(|a, b| b.1.saved_at.cmp(&a.1.saved_at).then(b.0.cmp(a.0)));

    let mut pruned = vec![];
    for (rank, (branch, saved)) in kept.into_iter().enumerate() {
        let (tip, upstream) = present[branch.as_str()];
        if tip != saved.tip
            || upstream
            || on_a_remote.contains(branch.as_str())
            || checked_out.contains(branch.as_str())
        {
            continue;
        }
        let old = now.saturating_sub(saved.saved_at) >= KEEP_SECS && !is_live(&saved.task_id);
        if !(old || rank >= KEEP_MAX) {
            continue;
        }
        match out(git, repo, &["branch", "-D", branch]).await {
            Ok(_) => pruned.push(Pruned {
                task_id: saved.task_id.clone(),
                branch: branch.clone(),
            }),
            // i18n-ignore: log
            Err(e) => eprintln!(
                "atlas crew: crewmate {crewmate_id}: the leftover branch {branch} was not removed ({e})"
            ),
        }
    }

    // Forget what is gone (removed here, or by hand); lines written meanwhile are not in this list.
    let forget: Vec<&String> = book
        .keys()
        .filter(|b| !present.contains_key(b.as_str()) || pruned.iter().any(|p| &p.branch == *b))
        .collect();
    if !forget.is_empty() {
        update(store, crewmate_id, |book| {
            for b in forget {
                book.remove(b);
            }
        });
    }
    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const ID: &str = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
    const DAY: u64 = 24 * 3600;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A repository with a `main` and a store with the crewmate's directory.
    struct Rig {
        _tmp: tempfile::TempDir,
        repo: PathBuf,
        store: CrewStore,
    }

    fn rig() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("clone");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "base\n").unwrap();
        sh(&repo, &["add", "README.md"]);
        sh(&repo, &["commit", "-q", "-m", "base"]);
        let store = CrewStore::new(&tmp.path().join("hostd"));
        std::fs::create_dir_all(store.crewmate_dir(ID)).unwrap();
        Rig {
            _tmp: tmp,
            repo,
            store,
        }
    }

    impl Rig {
        /// What a task leaves: a branch with a commit of its own, written down as saved at `saved_at`.
        async fn leave(&self, task: &str, saved_at: u64) -> String {
            let branch = format!("crew/{ID}/leftover-{task}");
            sh(&self.repo, &["checkout", "-q", "-b", &branch, "main"]);
            std::fs::write(self.repo.join(format!("{task}.txt")), task).unwrap();
            sh(&self.repo, &["add", "-A"]);
            sh(&self.repo, &["commit", "-q", "-m", task]);
            sh(&self.repo, &["checkout", "-q", "main"]);
            record_at(
                &self.store,
                &Git::local(),
                &self.repo,
                ID,
                &branch,
                task,
                saved_at,
            )
            .await;
            branch
        }

        async fn prune(&self, now: u64, live: &[&str]) -> Vec<Pruned> {
            prune(&self.store, &Git::local(), &self.repo, ID, now, |t| {
                live.contains(&t)
            })
            .await
            .unwrap()
        }

        fn has(&self, branch: &str) -> bool {
            !sh(&self.repo, &["branch", "--list", branch]).is_empty()
        }
    }

    const NOW: u64 = 1_800_000_000;

    // #835: a leftover branch goes once it is 30 days old and its task is over; the prune says which task and branch.
    #[tokio::test]
    async fn an_old_leftover_of_a_finished_task_is_pruned_and_a_recent_one_is_kept() {
        let r = rig();
        let old = r.leave("old", NOW - 31 * DAY).await;
        let recent = r.leave("recent", NOW - 29 * DAY).await;
        let pruned = r.prune(NOW, &[]).await;
        assert_eq!(
            pruned,
            vec![Pruned {
                task_id: "old".into(),
                branch: old.clone()
            }]
        );
        assert!(!r.has(&old));
        assert!(r.has(&recent), "29 days is not old enough");
        assert!(
            r.prune(NOW, &[]).await.is_empty(),
            "a second prune finds nothing more"
        );
    }

    // "Whichever is later": a leftover of a task that is still live stays however old it is.
    #[tokio::test]
    async fn an_old_leftover_of_a_live_task_is_kept() {
        let r = rig();
        let old = r.leave("busy", NOW - 90 * DAY).await;
        assert!(r.prune(NOW, &["busy"]).await.is_empty());
        assert!(r.has(&old));
        assert_eq!(r.prune(NOW, &[]).await.len(), 1, "gone once the task is");
    }

    // The newest 50 stay, however old their tasks; the ones past them go even when they are recent.
    #[tokio::test]
    async fn a_crewmate_keeps_only_its_newest_fifty() {
        let r = rig();
        let mut all = vec![];
        for n in 0..52u64 {
            // task 0 is the oldest, one minute apart, all of them from today
            all.push(r.leave(&format!("t{n:02}"), NOW - 3600 + n * 60).await);
        }
        let pruned = r.prune(NOW, &[]).await;
        let gone: Vec<&str> = pruned.iter().map(|p| p.branch.as_str()).collect();
        assert_eq!(gone, vec![all[1].as_str(), all[0].as_str()], "{gone:?}");
        assert!(all[2..].iter().all(|b| r.has(b)));
        assert!(all[..2].iter().all(|b| !r.has(b)));
    }

    // Someone pushed it: with an upstream (here under another name), or just to a remote under the same name. It is
    // theirs now.
    #[tokio::test]
    async fn a_pushed_leftover_is_never_pruned() {
        let r = rig();
        let remote = r._tmp.path().join("remote.git");
        sh(r._tmp.path(), &["init", "-q", "--bare", "remote.git"]);
        sh(
            &r.repo,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        let tracked = r.leave("tracked", NOW - 60 * DAY).await;
        let named = r.leave("named", NOW - 60 * DAY).await;
        let plain = r.leave("plain", NOW - 60 * DAY).await;
        // an upstream under another name, and the same name with no upstream
        sh(
            &r.repo,
            &["push", "-q", "-u", "origin", &format!("{tracked}:renamed")],
        );
        sh(&r.repo, &["push", "-q", "origin", &named]);

        let pruned = r.prune(NOW, &[]).await;
        assert_eq!(
            pruned.iter().map(|p| p.branch.as_str()).collect::<Vec<_>>(),
            vec![plain.as_str()]
        );
        assert!(r.has(&tracked) && r.has(&named));
    }

    // A branch checked out, in the repository's own tree or in a worktree of it, is in use.
    #[tokio::test]
    async fn a_checked_out_leftover_is_never_pruned() {
        let r = rig();
        let here = r.leave("here", NOW - 60 * DAY).await;
        let there = r.leave("there", NOW - 60 * DAY).await;
        let free = r.leave("free", NOW - 60 * DAY).await;
        sh(&r.repo, &["checkout", "-q", &here]);
        let wt = r._tmp.path().join("wt");
        sh(
            &r.repo,
            &["worktree", "add", "-q", &wt.to_string_lossy(), &there],
        );
        let pruned = r.prune(NOW, &[]).await;
        assert_eq!(
            pruned.iter().map(|p| p.branch.as_str()).collect::<Vec<_>>(),
            vec![free.as_str()]
        );
        assert!(r.has(&here) && r.has(&there));
    }

    // Someone committed on it by hand after it was saved: it is not what Atlas saved any more.
    #[tokio::test]
    async fn a_leftover_somebody_committed_on_is_never_pruned() {
        let r = rig();
        let touched = r.leave("touched", NOW - 60 * DAY).await;
        let untouched = r.leave("untouched", NOW - 60 * DAY).await;
        sh(&r.repo, &["checkout", "-q", &touched]);
        std::fs::write(r.repo.join("mine.txt"), "mine").unwrap();
        sh(&r.repo, &["add", "mine.txt"]);
        sh(&r.repo, &["commit", "-q", "-m", "by hand"]);
        sh(&r.repo, &["checkout", "-q", "main"]);

        let pruned = r.prune(NOW, &[]).await;
        assert_eq!(
            pruned.iter().map(|p| p.branch.as_str()).collect::<Vec<_>>(),
            vec![untouched.as_str()]
        );
        assert!(r.has(&touched));
        assert_eq!(
            sh(&r.repo, &["show", &format!("{touched}:mine.txt")]),
            "mine"
        );
    }

    // Only what Atlas wrote down for this crewmate: a branch of its name nobody saved, another crewmate's, and the
    // task branches are left alone.
    #[tokio::test]
    async fn branches_that_were_not_saved_for_this_crewmate_are_left_alone() {
        let r = rig();
        let other = "crew/other-id/leftover-x";
        let unsaved = format!("crew/{ID}/leftover-by-hand");
        for b in [other, unsaved.as_str(), "atlas/x/task-1", "feat/work"] {
            sh(&r.repo, &["branch", b, "main"]);
        }
        let mine = r.leave("mine", NOW - 60 * DAY).await;
        let pruned = r.prune(NOW, &[]).await;
        assert_eq!(pruned.len(), 1);
        assert_eq!(pruned[0].branch, mine);
        for b in [other, unsaved.as_str(), "atlas/x/task-1", "feat/work"] {
            assert!(r.has(b), "{b}");
        }
    }

    // The same through the spawn helper, as the crewmate: the helper's list of git subcommands has to carry
    // everything the prune runs.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_isolated_crewmates_leftovers_are_pruned_through_the_spawn_helper() {
        use crate::crew::project::{TaskStart, prepare, start_task};
        use crate::crew::store::ProjectRef;
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        sh(&src, &["init", "-q", "-b", "main"]);
        std::fs::write(src.join("README.md"), "base\n").unwrap();
        sh(&src, &["add", "README.md"]);
        sh(&src, &["commit", "-q", "-m", "one"]);
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let iso = setup.of(ID).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let hostd = tmp.path().join("hostd");
        let store = CrewStore::new(&hostd);
        std::fs::create_dir_all(store.crewmate_dir(ID)).unwrap();
        let p = ProjectRef::Git {
            url: format!("file://{}", src.display()),
            branch: Some("main".into()),
        };
        let w = prepare(&p, ID, &hostd, Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::write(w.join("NOTES.md"), "x\n").unwrap();
        let start = TaskStart {
            crewmate_id: ID,
            task_id: "second",
            previous: Some("first"),
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: None,
        };
        let kept = start_task(&w, &git, None, &start).await.unwrap();
        assert_eq!(kept, vec![format!("crew/{ID}/leftover-first")]);
        record(&store, &git, &w, ID, &kept[0], "first").await;

        let early = prune(&store, &git, &w, ID, now_s(), |_| false)
            .await
            .unwrap();
        assert!(early.is_empty(), "saved just now: {early:?}");
        let late = prune(&store, &git, &w, ID, now_s() + 31 * DAY, |_| false)
            .await
            .unwrap();
        assert_eq!(
            late,
            vec![Pruned {
                task_id: "first".into(),
                branch: kept[0].clone()
            }]
        );
        assert_eq!(sh(&w, &["branch", "--list", &kept[0]]), "");
    }
}
