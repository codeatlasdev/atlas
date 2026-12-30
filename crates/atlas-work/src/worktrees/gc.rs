//! `atlas work clean`: landed worktrees go through [`done`](super::done); idle ones give back only what their tools rebuild.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::done::{self, Proof};
use super::git::git;
use super::journal;
use super::repo::{Ctx, Refusal, Repo, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Remove,
    Trim,
    Keep,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub name: String,
    pub path: String,
    pub action: Action,
    /// The code of what keeps it (`done`'s), when something does.
    pub reason: Option<&'static str>,
    /// What makes it safe to remove.
    pub proof: Option<Proof>,
    /// Physical bytes this frees; blocks shared with a clone are not counted.
    pub bytes: u64,
    /// The time to measure ran out: there is at least `bytes`.
    #[serde(skip)]
    pub at_least: bool,
    /// What `trim` deletes, relative to the worktree.
    pub folders: Vec<String>,
    /// Unix seconds of the last work seen in it.
    pub last_used: Option<u64>,
}

/// Its work is on the base: a merged pull request, or content that is there and a branch that did commit something
/// (a new worktree has its content on the base too).
async fn landed(t: &Tree, proof: Proof) -> bool {
    if proof == Proof::MergedPr {
        return true;
    }
    let Some(branch) = &t.branch else {
        return false;
    };
    let Ok(log) = git(
        &t.path,
        &[
            "reflog",
            "show",
            "--format=%gs",
            &format!("refs/heads/{branch}"),
        ],
    )
    .await
    else {
        return false;
    };
    if !log.lines().any(|l| l.starts_with("commit")) {
        return false;
    }
    let base = super::git::default_base(&t.path).await;
    let Ok(tree) = git(&t.path, &["rev-parse", &format!("{base}^{{tree}}")]).await else {
        return false;
    };
    git(
        &t.path,
        &["merge-tree", "--write-tree", "--no-messages", &base, "HEAD"],
    )
    .await
    .is_ok_and(|m| m.trim() == tree.trim())
}

/// `CACHEDIR.TAG` folders and `node_modules`, none holding a tracked file.
async fn rebuildable(wt: &Path) -> Vec<String> {
    let root = wt.to_path_buf();
    let found = tokio::task::spawn_blocking(move || marked(&root))
        .await
        .unwrap_or_default();
    let mut out = Vec::new();
    for rel in found {
        if git(wt, &["ls-files", "--", &rel])
            .await
            .is_ok_and(|s| s.is_empty())
        {
            out.push(rel);
        }
    }
    out.sort();
    out
}

fn marked(wt: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![wt.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) || e.file_name() == ".git" {
                continue;
            }
            let path = e.path();
            if e.file_name() == "node_modules" || path.join("CACHEDIR.TAG").is_file() {
                if let Ok(rel) = path.strip_prefix(wt) {
                    found.push(rel.to_string_lossy().into_owned());
                }
            } else {
                todo.push(path);
            }
        }
    }
    found
}

/// Every worktree but the primary, judged at once; with `apply`, what can go goes, one at a time, and `done` hears of
/// each as it happens. What fails for one stays with that one. Each row is measured as soon as it is judged; with
/// `within`, only until that long after the start, and a row then says `at_least`.
pub async fn gc(
    ctx: &Ctx,
    repo: &Repo,
    apply: bool,
    idle: Duration,
    within: Option<Duration>,
    done: &dyn Fn(&Row),
) -> Result<Vec<Row>, Refusal> {
    let until = within.map(|d| Instant::now() + d);
    let mut broken = HashMap::new();
    if apply {
        let _ = git(&repo.root, &["fetch", "-q", "--prune", "origin"]).await;
        journal::expire(&ctx.base, &repo.root);
        // A removal that was killed left its files in the journal: they go back before anything is judged.
        for t in &repo.trees {
            if let Err(e) = journal::recover(&ctx.base, &repo.root, &t.path).await {
                broken.insert(t.path.clone(), e.code);
            }
        }
    }
    let hub = done::Hub::read(ctx, repo).await;
    let cwds = done::working_dirs();
    let cores = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
    let turns = tokio::sync::Semaphore::new(cores * 2);
    let others = repo.trees.iter().filter(|t| !t.main && t.path.is_dir());
    let looked = crate::status::all(others.map(|t| {
        let (turns, hub, cwds, broken) = (&turns, &hub, &cwds, &broken);
        async move {
            let _turn = turns.acquire().await;
            let (mut row, sizes) = match broken.get(&t.path) {
                Some(code) => (
                    Row {
                        reason: Some(code),
                        ..Row::new(t)
                    },
                    Sizes::default(),
                ),
                None => look(ctx, repo, t, idle, hub, cwds).await,
            };
            drop(_turn);
            measure(&mut row, sizes, until).await;
            (t, row)
        }
    }))
    .await;
    let mut rows = Vec::with_capacity(looked.len());
    for (t, mut row) in looked {
        if apply && row.action != Action::Keep {
            act(ctx, repo, t, &hub, &mut row).await;
            done(&row);
        }
        rows.push(row);
    }
    // Landed ones go first, then the biggest.
    rows.sort_by_key(|r| (r.action != Action::Remove, std::cmp::Reverse(r.bytes)));
    Ok(rows)
}

/// What a row frees: what is under `freed`, less what under `kept` goes to the journal and stays on the disk.
#[derive(Default)]
struct Sizes {
    freed: Vec<PathBuf>,
    kept: Vec<PathBuf>,
}

/// Size walks at once: more only wait for each other inside the file system.
static WALKS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

async fn measure(row: &mut Row, sizes: Sizes, until: Option<Instant>) {
    if sizes.freed.is_empty() {
        return;
    }
    let _turn = WALKS.acquire().await;
    let walked = tokio::task::spawn_blocking(move || {
        // What is kept is listed first: a part of it never makes `at least` say more than there is.
        let taken = sizes.freed.len();
        let mut roots = sizes.freed;
        roots.extend(sizes.kept);
        let found = atlas_core::sys::dirsize::reclaimable(&roots, until);
        let (freed, kept) = found.split_at(taken);
        let total = |f: &[atlas_core::sys::dirsize::Freed]| f.iter().map(|f| f.bytes).sum::<u64>();
        (
            total(freed).saturating_sub(total(kept)),
            found.iter().any(|f| !f.whole),
        )
    })
    .await;
    if let Ok((bytes, cut)) = walked {
        (row.bytes, row.at_least) = (bytes, cut);
    }
}

impl Row {
    fn new(t: &Tree) -> Self {
        Self {
            name: t.name(),
            path: t.path.to_string_lossy().into_owned(),
            action: Action::Keep,
            reason: None,
            proof: None,
            bytes: 0,
            at_least: false,
            folders: Vec::new(),
            last_used: None,
        }
    }
}

/// What would happen to `t`, and what there is to measure for it. Changes nothing.
async fn look(
    ctx: &Ctx,
    repo: &Repo,
    t: &Tree,
    idle: Duration,
    hub: &done::Hub,
    cwds: &done::Cwds,
) -> (Row, Sizes) {
    let mut row = Row::new(t);
    let mut sizes = Sizes::default();
    let used = last_used(t).await;
    row.last_used = used.and_then(|at| Some(at.duration_since(UNIX_EPOCH).ok()?.as_secs()));
    let verdict = done::judge(ctx, repo, t, Some(hub), cwds).await;
    let mut kept = Vec::new();
    let remove = match verdict {
        Ok(v) if landed(t, v.proof).await => {
            row.proof = Some(v.proof);
            kept = v.kept;
            true
        }
        Ok(_) => false,
        Err(e) => {
            row.reason = Some(e.code);
            false
        }
    };
    if remove {
        // What goes to the journal stays on the disk for 14 days.
        row.action = Action::Remove;
        sizes.freed.push(t.path.clone());
        sizes.kept = kept.iter().map(|rel| t.path.join(rel)).collect();
    } else if !matches!(row.reason, Some("wt.locked" | "wt.process" | "wt.nested"))
        // Unknown is not idle.
        && used.is_some_and(|at| at.elapsed().unwrap_or_default() >= idle)
    {
        // Idle: nobody inside, nobody else's lock and no work for a while.
        row.folders = rebuildable(&t.path).await;
        if !row.folders.is_empty() {
            row.action = Action::Trim;
            sizes.freed = row.folders.iter().map(|rel| t.path.join(rel)).collect();
        }
    }
    (row, sizes)
}

/// Does what [`look`] said, after asking again: somebody may have come in since.
async fn act(ctx: &Ctx, repo: &Repo, t: &Tree, hub: &done::Hub, row: &mut Row) {
    let cwds = done::working_dirs();
    let failed = match row.action {
        Action::Remove => match done::judge(ctx, repo, t, Some(hub), &cwds).await {
            Ok(v) => done::remove(ctx, repo, t, v).await.err().map(|e| e.code),
            Err(e) => Some(e.code),
        },
        Action::Trim => match done::processes_inside(&t.path, &cwds) {
            Ok(inside) if inside.is_empty() => row
                .folders
                .iter()
                .any(|rel| std::fs::remove_dir_all(t.path.join(rel)).is_err())
                .then_some("wt.unknown"),
            _ => Some("wt.process"),
        },
        Action::Keep => None,
    };
    if failed.is_some() {
        (row.action, row.reason, row.bytes) = (Action::Keep, failed, 0);
    }
}

/// The newest sign of work: the index, the reflog of HEAD and the changed files.
async fn last_used(t: &Tree) -> Option<SystemTime> {
    let dir = git(&t.path, &["rev-parse", "--absolute-git-dir"])
        .await
        .ok()?;
    let status = [
        "--no-optional-locks",
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
    ];
    let changed = git(&t.path, &status).await.ok()?;
    let git_dir = Path::new(dir.trim());
    [git_dir.join("index"), git_dir.join("logs/HEAD")]
        .into_iter()
        .chain(
            changed
                .split('\0')
                .filter_map(|l| l.get(3..))
                .map(|p| t.path.join(p)),
        )
        .filter_map(|p| std::fs::symlink_metadata(p).ok()?.modified().ok())
        .max()
}
