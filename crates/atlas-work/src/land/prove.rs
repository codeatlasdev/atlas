//! The proof of the merged tree: `check::check` on the landing worktree, and what a failure leaves behind to tell a
//! flaky check from a broken one.

use std::path::PathBuf;

use super::{Change, Event, Flaky, Request, Step, Target, stop, tree};
use crate::check;

/// `check::check` on the merged worktree: only a whole proof of its tree goes on.
pub(super) fn merged(
    req: &Request,
    repo: &tree::Repo,
    worktree: &tree::Landing,
    t: &Target,
    base_ref: &str,
    change: &mut Change,
) -> Step<()> {
    (req.on_event)(Event::Checking { branch: &t.branch });
    let root = worktree.dir.join(&repo.prefix);
    let on_done = |o: &check::Outcome| (req.on_event)(Event::Checked(o));
    let run = || {
        check::check(&check::Request {
            root: &root,
            base: Some(base_ref),
            all: false,
            only: &[],
            // What passed on these bytes before a kill is not run again; what failed is.
            resume: true,
            dry_run: false,
            ci: false,
            light_until: None,
            queue: req.queue.clone(),
            on_start: &|_| {},
            on_done: &on_done,
        })
    };
    let mut report = run();
    let tree = report.tree.clone().unwrap_or_default();
    keep_failures(repo, &tree, &report.checks);
    // A machine that was lost is not the code's failure: once more.
    if report.code == Some("check.cannot_run") {
        report = run();
        keep_failures(repo, &tree, &report.checks);
    }
    change.flaky = flaky(repo, &tree, &report.checks);
    change.checks = std::mem::take(&mut report.checks);
    if !report.ok {
        let code = match report.code {
            Some("check.not_declared") => "land.no_checks",
            Some("check.cannot_run") => "land.cannot_run",
            _ => "land.check_failed",
        };
        return Err(stop(
            code,
            report
                .message
                .unwrap_or_else(|| "the checks did not pass".into()),
            report
                .next
                .or_else(|| Some(format!("atlas work land {}", t.branch))),
        ));
    }
    if !report.proved {
        return Err(stop(
            "land.no_proof",
            "the checks left no proof of the merged tree",
            Some(format!("atlas work land {}", t.branch)),
        ));
    }
    Ok(())
}

fn failures(repo: &tree::Repo) -> PathBuf {
    repo.common_dir.join("atlas-land-failed")
}

/// The log of a failed check, kept by tree: a later pass of the same bytes is then called flaky.
fn keep_failures(repo: &tree::Repo, tree: &str, checks: &[check::Outcome]) {
    let dir = failures(repo);
    for c in checks {
        if c.status == check::Status::Failed
            && let Some(log) = &c.log
            && std::fs::create_dir_all(&dir).is_ok()
        {
            // Evidence only: without it the pass is just not called flaky.
            let _ = std::fs::copy(log, dir.join(format!("{tree}-{}.log", c.id)));
        }
    }
}

fn flaky(repo: &tree::Repo, tree: &str, checks: &[check::Outcome]) -> Vec<Flaky> {
    checks
        .iter()
        .filter(|c| c.status == check::Status::Passed)
        .filter_map(|c| {
            let failed = failures(repo).join(format!("{tree}-{}.log", c.id));
            if !failed.is_file() {
                return None;
            }
            // Beside the failure: a landing removes its worktree, and the log of the pass with it.
            let passed = failed.with_extension("passed.log");
            if let Some(log) = &c.log {
                let _ = std::fs::copy(log, &passed);
            }
            Some(Flaky {
                id: c.id.clone(),
                failed_log: failed.to_string_lossy().into_owned(),
                passed_log: passed.to_string_lossy().into_owned(),
            })
        })
        .collect()
}
