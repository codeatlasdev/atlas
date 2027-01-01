//! Review evidence: a task that changes `.atlas/crew.yaml` in its own work says so.
//!
//! The file steers the next task of every crewmate on the repository (its gate, its `done`, the rules it adds), so a
//! change to it is the one thing in a pull request a reviewer must not miss. When a task ends, the runner compares
//! the file with the base the task's work is measured against (`runner::guard`'s base: where the branch left its
//! upstream) and, when it differs, writes it into the task's result and the audit (`project_profile_changed`:
//! `task_id`, `status`, `fields`). There is no review object on a task yet (W4); this is the text it will quote.

use std::path::Path;

use super::PATH;
use crate::crew::gitrun::Git;
use crate::crew::spawn::layout;

/// How the file differs from the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    /// `added`, `deleted` or `changed`.
    pub status: &'static str,
    /// The top-level keys of the file whose lines changed (`gate`, `deny`...), in file order.
    pub fields: Vec<String>,
}

impl Change {
    /// The sentence appended to the task's result.
    pub(crate) fn note(&self) -> String {
        let what = match self.status {
            "added" => "adds",
            "deleted" => "deletes",
            _ => "changes",
        };
        let fields = if self.fields.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.fields.join(", "))
        };
        format!(
            "\n\n[Atlas: this task {what} {PATH}{fields}. The file steers the next task on this repository (its gate, \
             what done means, the rules it adds; an allow there is ignored): review that diff first.]"
        )
    }
}

/// What `git diff` of the file says, or `None` when it did not change. The diff is taken with the whole file as
/// context, so a changed line of a list is attributed to the key that opens the list.
pub(crate) fn parse_diff(diff: &str) -> Option<Change> {
    if !diff.lines().any(|l| l.starts_with("diff --git ")) {
        return None;
    }
    let status = if diff.lines().any(|l| l.starts_with("new file mode")) {
        "added"
    } else if diff.lines().any(|l| l.starts_with("deleted file mode")) {
        "deleted"
    } else {
        "changed"
    };
    let (mut fields, mut key) = (Vec::<String>::new(), String::new());
    let mut in_hunk = false;
    for l in diff.lines() {
        if l.starts_with("@@") {
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        let (mark, text) = l.split_at(l.chars().next().map_or(0, char::len_utf8));
        // A line that starts in the first column and is `key:` opens a field; the lines under it belong to it.
        if let Some(k) = top_key(text) {
            key = k;
        }
        if matches!(mark, "+" | "-") && !key.is_empty() && !fields.contains(&key) {
            fields.push(key.clone());
        }
    }
    Some(Change { status, fields })
}

fn top_key(line: &str) -> Option<String> {
    let first = line.chars().next()?;
    if first.is_whitespace() || matches!(first, '#' | '-') {
        return None;
    }
    let (key, _) = line.split_once(':')?;
    (!key.contains(char::is_whitespace)).then(|| key.to_string())
}

/// The change the task made to the profile in `dir`, measured from `base` (the commit its work starts at).
pub(crate) async fn changed(git: &Git, dir: &Path, base: &str, to: Option<&str>) -> Option<Change> {
    let mut args = vec![
        "diff",
        "--no-color",
        "--no-renames",
        "--no-ext-diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "-U100000",
        base,
    ];
    args.extend(to);
    args.extend(["--", PATH]);
    let diff = git
        .run(Some(dir), &args)
        .await
        .ok()
        .filter(|o| o.status.success())?;
    if let Some(change) = parse_diff(&String::from_utf8_lossy(&diff.stdout)) {
        return Some(change);
    }
    // Between two trees every new file is in the diff. Else a file the task made and did not add to the index is not.
    if to.is_some() {
        return None;
    }
    let untracked = git
        .run(
            Some(dir),
            &[
                "ls-files",
                "-z",
                "--others",
                "--exclude-standard",
                "--",
                PATH,
            ],
        )
        .await
        .ok()
        .filter(|o| o.status.success() && !o.stdout.is_empty())?;
    drop(untracked);
    // tree-access: the crewmate's own file, read beneath its work tree with no link followed
    let text = layout::read_beneath(dir, PATH, super::MAX_FILE).unwrap_or_default();
    let mut fields: Vec<String> = vec![];
    for k in text.lines().filter_map(top_key) {
        if !fields.contains(&k) {
            fields.push(k);
        }
    }
    Some(Change {
        status: "added",
        fields,
    })
}
