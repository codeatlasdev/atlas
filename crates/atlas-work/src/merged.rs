//! Which commits a merged pull request already brought in. A branch that went in as part of a batch, or was squashed
//! under another name, still looks unmerged to git; the head GitHub recorded for the merged pull request contains it.

use std::collections::HashSet;
use std::path::Path;

use crate::status::run::feed;

const TIMEOUT_S: u64 = 20;

async fn git(repo: &Path, args: &[&str], input: &str) -> Result<String, String> {
    let o = feed(Path::new("git"), repo, args, input, TIMEOUT_S).await?;
    if o.code == Some(0) {
        Ok(o.stdout)
    } else {
        Err(format!("git {}: {}", args[1], o.stderr.trim()))
    }
}

/// Of `heads`, those equal to or an ancestor of one of `merged` (the heads of pull requests merged into the base
/// branch). A merged head this clone does not have proves nothing. A commit found here stays found for good.
pub async fn landed(
    repo: &Path,
    heads: &[&str],
    merged: &[&str],
) -> Result<HashSet<String>, String> {
    if heads.is_empty() || merged.is_empty() {
        return Ok(HashSet::new());
    }
    let asked: String = merged.iter().map(|id| format!("{id}\n")).collect();
    let here = git(
        repo,
        &["--no-optional-locks", "cat-file", "--batch-check"],
        &asked,
    )
    .await?;
    let mut range: String = heads.iter().map(|id| format!("{id}\n")).collect();
    let mut any = false;
    for line in here.lines() {
        let mut words = line.split(' ');
        if let (Some(id), Some("commit")) = (words.next(), words.next()) {
            range.push_str(&format!("^{id}\n"));
            any = true;
        }
    }
    if !any {
        return Ok(HashSet::new());
    }
    // One walk for all of them: what is listed is in none of the merged heads.
    let outside = git(
        repo,
        &["--no-optional-locks", "rev-list", "--stdin"],
        &range,
    )
    .await?;
    let outside: HashSet<&str> = outside.lines().collect();
    Ok(heads
        .iter()
        .filter(|id| !outside.contains(*id))
        .map(|id| (*id).to_string())
        .collect())
}
