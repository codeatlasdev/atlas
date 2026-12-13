//! The issues and pull requests a crewmate's own tasks created on GitHub (#1058).
//!
//! Every crewmate acts as the same GitHub login, so the author of an issue says nothing about which crewmate wrote it.
//! What does is the task: `gh issue create` and `gh pr create` print the URL of what they made, and the command
//! tape sees both. [`note`] reads the tape and keeps `owner/repo#number` in the crewmate's own file
//! (`<crewmate dir>/github_created.jsonl`, [`Claims`]: durable, bounded), so the record survives the tape (dropped when
//! the task ends, lost in a restart). The gate (`triggers::gate`) then does not start `issue_opened`, `pr_opened`,
//! `issue_assigned` or `pr_review_requested` on a number the crewmate itself created. The record is per creator:
//! another crewmate listening for the same event has no such number in its file and still starts.
//!
//! Only what a task of the crewmate is seen to create is recorded, never a login or a whole group, so nothing a
//! person opens is ever mistaken for the crewmate's own work. A command that did not print the new URL (it failed, or
//! it found the pull request that existed) records nothing.

use super::claims::Claims;
use super::store::CrewStore;

/// What a creation command is, as the tape's command text says it, and the part of the URL that names what it made.
const COMMANDS: [(&str, &str); 2] = [("gh issue create", "issues"), ("gh pr create", "pull")];

/// The key of an issue or PR: the repository (GitHub's names ignore case) and the number.
pub(crate) fn key(repo: &str, number: u64) -> String {
    format!("{}#{number}", repo.to_ascii_lowercase())
}

fn claims(store: &CrewStore, crewmate_id: &str) -> Claims {
    Claims::at(store.crewmate_dir(crewmate_id).join("github_created.jsonl"))
}

/// Whether a task of `crewmate_id` created `repo#number`.
pub(crate) fn made(store: &CrewStore, crewmate_id: &str, repo: &str, number: u64) -> bool {
    claims(store, crewmate_id)
        .keys()
        .contains(&key(repo, number))
}

/// The issues and PRs `command` made, read from what it printed: every URL of the kind the command makes, as
/// `(owner/repo, number)`. A command that failed (the tape marks it), or whose output says the pull request already
/// exists (that one is somebody's, made earlier), made nothing.
pub(crate) fn made_by(command: &str, output: &str) -> Vec<(String, u64)> {
    // The command first: it is short, the output may be 16 KB, and the tape asks this for every command it holds.
    let mut parts = COMMANDS
        .iter()
        .filter(|(cmd, _)| command.contains(cmd))
        .map(|(_, part)| *part)
        .peekable();
    if parts.peek().is_none()
        || output.contains(super::runner::FAILURE_MARK)
        || output.contains("already exists")
    {
        return vec![];
    }
    parts
        .flat_map(|part| {
            output
                .split_whitespace()
                .filter_map(move |w| url_of(w, part))
        })
        .collect()
}

/// `(owner/repo, number)` of a word that is `https://<host>/<owner>/<repo>/<part>/<number>`.
fn url_of(word: &str, part: &str) -> Option<(String, u64)> {
    let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let mut segs = word.strip_prefix("https://")?.split('/');
    let (_host, owner, repo, kind, number) = (
        segs.next()?,
        segs.next()?,
        segs.next()?,
        segs.next()?,
        segs.next()?,
    );
    if segs.next().is_some() || kind != part || owner.is_empty() || repo.is_empty() {
        return None;
    }
    let number = number
        .chars()
        .all(|c| c.is_ascii_digit())
        .then(|| number.parse().ok())
        .flatten()?;
    Some((format!("{owner}/{repo}"), number))
}

/// Keep what the tape shows task `task_id` of `crewmate_id` created so far. Called with every tool call that ends and
/// again before the tape is dropped, so a number is on disk before the event GitHub sends for it is decided; keys
/// already kept are not written again.
pub(crate) fn note(hub: &crate::server::Hub, crewmate_id: &str, task_id: &str) {
    let made = hub.crew.tape.created(task_id);
    if made.is_empty() {
        return;
    }
    // A crewmate that was deleted while its task ended has no folder to write in.
    // tree-access: hostd's own folder of the crewmate in the crew store, never its working tree
    if !hub.crew.store.crewmate_dir(crewmate_id).is_dir() {
        return;
    }
    let log = claims(&hub.crew.store, crewmate_id);
    for (repo, number) in made {
        if let Err(e) = log.claim(&key(&repo, number)) {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {crewmate_id}: cannot record that it created {repo}#{number}: {e}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_a_create_command_printed_is_what_it_made() {
        let issue = "https://github.com/codeatlasdev/atlas/issues/1058\n";
        assert_eq!(
            made_by("gh issue create --title x --body y", issue),
            [("codeatlasdev/atlas".to_string(), 1058)]
        );
        let pr = "Creating pull request for feat/x into main in codeatlasdev/atlas\n\nhttps://github.com/codeatlasdev/atlas/pull/7\n";
        assert_eq!(
            made_by("cd /w && gh pr create --fill", pr),
            [("codeatlasdev/atlas".to_string(), 7)]
        );
        // A loop makes several.
        let two = "https://github.com/o/r/issues/1\nhttps://github.com/o/r/issues/2\n";
        assert_eq!(
            made_by("for i in 1 2; do gh issue create; done", two).len(),
            2
        );
    }

    #[test]
    fn only_the_kind_the_command_makes_counts() {
        // `gh pr create` says nothing about issues, and no creation command is no creation.
        assert!(made_by("gh pr create", "https://github.com/o/r/issues/5").is_empty());
        assert!(made_by("gh issue view 5", "https://github.com/o/r/issues/5").is_empty());
        assert!(made_by("echo gh issue create", "").is_empty());
    }

    #[test]
    fn a_failed_or_already_existing_pull_request_is_not_a_creation() {
        let failed = format!(
            "https://github.com/o/r/pull/9\n{}",
            super::super::runner::FAILURE_MARK
        );
        assert!(made_by("gh pr create", &failed).is_empty());
        let exists = "a pull request for branch \"x\" into branch \"main\" already exists:\nhttps://github.com/o/r/pull/9";
        assert!(made_by("gh pr create", exists).is_empty());
    }

    #[test]
    fn a_url_of_something_else_is_not_a_number() {
        for w in [
            "https://github.com/o/r/pull/x",
            "https://github.com/o/r/pull/1/files",
            "https://github.com/o/pull/1",
            "http://github.com/o/r/pull/1",
        ] {
            assert_eq!(url_of(w, "pull"), None, "{w}");
        }
        assert_eq!(
            url_of("(https://github.com/o/r/pull/12).", "pull"),
            Some(("o/r".into(), 12))
        );
    }

    #[test]
    fn the_key_ignores_the_case_of_the_repository() {
        assert_eq!(key("CodeAtlasDev/Atlas", 3), key("codeatlasdev/atlas", 3));
    }
}
