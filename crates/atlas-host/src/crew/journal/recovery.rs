//! What a run that starts again is told about the calls the last one left behind, and the calls that cannot be
//! checked by the agent (the card).

use std::collections::HashSet;

use super::{Call, HAPPENED, NOT_HAPPENED, State};

/// What can be done about an external call that may already have happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// The agent can look: what to look at.
    Look(&'static str),
    /// Doing it twice does no harm.
    Repeatable(&'static str),
    /// Nothing known to look at, and doing it twice may do harm: a person decides.
    Unknown,
}

/// How an action of `classify` is checked after a crash.
pub(crate) fn check_of(action: &str) -> Check {
    match action {
        "git_push" => Check::Repeatable(
            "compare with the remote (`git ls-remote origin <branch>`, `git status -sb`); pushing the same commits again is harmless",
        ),
        "gh_pr_create" => Check::Look(
            "list the pull requests of your branch (`gh pr list --head <branch> --state all`) and use the one that exists instead of creating another",
        ),
        "gh_pr_merge" => Check::Look(
            "view the pull request (`gh pr view <number> --json state,mergedAt`) before merging it again",
        ),
        "gh_pr_comment" => Check::Look(
            "read the comments of the pull request or issue (`gh pr view <number> --comments`, `gh issue view <number> --comments`) and post again only if yours is missing",
        ),
        "gh_issue_create" => Check::Look(
            "search for the issue (`gh issue list --search \"<title>\" --state all`) and use it instead of opening another",
        ),
        "gh_release_create" => {
            Check::Look("view the release (`gh release view <tag>`) before creating it again")
        }
        super::classify::DELEGATE => Check::Look(
            "list what you delegated (the my_tasks tool, or task_status with the task id) and use the task that exists instead of delegating again",
        ),
        super::classify::MCP => Check::Look(
            "look at the result in the external service itself (with the server's read tools) before you call its tool again: the call may have taken effect",
        ),
        "http_put" => Check::Repeatable("the method repeats without harm (PUT, DELETE)"),
        _ => Check::Unknown,
    }
}

/// The calls a recovery has to say something about: the external calls of the journal, and for each how it stands.
fn external(calls: &[Call]) -> impl Iterator<Item = &Call> {
    calls.iter().filter(|c| c.external())
}

/// External calls that started and never ended and nobody dealt with yet.
pub(crate) fn open(calls: &[Call]) -> Vec<&Call> {
    external(calls)
        .filter(|c| c.state() == State::Open)
        .collect()
}

/// Of `open`, the ones the agent cannot check and repeating may do harm: the owner decides.
pub(crate) fn parked<'a>(open: &[&'a Call]) -> Vec<&'a Call> {
    open.iter()
        .copied()
        .filter(|c| {
            c.action
                .as_deref()
                .is_none_or(|a| check_of(a) == Check::Unknown)
        })
        .collect()
}

fn what(c: &Call) -> String {
    format!("`{}`", c.summary.as_deref().unwrap_or(&c.tool))
}

/// The paragraph that goes after a prompt. `rerun`: the agent starts from the task's prompt with no memory of the last
/// run (a terminal agent), so it is also told what already happened; otherwise it continues its session and is told
/// only what is unsure. `decided` are the calls the owner just answered about. Empty when there is nothing to say.
pub(crate) fn note(calls: &[Call], rerun: bool, decided: &HashSet<String>) -> String {
    let mut unsure = vec![];
    let mut done = vec![];
    for c in external(calls) {
        let line = match c.state() {
            State::Done if c.ok == Some(false) => continue,
            State::Done => {
                done.push(format!("- {}", what(c)));
                continue;
            }
            State::Open => open_line(c),
            State::Settled(o) if o == HAPPENED || o == NOT_HAPPENED => {
                if !decided.contains(&c.call_id) && !rerun {
                    continue;
                }
                let verdict = if o == HAPPENED {
                    "the owner confirmed that it did happen: do not repeat it"
                } else {
                    "the owner confirmed that it did not happen: you may do it again"
                };
                format!("- {}: {verdict}", what(c))
            }
            State::Settled(_) => {
                if !rerun {
                    continue;
                }
                open_line(c)
            }
        };
        unsure.push(line);
    }
    let mut out = String::new();
    if !unsure.is_empty() {
        out.push_str(
            "\n\nOutcome unknown: when the server stopped, these calls had started and Atlas never saw them finish, \
             so they may or may not have taken effect. Check each one before you repeat it, and do not repeat it if \
             it already happened:\n",
        );
        out.push_str(&unsure.join("\n"));
        out.push('\n');
    }
    if rerun && !done.is_empty() {
        out.push_str(
            "\nAlready done by an earlier run of this task (do not do these again; find their result instead of \
             repeating them):\n",
        );
        out.push_str(&done.join("\n"));
        out.push('\n');
    }
    out
}

fn open_line(c: &Call) -> String {
    let how = match c.action.as_deref().map(check_of) {
        Some(Check::Look(h)) => format!("check first: {h}"),
        Some(Check::Repeatable(h)) => format!("safe to repeat, but check first: {h}"),
        _ => "there is no way to check it from here: ask the user before repeating it".to_string(),
    };
    format!("- {}: {how}", what(c))
}
