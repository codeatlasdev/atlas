//! A follow-up (`Task::follow_up_of`, the desktop's "Follow up"): a new task that continues an earlier one of the same crewmate.
//!
//! A task starts clean on its base, and what the last one left goes on a leftover branch (`crew/<id>/leftover-<task>`, written
//! down in `leftovers.json`, see `crate::crew::leftovers`), so a task that only had the old task's title in its prompt could not see
//! what the old one had changed. A follow-up starts from that work instead: the tree is put on it ([`project::continue_from`]), and the
//! prompt carries the earlier request and its reply, whole, and says what became of the work:
//!
//! - **continued**: the tree holds the files as the earlier task left them (its leftover branch, or the branch it pushed);
//! - **in the project's branch**: every file it changed is already what the base has (it was merged, squashed or not), so the tree
//!   starts on the base, which has it;
//! - **gone**: the earlier task changed files, but the branch that held them was removed (a leftover is kept 30 days, the newest 50),
//!   or discarded by hand: the tree starts clean, and the agent is told so, not left to think its work vanished;
//! - **unchanged**: the earlier task changed no file.

use std::path::Path;

use crate::crew::gitrun::Git;
use crate::crew::project::{self, Continued};
use crate::crew::store::{Task, TaskState};
use crate::server::Hub;

/// What became of the earlier task's work in the follow-up's tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Work {
    Continued,
    InBase,
    Gone,
    Unchanged,
}

/// The most characters of the earlier request and of its reply the prompt quotes.
const MAX_REQUEST: usize = 4_000;
const MAX_REPLY: usize = 8_000;

/// Put the clean tree of a follow-up (`tree`, on its base) on the work of `prev`, the task it follows up: its leftover branch, else the
/// branch it pushed. A git failure is the task's failure (the tree would silently be the base while the agent is told it has the work).
pub(super) async fn continue_work(
    hub: &Hub,
    crewmate_id: &str,
    prev: &Task,
    tree: &Path,
    git: &Git,
) -> Result<Work, String> {
    let leftover = crate::crew::leftovers::branch_of(&hub.crew.store, crewmate_id, &prev.id);
    let pushed = prev
        .review
        .as_ref()
        .and_then(|r| r.branch.as_deref())
        .filter(|b| !b.is_empty());
    let sources = leftover
        .iter()
        .map(|b| format!("refs/heads/{b}"))
        .chain(pushed.map(|b| format!("refs/remotes/origin/{b}")));
    for source in sources {
        let found = project::continue_from(tree, git, &source).await?;
        hub.crew.audit.record(
            Some(crewmate_id),
            "follow_up_started",
            serde_json::json!({"task_id": prev.id, "source": source, "result": format!("{found:?}")}),
        );
        match found {
            Continued::On => return Ok(Work::Continued),
            Continued::InBase => return Ok(Work::InBase),
            Continued::Gone => {}
        }
    }
    let had_changes = leftover.is_some()
        || prev
            .review
            .as_ref()
            .is_some_and(|r| r.files_total > 0 || r.pr_url.is_some());
    Ok(if had_changes {
        Work::Gone
    } else {
        Work::Unchanged
    })
}

/// `text` cut to at most `max` characters, on a character boundary, with a note when it was cut.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!(
            "{}\n[... cut: {} more characters]",
            &text[..at],
            text[at..].chars().count()
        ),
        None => text.to_string(),
    }
}

/// What the agent is told before the new request: the earlier request and reply, and what became of the work. `work` is `None` for a
/// crewmate with no work tree of hostd's (a folder of the operator's own is the same folder it was).
pub(super) fn block(prev: &Task, work: Option<Work>) -> String {
    let reply = prev
        .reply_full
        .as_deref()
        .or(prev.result.as_deref())
        .or(prev.reply.as_deref())
        .unwrap_or_default()
        .trim();
    let how_it_ended = match prev.state {
        TaskState::Failed => format!(
            "That task failed: {}\n",
            prev.error.as_deref().unwrap_or("no reason was recorded")
        ),
        TaskState::Cancelled => "That task was stopped before it finished.\n".to_string(),
        _ => String::new(),
    };
    let reply = if reply.is_empty() {
        "(it said nothing)".to_string()
    } else {
        cut(reply, MAX_REPLY)
    };
    let tree = match work {
        Some(Work::Continued) => {
            "Your work tree holds what you changed in that task, as you left it: continue from it, do not redo it.\n"
        }
        Some(Work::InBase) => {
            "What you changed in that task is already in the project's branch (it was merged), so your work tree starts from there.\n"
        }
        Some(Work::Gone) => {
            "What you changed in that task is no longer available (its branch was removed), so your work tree starts clean from the project's branch. If the new request needs it, say so and redo it.\n"
        }
        Some(Work::Unchanged) => "That task changed no files.\n",
        None => "",
    };
    format!(
        "This task follows up on an earlier task of yours.\n\
         The earlier request was:\n<<<\n{}\n>>>\n\
         Your reply to it was:\n<<<\n{reply}\n>>>\n\
         {how_it_ended}{tree}\
         The new request, which is what to do now:\n",
        cut(prev.prompt.trim(), MAX_REQUEST),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_earlier_request_and_reply_are_quoted_whole_not_cut_at_sixty_characters() {
        let long = "Edit README.md: append a second line saying \"Run the tests with bun test and then run the linter before you push\"";
        let mut prev = Task::new("desktop", long);
        prev.state = TaskState::Done;
        prev.result = Some("Done: README.md now ends with the line.".into());
        let b = block(&prev, Some(Work::Continued));
        assert!(b.contains(long), "{b}");
        assert!(b.contains("README.md now ends with the line."), "{b}");
        assert!(b.contains("continue from it"), "{b}");
        assert!(b.ends_with("what to do now:\n"), "{b}");
    }

    #[test]
    fn a_long_reply_is_cut_on_a_character_boundary_and_says_so() {
        let mut prev = Task::new("desktop", "x");
        prev.state = TaskState::Done;
        prev.reply_full = Some("é".repeat(MAX_REPLY + 5));
        let b = block(&prev, None);
        assert!(b.contains("[... cut: 5 more characters]"), "{b}");
    }

    #[test]
    fn a_failed_task_says_why_and_gone_work_says_it_is_gone() {
        let mut prev = Task::new("desktop", "x");
        prev.state = TaskState::Failed;
        prev.error = Some("the build broke".into());
        let b = block(&prev, Some(Work::Gone));
        assert!(b.contains("That task failed: the build broke"), "{b}");
        assert!(b.contains("no longer available"), "{b}");
    }
}
