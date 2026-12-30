//! `atlas work land`: merge the base into a change in a worktree of its own, prove the exact result and end as `land:` of the
//! base's atlas.yaml says. Nothing about progress is stored: what already landed is read from git and GitHub, so the
//! same command after a kill does only the rest.

mod github;
mod list;
mod lock;
mod prove;
#[cfg(all(test, unix))]
mod tests;
mod tree;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use atlas_config::{LandConfig, LandHow};
use serde::Serialize;

use crate::check::{self, Queue};
use crate::guard::{self, Action, Ctx};
use crate::worktrees::repo::Caller;

pub use list::{Queue as Listing, Waiting, list};

/// How many times a change starts again because the base or the branch moved under it.
const ATTEMPTS: u32 = 3;
const MERGE_COMMAND: &str = "gh pr merge {pr} --squash --match-head-commit {head}";

/// What to land and with what.
pub struct Request<'a> {
    /// Where the caller is: a folder of the repository.
    pub cwd: &'a Path,
    /// Branches or pull request numbers; none: the current branch.
    pub changes: &'a [String],
    pub dry_run: bool,
    /// The folder landing worktrees go into (`worktrees::local::parent_for`).
    pub parent: PathBuf,
    /// The caller's environment: what tells an agent from a person, and its grants (`guard::allows`).
    pub caller: &'a HashMap<String, String>,
    /// Extra environment of every program run (`gh`, the merge and generated commands).
    pub env: &'a [(String, String)],
    pub queue: Queue,
    /// How often and how long GitHub is asked again about a head and its checks.
    pub poll: Duration,
    pub patience: Duration,
    pub on_event: &'a (dyn Fn(Event) + Sync),
}

/// Progress, for a person.
#[derive(Debug)]
pub enum Event<'a> {
    /// Another landing of this repository holds the turn.
    Waiting {
        holder: &'a str,
    },
    Merging {
        branch: &'a str,
        base: &'a str,
    },
    Checking {
        branch: &'a str,
    },
    Checked(&'a check::Outcome),
    AwaitingChecks {
        branch: &'a str,
        names: &'a [String],
    },
    Restarting {
        branch: &'a str,
        why: &'a str,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// `--dry-run`: would go on.
    Planned,
    /// Already on the base: nothing done.
    AlreadyLanded,
    /// Proven and pushed, for a person to merge.
    Ready,
    Landed,
    #[default]
    Stopped,
}

/// A failure and a pass of one check on the same tree.
#[derive(Debug, Clone, Serialize)]
pub struct Flaky {
    pub id: String,
    pub failed_log: String,
    pub passed_log: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Change {
    pub branch: String,
    pub pr: Option<u64>,
    pub base: Option<String>,
    pub status: Status,
    pub code: Option<&'static str>,
    pub message: Option<String>,
    /// A command that can be pasted.
    pub next: Option<String>,
    /// The commit that was proven.
    pub head: Option<String>,
    /// The files of a conflict.
    pub files: Vec<String>,
    /// The files by which the change edits how it is checked.
    pub edits_checks: Vec<String>,
    pub checks: Vec<check::Outcome>,
    pub flaky: Vec<Flaky>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub ok: bool,
    pub code: Option<&'static str>,
    pub message: Option<String>,
    pub next: Option<String>,
    pub changes: Vec<Change>,
}

/// Why a change (or the whole run) stopped. Boxed: it is the error of most steps.
pub(crate) struct Stop {
    pub code: &'static str,
    pub message: String,
    pub next: Option<String>,
    pub files: Vec<String>,
}

pub(crate) type Step<T> = Result<T, Box<Stop>>;

pub(crate) fn stop(
    code: &'static str,
    message: impl Into<String>,
    next: Option<String>,
) -> Box<Stop> {
    Box::new(Stop {
        code,
        message: message.into(),
        next,
        files: Vec::new(),
    })
}

/// What the caller named, resolved.
struct Target {
    branch: String,
    pr: Option<github::Pr>,
    base: String,
}

/// Lands each change in order; one that stops does not stop the others.
pub fn land(req: &Request) -> Report {
    let refused = |s: Box<Stop>| Report {
        code: Some(s.code),
        message: Some(s.message),
        next: s.next,
        ..Report::default()
    };
    let repo = match tree::Repo::open(req.cwd, req.env) {
        Ok(r) => r,
        Err(s) => return refused(s),
    };
    let _turn = if req.dry_run {
        None
    } else {
        let what = req.changes.join(" ");
        match lock::take(&repo.common_dir, &what, req.poll, &|holder| {
            (req.on_event)(Event::Waiting { holder });
        }) {
            Ok(l) => Some(l),
            Err(e) => return refused(stop("land.lock", e.to_string(), None)),
        }
    };
    let names: Vec<String> = if req.changes.is_empty() {
        match repo.current_branch() {
            Ok(b) => vec![b],
            Err(s) => return refused(s),
        }
    } else {
        req.changes.to_vec()
    };
    let changes: Vec<Change> = names.iter().map(|name| one(req, &repo, name)).collect();
    let stopped = changes.iter().find(|c| c.status == Status::Stopped);
    Report {
        ok: stopped.is_none(),
        code: stopped.and_then(|c| c.code),
        message: stopped.and_then(|c| c.message.clone()),
        next: stopped.and_then(|c| c.next.clone()),
        changes,
    }
}

fn one(req: &Request, repo: &tree::Repo, name: &str) -> Change {
    let mut change = Change {
        branch: name.to_string(),
        ..Change::default()
    };
    if let Err(s) = attempts(req, repo, name, &mut change) {
        change.status = Status::Stopped;
        change.code = Some(s.code);
        change.message = Some(s.message);
        change.next = s.next;
        change.files = s.files;
    }
    change
}

/// The pull request and the base of `name`, a branch or a number.
fn target(repo: &tree::Repo, name: &str) -> Step<Target> {
    let gh = github::Gh::new(repo);
    let number = name.trim_start_matches('#').parse::<u64>().ok();
    let pr = gh.pr(number
        .map_or_else(|| name.to_string(), |n| n.to_string())
        .as_str())?;
    let branch = match (&pr, number) {
        (Some(pr), _) => pr.head_ref_name.clone(),
        (None, None) => name.to_string(),
        (None, Some(n)) => {
            return Err(stop(
                "land.no_pr",
                format!("there is no pull request #{n}"),
                None,
            ));
        }
    };
    if branch.starts_with('-') {
        return Err(stop(
            "land.bad_branch",
            format!("'{branch}' is not a branch name"),
            None,
        ));
    }
    if pr.as_ref().is_some_and(|p| p.is_cross_repository) {
        return Err(stop(
            "land.fork",
            "the pull request comes from a fork: its owner merges the base",
            None,
        ));
    }
    let base = match &pr {
        Some(pr) => pr.base_ref_name.clone(),
        None => repo.default_base()?,
    };
    Ok(Target { branch, pr, base })
}

/// Why an attempt has to be made again.
enum Again {
    Moved(&'static str),
    Done,
}

fn attempts(req: &Request, repo: &tree::Repo, name: &str, change: &mut Change) -> Step<()> {
    repo.fetch()?;
    let mut why = "";
    for _ in 0..ATTEMPTS {
        let target = target(repo, name)?;
        change.branch.clone_from(&target.branch);
        change.pr = target.pr.as_ref().map(|p| p.number);
        change.base = Some(target.base.clone());
        match attempt(req, repo, &target, change)? {
            Again::Done => return Ok(()),
            Again::Moved(moved) => {
                why = moved;
                (req.on_event)(Event::Restarting {
                    branch: &target.branch,
                    why,
                });
                repo.fetch()?;
            }
        }
    }
    Err(stop(
        "land.moving",
        format!("{why} {ATTEMPTS} times in a row: try again when it is quiet"),
        Some(format!("atlas work land {}", change.branch)),
    ))
}

fn attempt(req: &Request, repo: &tree::Repo, t: &Target, change: &mut Change) -> Step<Again> {
    let base_ref = format!("origin/{}", t.base);
    let base = repo
        .commit(&base_ref)
        .ok_or_else(|| stop("land.no_base", format!("{base_ref} does not exist"), None))?;
    let merged_pr = t.pr.as_ref().filter(|p| p.state == "MERGED");
    let source = match repo.source(&t.branch) {
        Ok(source) => source,
        // Merged and deleted.
        Err(_) if merged_pr.is_some() => {
            change.status = Status::AlreadyLanded;
            return Ok(Again::Done);
        }
        Err(s) => return Err(s),
    };
    if repo.is_ancestor(&source, &base) || merged_pr.is_some_and(|p| p.head_ref_oid == source) {
        change.status = Status::AlreadyLanded;
        change.head = Some(source);
        return Ok(Again::Done);
    }
    repo.held()?;
    // A merged or closed pull request of this branch says nothing about new commits on it.
    let pr = t.pr.as_ref().filter(|p| p.state == "OPEN");
    change.pr = pr.map(|p| p.number);
    let config = repo.land_config(&base)?;
    if req.dry_run {
        let how = permitted(req, &config, t, &[]).0;
        preview(repo, t, &config, how, (&base, source), change)?;
        return Ok(Again::Done);
    }

    let worktree = tree::Landing::prepare(repo, &req.parent, &t.branch, &source)?;
    if !repo.is_ancestor(&base, &source) {
        (req.on_event)(Event::Merging {
            branch: &t.branch,
            base: &base_ref,
        });
        worktree.merge(t, &base_ref, &config)?;
    }
    let head = worktree.head()?;
    change.head = Some(head.clone());
    change.edits_checks = repo.edits_checks(&base, &head)?;
    worktree.set_up()?;
    prove::merged(req, repo, &worktree, t, &base_ref, change)?;

    repo.fetch()?;
    if repo.commit(&base_ref).as_deref() != Some(base.as_str()) {
        return Ok(Again::Moved("the base moved during the check"));
    }
    // Never a force: a branch that moved meanwhile refuses this, and the change starts again.
    if !worktree.push(&format!("HEAD:refs/heads/{}", t.branch))? {
        return Ok(Again::Moved("the branch moved during the check"));
    }
    let (how, held) = permitted(req, &config, t, &change.edits_checks);
    if how == LandHow::Ready {
        change.status = Status::Ready;
        change.next = pr.map(|p| merge_command(&config, &t.branch, p.number, &head));
        if let Some((code, message)) = held {
            change.code = Some(code);
            change.message = Some(message.into());
            // Without a pull request the person runs the same landing.
            change
                .next
                .get_or_insert_with(|| format!("atlas work land {}", t.branch));
        }
        worktree.remove();
        return Ok(Again::Done);
    }

    wait_for_github(req, repo, t, pr, &base, &head)?;
    repo.fetch()?;
    if repo.commit(&base_ref).as_deref() != Some(base.as_str()) {
        return Ok(Again::Moved("the base moved while GitHub checked"));
    }
    if repo.commit(&format!("origin/{}", t.branch)).as_deref() != Some(head.as_str()) {
        return Ok(Again::Moved("the branch moved while GitHub checked"));
    }
    // A hold taken while the checks ran counts.
    repo.held()?;
    if how == LandHow::Push {
        if !worktree.push(&format!("HEAD:refs/heads/{}", t.base))? {
            return Ok(Again::Moved("the base refused a fast-forward"));
        }
    } else {
        let Some(pr) = pr else {
            return Err(stop(
                "land.no_pr",
                format!("'{}' has no open pull request to merge", t.branch),
                Some(format!(
                    "gh pr create --head {}",
                    atlas_core::heavy::sh_quote(&t.branch)
                )),
            ));
        };
        merge(repo, &worktree, &config, t, pr.number, &head)?;
    }
    change.status = Status::Landed;
    worktree.remove();
    Ok(Again::Done)
}

/// How this caller may end the change, and why not as `land.how` says. A grant does not cover a change that edits how
/// it is checked: the proof would be of checks the agent chose.
fn permitted(
    req: &Request,
    config: &LandConfig,
    t: &Target,
    edits_checks: &[String],
) -> (LandHow, Option<(&'static str, &'static str)>) {
    let action = match config.how {
        LandHow::Ready => return (LandHow::Ready, None),
        LandHow::Push => Action::Push,
        LandHow::Merge => Action::Merge,
    };
    let ctx = Ctx::read(req.cwd, req.caller.clone(), None);
    let agent = Caller::from_env(|k| req.caller.get(k).cloned()).agent;
    if !guard::needs_grant(&ctx, agent, action, &t.base) {
        return (config.how, None);
    }
    if !ctx.lifted(action) {
        let message = "this needs a person's grant: left ready";
        return (LandHow::Ready, Some(("land.no_grant", message)));
    }
    if !edits_checks.is_empty() {
        let message = "it changes how it is checked: a person lands it";
        return (LandHow::Ready, Some(("land.edits_checks", message)));
    }
    (config.how, None)
}

/// What a landing would do, without touching a tree or a remote.
fn preview(
    repo: &tree::Repo,
    t: &Target,
    config: &LandConfig,
    how: LandHow,
    (base, source): (&str, String),
    change: &mut Change,
) -> Step<()> {
    change.files = repo.conflicts(base, &source, config)?;
    if !change.files.is_empty() {
        return Err(conflict_stop(
            repo,
            &t.branch,
            &t.base,
            change.files.clone(),
        ));
    }
    change.status = Status::Planned;
    change.head = Some(source);
    change.message = Some(format!(
        "would merge origin/{}, check, then {}",
        t.base,
        how_word(how)
    ));
    Ok(())
}

fn how_word(how: LandHow) -> &'static str {
    match how {
        LandHow::Ready => "push the branch and leave it ready",
        LandHow::Push => "fast-forward the base",
        LandHow::Merge => "merge",
    }
}

/// The conflict a person resolves, where the author works.
pub(crate) fn conflict_stop(
    repo: &tree::Repo,
    branch: &str,
    base: &str,
    files: Vec<String>,
) -> Box<Stop> {
    let quote = atlas_core::heavy::sh_quote;
    let next = match repo.worktree_of(branch) {
        Some(dir) => format!(
            "git -C {} merge origin/{base}",
            quote(&dir.to_string_lossy())
        ),
        None => format!("git switch {} && git merge origin/{base}", quote(branch)),
    };
    let mut s = stop(
        "land.conflict",
        format!(
            "'{branch}' conflicts with origin/{base}: {}",
            files.join(", ")
        ),
        Some(next),
    );
    s.files = files;
    s
}

/// The exact head on GitHub, with every check of it complete and green. A repository with no checks needs none.
fn wait_for_github(
    req: &Request,
    repo: &tree::Repo,
    t: &Target,
    pr: Option<&github::Pr>,
    base: &str,
    head: &str,
) -> Step<()> {
    let gh = github::Gh::new(repo);
    if !gh.hosted() {
        return Ok(());
    }
    let since = Instant::now();
    loop {
        // The pull request learns of a push a moment later; until then everything it says is of an older head.
        let behind = match pr {
            Some(pr) => gh
                .pr(&pr.number.to_string())?
                .is_none_or(|now| now.head_ref_oid != head),
            None => false,
        };
        let pending = if behind {
            vec!["the pull request to see the head".to_string()]
        } else {
            match gh.checks(head, base, &t.base)? {
                github::Checks::Green => return Ok(()),
                github::Checks::Red(reasons) => {
                    return Err(stop(
                        "land.checks_failed",
                        format!("GitHub checks of the head: {}", reasons.join("; ")),
                        Some(format!("atlas work land {}", t.branch)),
                    ));
                }
                github::Checks::Pending(names) => names,
            }
        };
        if since.elapsed() >= req.patience {
            return Err(stop(
                "land.checks_pending",
                format!("still waiting for: {}", pending.join(", ")),
                Some(format!("atlas work land {}", t.branch)),
            ));
        }
        (req.on_event)(Event::AwaitingChecks {
            branch: &t.branch,
            names: &pending,
        });
        std::thread::sleep(req.poll);
    }
}

fn merge_command(config: &LandConfig, branch: &str, pr: u64, head: &str) -> String {
    config
        .merge
        .as_deref()
        .unwrap_or(MERGE_COMMAND)
        .replace("{pr}", &pr.to_string())
        .replace("{branch}", &atlas_core::heavy::sh_quote(branch))
        .replace("{head}", head)
}

/// The merge command of the base's `land:`; its refusal is the landing's, with its words.
fn merge(
    repo: &tree::Repo,
    worktree: &tree::Landing,
    config: &LandConfig,
    t: &Target,
    pr: u64,
    head: &str,
) -> Step<()> {
    let command = merge_command(config, &t.branch, pr, head);
    let (ok, said) = worktree.shell(&command)?;
    if !ok {
        return Err(stop(
            "land.merge_refused",
            format!("`{command}` refused: {said}"),
            Some(format!("atlas work land {}", t.branch)),
        ));
    }
    // Believed only when git or GitHub say so: a command may only have queued the merge.
    repo.fetch()?;
    let merged = github::Gh::new(repo)
        .pr(&pr.to_string())?
        .is_some_and(|p| p.state == "MERGED")
        || repo.is_ancestor(head, &format!("origin/{}", t.base));
    if merged {
        Ok(())
    } else {
        Err(stop(
            "land.not_merged",
            format!("`{command}` succeeded, but #{pr} is not merged"),
            Some(format!("atlas work land {pr}")),
        ))
    }
}
