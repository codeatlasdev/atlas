//! The one next command of a row: pure, table-tested. Local facts first (work that exists only here, then whether it
//! can merge), then GitHub's. `needs_person`: nothing moves this row unless a person (or whoever owns it) acts.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CiState {
    Green,
    Running,
    Red,
    Lost,
    Cancelled,
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct Ci {
    pub state: CiState,
    /// The commit these checks ran on.
    pub head: String,
    /// Checks not finished.
    pub pending: Vec<String>,
    pub done: usize,
    pub total: usize,
    /// Red: the failing check.
    pub job: Option<String>,
    pub run_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnBase {
    /// No commit of its own.
    New,
    /// Merging would add nothing, so its content is on the base (a squash included).
    Yes,
    No,
}

/// What a next command needs to know about a worktree.
#[derive(Debug, Clone, Default)]
pub struct Tree<'a> {
    pub path: &'a str,
    pub main: bool,
    pub locked: bool,
    pub mine: bool,
    /// Processes working inside, `None` when they cannot be listed.
    pub processes: Option<usize>,
    pub dirty: Option<usize>,
    pub unpushed: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Facts<'a> {
    pub branch: Option<&'a str>,
    /// `None`: a pull request with no worktree here.
    pub tree: Option<Tree<'a>>,
    /// The base ref, e.g. `origin/main`.
    pub base: &'a str,
    pub behind: Option<usize>,
    pub conflicts: &'a [String],
    pub on_base: Option<OnBase>,
    pub pr: Option<(u64, bool, bool)>,
    pub ci: Option<&'a Ci>,
    /// GitHub could not be read: no pull request or CI here means nothing.
    pub blind: bool,
}

/// Why, as data: a program reads `code` and the English `why`; a person reads it translated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Unreadable,
    Uncommitted(usize),
    Primary,
    NoCommit { theirs: bool },
    Landed { theirs: bool },
    NoCommitYet,
    Detached,
    Conflicts(Vec<String>),
    Unpushed(usize),
    GithubUnread,
    Red(String),
    Lost,
    Cancelled,
    Running { done: usize, total: usize },
    NoChecks,
    Draft,
    Behind(usize),
    Ready,
    CiUnread,
    GreenNoPr,
    NoCi,
    Nothing,
}

impl Why {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Uncommitted(_) => "uncommitted",
            Self::Primary => "primary",
            Self::NoCommit { .. } => "no_commit",
            Self::Landed { .. } => "landed",
            Self::NoCommitYet => "no_commit_yet",
            Self::Detached => "detached",
            Self::Conflicts(_) => "conflicts",
            Self::Unpushed(_) => "unpushed",
            Self::GithubUnread => "github_unread",
            Self::Red(_) => "ci_red",
            Self::Lost => "runner_lost",
            Self::Cancelled => "ci_cancelled",
            Self::Running { .. } => "ci_running",
            Self::NoChecks => "no_checks",
            Self::Draft => "green_draft",
            Self::Behind(_) => "green_behind",
            Self::Ready => "ready",
            Self::CiUnread => "ci_unread",
            Self::GreenNoPr => "green_no_pr",
            Self::NoCi => "no_ci",
            Self::Nothing => "nothing",
        }
    }
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const THEIRS: &str = "; its owner removes it";
        match self {
            Self::Unreadable => f.write_str("git could not read this worktree"),
            Self::Uncommitted(n) => write!(f, "{n} uncommitted"),
            Self::Primary => f.write_str("the primary checkout"),
            Self::NoCommit { theirs } => {
                write!(
                    f,
                    "no commit of its own{}",
                    if *theirs { THEIRS } else { "" }
                )
            }
            Self::Landed { theirs } => write!(
                f,
                "its content is on the base branch{}",
                if *theirs { THEIRS } else { "" }
            ),
            Self::NoCommitYet => f.write_str("no commit of its own yet"),
            Self::Detached => f.write_str("detached head with commits not on the base branch"),
            Self::Conflicts(files) => {
                f.write_str("conflicts with the base branch")?;
                if files.is_empty() {
                    return Ok(());
                }
                write!(f, ": {}", files[..files.len().min(3)].join(", "))?;
                if files.len() > 3 {
                    write!(f, " and {} more", files.len() - 3)?;
                }
                Ok(())
            }
            Self::Unpushed(n) => write!(f, "{n} unpushed"),
            Self::GithubUnread => f.write_str("could not read GitHub"),
            Self::Red(job) => write!(f, "red: {job}"),
            Self::Lost => f.write_str("a runner was lost, not the change"),
            Self::Cancelled => f.write_str("the run was cancelled"),
            Self::Running { done, total } => write!(f, "CI running: {done}/{total} done"),
            Self::NoChecks => f.write_str("no checks on this head yet"),
            Self::Draft => f.write_str("green draft"),
            Self::Behind(n) => write!(f, "green but {n} behind the base branch"),
            Self::Ready => f.write_str("green and up to date"),
            Self::CiUnread => f.write_str("could not read its CI"),
            Self::GreenNoPr => f.write_str("green, no pull request"),
            Self::NoCi => f.write_str("pushed, no CI on this head"),
            Self::Nothing => Ok(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Next {
    pub next: Option<String>,
    pub why: Why,
    pub needs_person: bool,
}

fn say(next: impl Into<Option<String>>, why: Why, needs_person: bool) -> Next {
    Next {
        next: next.into(),
        why,
        needs_person,
    }
}

/// A word a shell takes as one argument.
fn q(s: &str) -> std::borrow::Cow<'_, str> {
    let plain = !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./~-".contains(&b));
    if plain {
        s.into()
    } else {
        format!("'{}'", s.replace('\'', "'\\''")).into()
    }
}

pub fn decide(f: &Facts) -> Next {
    let w = f.tree.as_ref();
    let at = w.map(|w| format!("git -C {}", q(w.path)));
    let at = at.as_deref().unwrap_or("git");
    // What `atlas wt` takes: the branch, else the folder's name.
    let folder = || w.and_then(|w| std::path::Path::new(w.path).file_name()?.to_str());
    let target = q(f.branch.or_else(folder).unwrap_or_default());
    // Locked by nobody and no process inside: whatever is unsaved here, no one is coming back for it.
    let orphan = w.is_some_and(|w| !w.locked && w.processes == Some(0));
    if let Some(w) = w {
        let Some(dirty) = w.dirty else {
            return say(format!("{at} status"), Why::Unreadable, true);
        };
        if dirty > 0 {
            let next = if w.main {
                format!("{at} status")
            } else {
                format!("atlas wt save {target}")
            };
            return say(next, Why::Uncommitted(dirty), orphan && !w.main);
        }
        if w.main {
            return say(None, Why::Primary, false);
        }
        if let Some(on @ (OnBase::New | OnBase::Yes)) = &f.on_base {
            let new = matches!(on, OnBase::New);
            let theirs = w.locked && !w.mine;
            let why = if new {
                Why::NoCommit { theirs }
            } else {
                Why::Landed { theirs }
            };
            if theirs {
                return say(None, why, false);
            }
            if new && w.mine {
                return say(None, Why::NoCommitYet, false);
            }
            return say(format!("atlas wt done {target}"), why, false);
        }
        if f.branch.is_none() {
            return say(
                format!("{at} log --oneline {}..HEAD", q(f.base)),
                Why::Detached,
                orphan,
            );
        }
    }
    let branch = q(f.branch.unwrap_or_default());
    if !f.conflicts.is_empty() || f.pr.is_some_and(|(_, _, conflicting)| conflicting) {
        let next = if w.is_some() {
            format!("{at} merge {}", q(f.base))
        } else {
            format!("atlas wt new {branch}")
        };
        return say(next, Why::Conflicts(f.conflicts.to_vec()), true);
    }
    if let Some(n @ 1..) = w.and_then(|w| w.unpushed) {
        return say(
            format!("{at} push -u origin {branch}"),
            Why::Unpushed(n),
            orphan,
        );
    }
    if f.blind {
        return say("gh auth status".to_string(), Why::GithubUnread, false);
    }
    let n = f.pr.map(|(n, _, _)| n);
    if let Some(ci) = f.ci {
        let run = ci.run_id.map(|r| r.to_string()).unwrap_or_default();
        match ci.state {
            CiState::Red => {
                let next = match n {
                    Some(n) => format!("gh pr checks {n}"),
                    None => format!("gh run view {run} --log-failed"),
                };
                return say(next, Why::Red(ci.job.clone().unwrap_or("?".into())), true);
            }
            CiState::Lost | CiState::Cancelled => {
                let why = if ci.state == CiState::Lost {
                    Why::Lost
                } else {
                    Why::Cancelled
                };
                let next = match (ci.run_id, n) {
                    (Some(_), _) => format!("gh run rerun {run} --failed"),
                    (None, Some(n)) => format!("gh pr checks {n}"),
                    (None, None) => format!("gh run list --branch {branch}"),
                };
                return say(next, why, false);
            }
            CiState::Running => {
                let next = match n {
                    Some(n) => format!("gh pr checks {n}"),
                    None => format!("gh run view {run}"),
                };
                let why = Why::Running {
                    done: ci.done,
                    total: ci.total,
                };
                return say(next, why, false);
            }
            CiState::Green | CiState::None => {}
        }
    }
    let green = f.ci.is_some_and(|ci| ci.state == CiState::Green);
    if let Some((n, draft, _)) = f.pr {
        if !green {
            return say(format!("gh pr checks {n}"), Why::NoChecks, false);
        }
        if draft {
            return say(format!("gh pr ready {n}"), Why::Draft, true);
        }
        return match f.behind {
            Some(b @ 1..) => say(format!("atlas land {n}"), Why::Behind(b), false),
            _ => say(format!("atlas land {n} --dry-run"), Why::Ready, true),
        };
    }
    if f.branch.is_none() {
        return say(None, Why::Nothing, false);
    }
    match f.ci {
        None => say(
            format!("gh run list --branch {branch}"),
            Why::CiUnread,
            false,
        ),
        Some(_) if green => say(
            format!("gh pr create --draft --fill --head {branch}"),
            Why::GreenNoPr,
            false,
        ),
        Some(_) => say("atlas check".to_string(), Why::NoCi, false),
    }
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
