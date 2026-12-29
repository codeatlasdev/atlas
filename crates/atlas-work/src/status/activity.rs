//! When a worktree was last worked in, and which part of the answer its row belongs to.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::{OnBase, Row};

/// A row nobody has worked in for this long is idle.
pub(super) const STALE_S: u64 = 7 * 24 * 3600;

/// The parts of the answer, in the order they are shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// The caller's worktree.
    Here,
    Working,
    NeedsYou,
    #[default]
    Idle,
    CanGo,
}

pub(super) fn now() -> u64 {
    seconds(SystemTime::now()).unwrap_or_default()
}

fn seconds(t: SystemTime) -> Option<u64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

fn modified(path: &Path) -> Option<u64> {
    seconds(path.symlink_metadata().ok()?.modified().ok()?)
}

/// The `.git` directory of the worktree at `dir`, without starting git.
fn git_dir(dir: &Path) -> Option<PathBuf> {
    let dot = dir.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(dot).ok()?;
    Some(dir.join(text.strip_prefix("gitdir:")?.trim()))
}

/// When HEAD last moved. Not the index: anybody's `git status` rewrites it.
pub(super) fn of_git(dir: &Path) -> Option<u64> {
    modified(&git_dir(dir)?.join("logs/HEAD"))
}

/// The newest of the changed files; a removed one left its mark on its folder.
pub(super) fn of_files(dir: &Path, files: &[String]) -> Option<u64> {
    files
        .iter()
        .filter_map(|f| {
            let path = dir.join(f);
            modified(&path).or_else(|| modified(path.parent()?))
        })
        .max()
}

/// Someone else holds it and nothing says they are gone.
pub(super) fn held_elsewhere(row: &Row) -> bool {
    row.worktree
        .as_ref()
        .is_some_and(|w| w.holder.is_some() && !w.mine && w.alive != Some(false))
}

pub(super) fn group(row: &Row, here: bool, now: u64) -> Group {
    let stale = row
        .last_activity
        .is_some_and(|t| now.saturating_sub(t) > STALE_S);
    if here {
        return Group::Here;
    }
    let landed = matches!(row.on_base, Some(OnBase::New | OnBase::Yes));
    let mut only_here = false;
    if let Some(w) = &row.worktree {
        // The caller's own lock says nothing about work going on: something has to be inside.
        let inside = !row.agents.is_empty() || w.processes.is_some_and(|n| n > 0);
        if w.alive == Some(true) && (inside || !w.mine) {
            return Group::Working;
        }
        let just_made = w.mine && matches!(row.on_base, Some(OnBase::New)) && !stale;
        if !w.main && w.dirty == Some(0) && landed && !just_made && !held_elsewhere(row) {
            return Group::CanGo;
        }
        // What could not be read counts as work.
        only_here = w.dirty != Some(0) || (w.unpushed != Some(0) && !landed);
    }
    if row.needs_person && !held_elsewhere(row) && (!stale || only_here) {
        Group::NeedsYou
    } else {
        Group::Idle
    }
}
