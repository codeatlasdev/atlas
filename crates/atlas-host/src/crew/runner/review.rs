//! The review of a task (`Task::review`, W4, #695): built when the task ends, from the work tree, the task's
//! tool-call journal and the evidence the run left. What a person looks at before trusting the work: the branch, the
//! pull request, the files and their lines, the gate's exit code, the captures, and a change to the profile.
//!
//! * **files, additions, deletions**: committed and uncommitted changes since the base the work is measured against
//!   (`start::span`: where the branch left its upstream, or the folder as the task found it), plus the files the agent made and did not add;
//! * **pull request**: the URL `gh pr create` printed, as the command tape kept it, else the open pull request
//!   whose head is the branch, asked of GitHub when the journal says the task ran `gh pr create` (a restart loses
//!   the tape, never the journal);
//! * **gate**: the last run of the profile's gate through hostd (`devenv::gate`);
//! * **captures**: what the agent attached (`capture`, `ui_gate`);
//! * **profile**: a change to `.atlas/crew.yaml` (`profile::evidence`, #686).

use std::path::Path;

use super::guard::{self, Tree};
use super::start::{self, Span};
use crate::crew::attachments::SOURCE_AGENT;
use crate::crew::journal;
use crate::crew::profile;
use crate::crew::project;
use crate::crew::spawn::layout;
use crate::crew::store::review::{
    MAX_FILES, Review, ReviewCapture, ReviewFile, ReviewGate, ReviewProfile,
};
use crate::crew::store::{Crewmate, Task};
use crate::server::Hub;

/// The longest file hostd reads to count the lines of one the agent made and did not add.
const MAX_NEW_FILE: u64 = 512 * 1024;

/// Put the task's review on it (`None` when there is nothing to review). Called where a run ends, before the task
/// is recorded as finished or parked on a card.
pub(super) async fn attach(hub: &Hub, crewmate: &Crewmate, task: &mut Task, work_dir: &str) {
    // A dry run has no tree to review, and reads nothing through git.
    if hub.crew.dry_run().is_some() {
        return;
    }
    task.review = build(hub, crewmate, task, work_dir)
        .await
        .filter(|r| !r.is_empty());
}

async fn build(hub: &Hub, crewmate: &Crewmate, task: &Task, work_dir: &str) -> Option<Review> {
    let mut review = gather(hub, crewmate, task, work_dir).await;
    // A gate the agent never ran is said so: a reviewer cannot tell "not run" from "not shown" in an absence. Only
    // when there is something to review (a task that changed nothing has no use for a gate).
    if review.gate.is_none()
        && !review.is_empty()
        && let Some(gate) = hub.crew.devenv.entry(&task.id).and_then(|e| e.gate)
    {
        review.gate = Some(ReviewGate::not_run(gate));
    }
    Some(review)
}

async fn gather(hub: &Hub, crewmate: &Crewmate, task: &Task, work_dir: &str) -> Review {
    let dir = Path::new(work_dir);
    let git = hub.crew.store.git_in(dir);
    let tree = Tree { dir, git: &git };
    let mut review = Review {
        gate: hub.crew.devenv.entry(&task.id).and_then(|e| e.gate_run),
        // What hook routes wrote on the stored task while the runner held its own copy: the agent's captures.
        captures: hub
            .crew
            .store
            .task(&crewmate.id, &task.id)
            .map_or_else(|| task.attachments.clone(), |t| t.attachments)
            .into_iter()
            .filter(|a| a.source == SOURCE_AGENT)
            .map(|a| ReviewCapture {
                name: a.name,
                path: a.path,
                mime: a.mime,
            })
            .collect(),
        ..Review::default()
    };
    if !guard::in_work_tree(tree).await {
        return review;
    }
    // A start that cannot be read shows no files here; the guards refuse the task for it.
    let span = start::span(tree, task.work_start.as_ref()).await.ok();
    review.branch = project::current_branch(dir, &git).await;
    let mut files = match &span {
        Some(span) => diff_files(tree, span).await,
        None => Vec::new(),
    };
    if span.as_ref().is_some_and(|s| s.to.is_none()) {
        files.extend(new_files(tree, dir).await);
    }
    files.retain(|f| !f.path.starts_with(".atlas/attachments/"));
    files.sort_by(|a, b| {
        (b.additions + b.deletions)
            .cmp(&(a.additions + a.deletions))
            .then_with(|| a.path.cmp(&b.path))
    });
    review.files_total = files.len() as u32;
    review.additions = files.iter().map(|f| f.additions).sum();
    review.deletions = files.iter().map(|f| f.deletions).sum();
    files.truncate(MAX_FILES);
    review.files = files;
    if let Some(span) = &span {
        review.profile = profile::evidence::changed(&git, dir, &span.from, span.to.as_deref())
            .await
            .map(|c| ReviewProfile {
                status: c.status.to_string(),
                fields: c.fields,
            });
    }
    review.pr_url = pr_url(hub, crewmate, task, &git, dir, review.branch.as_deref()).await;
    review
}

/// `git diff --numstat` of the task's work: path and lines. A binary file counts 0 and 0.
async fn diff_files(tree: Tree<'_>, span: &Span) -> Vec<ReviewFile> {
    let mut args = vec!["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff"];
    args.extend(span.ends());
    args.push("--");
    let out = guard::git(tree, &args).await.unwrap_or_default();
    parse_numstat(&out)
}

/// The records of `git diff --numstat -z`: `<added>\t<removed>\t<path>`, NUL separated.
fn parse_numstat(out: &str) -> Vec<ReviewFile> {
    out.split('\0')
        .filter_map(|record| {
            let mut parts = record.splitn(3, '\t');
            let (added, removed, path) = (parts.next()?, parts.next()?, parts.next()?);
            Some(ReviewFile {
                path: path.to_string(),
                additions: added.parse().unwrap_or(0),
                deletions: removed.parse().unwrap_or(0),
            })
        })
        .collect()
}

/// The files the agent made and did not add to the index: all lines are additions. Hostd's own staging of the
/// task's images (`.atlas/attachments/`) is not the agent's work.
async fn new_files(tree: Tree<'_>, dir: &Path) -> Vec<ReviewFile> {
    let Ok(paths) = guard::untracked_of(tree).await else {
        return vec![];
    };
    paths
        .into_iter()
        .filter(|p| !p.starts_with(".atlas/attachments/"))
        .map(|path| {
            // tree-access: the crewmate's own file, read beneath its work tree with no link followed
            let additions = layout::read_beneath(dir, &path, MAX_NEW_FILE)
                .map_or(0, |t| t.lines().count() as u32);
            ReviewFile {
                path,
                additions,
                deletions: 0,
            }
        })
        .collect()
}

/// The pull request URL in a command's output: the first `https://…/pull/<n>` word.
pub(super) fn pr_url_in(output: &str) -> Option<String> {
    output.split_whitespace().find_map(|w| {
        let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/' && c != ':');
        let rest = w.strip_prefix("https://")?;
        let (_, tail) = rest.split_once("/pull/")?;
        (!tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())).then(|| w.to_string())
    })
}

/// The task's pull request: what the last `gh pr create` printed, else the open pull request of the branch.
async fn pr_url(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &Task,
    git: &crate::crew::gitrun::Git,
    dir: &Path,
    branch: Option<&str>,
) -> Option<String> {
    let printed = hub
        .crew
        .tape
        .of(&task.id)
        .into_iter()
        .rev()
        .filter(|c| c.command.contains("gh pr create"))
        .find_map(|c| c.output.as_deref().and_then(pr_url_in));
    if printed.is_some() {
        return printed;
    }
    // The journal remembers that a pull request was made even when the tape (in memory) does not.
    let made = journal::read(&hub.crew.store, &crewmate.id, &task.id)
        .iter()
        .any(|c| c.action.as_deref() == Some("gh_pr_create") && c.ok != Some(false));
    if !made {
        return None;
    }
    let repo = project::infer_github_repo(dir, git).await?;
    let found = hub.crew.github().pr_for_branch(&repo, branch?).await;
    found.ok().flatten().map(|pr| pr.url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_records_become_files_with_their_lines() {
        let out = "3\t1\tsrc/a.rs\0-\t-\tlogo.png\x00120\t0\tdocs/new file.md\0";
        let files = parse_numstat(out);
        assert_eq!(
            files,
            vec![
                ReviewFile {
                    path: "src/a.rs".into(),
                    additions: 3,
                    deletions: 1
                },
                ReviewFile {
                    path: "logo.png".into(),
                    additions: 0,
                    deletions: 0
                },
                ReviewFile {
                    path: "docs/new file.md".into(),
                    additions: 120,
                    deletions: 0
                },
            ]
        );
    }

    #[test]
    fn the_pull_request_is_the_url_gh_printed() {
        let out = "Creating pull request for feat/x into main in codeatlasdev/atlas\n\nhttps://github.com/codeatlasdev/atlas/pull/1234\n";
        assert_eq!(
            pr_url_in(out).as_deref(),
            Some("https://github.com/codeatlasdev/atlas/pull/1234")
        );
        assert_eq!(pr_url_in("https://github.com/o/r/issues/3"), None);
        assert_eq!(pr_url_in("see https://github.com/o/r/pull/x"), None);
    }
}
