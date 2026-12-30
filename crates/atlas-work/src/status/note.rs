//! What an agent is told when it starts: who else is changing files where it is. Local git only, no network, and
//! never at the price of the session: past its budget it says nothing.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::time::Instant;

use super::cache::Cache;
use super::holder::{Holder, Transcripts};
use super::run::Git;
use super::trees::{AgainstBase, Listed, against_base, base_of, containing, list, processes};
use super::{Base, OnBase, activity, all, folder, overlap};
use crate::worktrees::repo::Caller;

const NAMED: usize = 3;
const FILES: usize = 2;
/// The whole note, git included.
const BUDGET: Duration = Duration::from_millis(270);
/// A worktree touched this recently is worth naming though nothing is inside it now.
const RECENT_S: u64 = 24 * 3600;

/// The folder of a changed file; a file at the top is only itself, or every worktree would share its "folder".
fn area(file: &str) -> &str {
    file.rsplit_once('/').map_or(file, |(dir, _)| dir)
}

struct Note<'a> {
    git: Git,
    base: Base,
    base_tree: String,
    known: Cache<AgainstBase>,
    cwd: &'a Path,
}

impl Note<'_> {
    async fn committed(&self, t: &Listed) -> Vec<String> {
        overlap::committed(&self.git, self.cwd, &self.base.sha, &t.head)
            .await
            .unwrap_or_default()
    }

    async fn uncommitted(&self, t: &Listed) -> Vec<String> {
        let dir = Path::new(&t.path);
        let mut files = overlap::uncommitted(&self.git, dir)
            .await
            .unwrap_or_default();
        overlap::expand(&self.git, dir, &mut files).await;
        files
    }

    /// Landed commits still differ from the merge base; what they changed is the base's now. Asked only of a
    /// worktree that would be named, since it is the dear question.
    async fn landed(&self, t: &Listed) -> bool {
        if self.known.landed.contains(&t.head) {
            return true;
        }
        against_base(
            &self.git,
            self.cwd,
            &self.base,
            &self.base_tree,
            &t.head,
            &self.known.base,
        )
        .await
        .is_ok_and(|a| !matches!(a.on_base, Some(OnBase::No)))
    }

    /// The worktrees somebody may be in: a process inside, a session writing, or touched in the last day.
    fn candidates<'t>(&self, trees: &'t [Listed], me: usize, home: &Path) -> Vec<&'t Listed> {
        let now = activity::now();
        let paths: Vec<&str> = trees.iter().map(|t| t.path.as_str()).collect();
        let inside = processes(&paths);
        let transcripts = OnceCell::new();
        let mut found: Vec<(u64, &Listed)> = trees
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != me)
            .filter_map(|(i, t)| {
                let touched = activity::of_git(Path::new(&t.path)).unwrap_or_default();
                let alive = || {
                    inside.as_ref().is_some_and(|c| c[i] > 0)
                        || t.lock
                            .as_deref()
                            .map(Holder::of)
                            .filter(|h| h.kind == "session")
                            .and_then(|h| {
                                transcripts
                                    .get_or_init(|| Transcripts::read(home))
                                    .alive(h.id.as_deref()?)
                            })
                            == Some(true)
                };
                (now.saturating_sub(touched) <= RECENT_S || alive()).then_some((touched, t))
            })
            .collect();
        found.sort_by_key(|(touched, _)| std::cmp::Reverse(*touched));
        found.into_iter().map(|(_, t)| t).collect()
    }
}

fn shared(files: &[String], mine: &BTreeSet<&str>) -> BTreeSet<String> {
    files
        .iter()
        .filter(|f| mine.contains(area(f)))
        .cloned()
        .collect()
}

async fn note(cwd: &Path, home: &Path, soft: Instant) -> Option<String> {
    let git = Git::new();
    let trees = list(&git, cwd).await.ok()?;
    let me = containing(&trees, cwd)?;
    let base = base_of(&git, cwd).await?;
    let tree = format!("{}^{{tree}}", base.sha);
    let base_tree = git.ok(cwd, &["rev-parse", &tree]).await.ok()?;
    let note = Note {
        // Read, never written: this asks too little to say which answers are old.
        known: Cache::read(&git, cwd).await,
        base_tree: base_tree.trim().to_string(),
        git,
        base,
        cwd,
    };
    let (loose, mut committed) =
        tokio::join!(note.uncommitted(&trees[me]), note.committed(&trees[me]));
    if !committed.is_empty() && note.landed(&trees[me]).await {
        committed.clear();
    }
    let files: Vec<&str> = loose.iter().chain(&committed).map(String::as_str).collect();
    let board = crate::board::note(cwd, &files, &Caller::from_env(|k| std::env::var(k).ok()));
    let mine: BTreeSet<&str> = files.iter().map(|f| area(f)).collect();
    let near = near_note(&note, &trees, me, home, &mine, soft).await;
    match (board, near) {
        (Some(board), Some(near)) => Some(format!("{board}\n{near}")),
        (board, near) => board.or(near),
    }
}

/// The other worktrees that change files in the folders of `mine`.
async fn near_note(
    note: &Note<'_>,
    trees: &[Listed],
    me: usize,
    home: &Path,
    mine: &BTreeSet<&str>,
    soft: Instant,
) -> Option<String> {
    if mine.is_empty() {
        return None;
    }
    let near = note.candidates(trees, me, home);
    let mut found: Vec<(usize, BTreeSet<String>)> = Vec::new();
    // Commits first: they are cheap. Then what is loose, for as long as there is time.

    for (i, chunk) in near.chunks(8).enumerate() {
        let hits = all(chunk.iter().map(|t| async move {
            let files = shared(&note.committed(t).await, mine);
            if files.is_empty() || note.landed(t).await {
                BTreeSet::new()
            } else {
                files
            }
        }));
        let Ok(hits) = tokio::time::timeout_at(soft, hits).await else {
            break;
        };
        found.extend(
            hits.into_iter()
                .enumerate()
                .map(|(j, files)| (i * 8 + j, files))
                .filter(|(_, files)| !files.is_empty()),
        );
        if found.len() >= NAMED {
            break;
        }
    }
    for (i, chunk) in near.chunks(4).enumerate() {
        if found.len() >= NAMED {
            break;
        }
        let hits = all(chunk
            .iter()
            .map(|t| async move { shared(&note.uncommitted(t).await, mine) }));
        let Ok(hits) = tokio::time::timeout_at(soft, hits).await else {
            break;
        };
        for (j, files) in hits.into_iter().enumerate() {
            let at = i * 4 + j;
            if !files.is_empty() && !found.iter().any(|(k, _)| *k == at) {
                found.push((at, files));
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    found.sort_by_key(|(i, _)| *i);
    let mut out = String::from("Other worktrees change files under the same folders as yours:");
    for (i, files) in found.iter().take(NAMED) {
        let t = near[*i];
        let who = t
            .branch
            .as_deref()
            .or_else(|| folder(&t.path))
            .unwrap_or("?");
        let named: Vec<&str> = files.iter().take(FILES).map(String::as_str).collect();
        let more = if files.len() > FILES { ", …" } else { "" };
        out.push_str(&format!("\n- {who}: {}{more}", named.join(", ")));
    }
    out.push_str("\nConflicts and next commands: atlas work status");
    Some(out)
}

pub(super) fn within(cwd: PathBuf, home: PathBuf, budget: Duration) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    // Its own thread: the caller may be inside a runtime, and a slow disk must not hold the session.
    std::thread::spawn(move || {
        let said = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()
            .and_then(|rt| {
                rt.block_on(async {
                    let soft = Instant::now() + budget.mul_f32(0.75);
                    tokio::time::timeout(budget, note(&cwd, &home, soft))
                        .await
                        .ok()
                        .flatten()
                })
            });
        let _ = tx.send(said);
    });
    rx.recv_timeout(budget).ok().flatten()
}

/// At most five lines for the start of a session; `None` when nobody else is near, or when finding out takes longer
/// than a session start can wait. Blocks the caller, and may be called from inside a runtime.
pub fn session_note(cwd: &Path) -> Option<String> {
    let home = dirs::home_dir().unwrap_or_default();
    within(cwd.to_path_buf(), home, BUDGET)
}
