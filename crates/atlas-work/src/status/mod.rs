//! Every worktree of a repository and every open pull request without one, read live from git, the system, hostd
//! and GitHub. Nothing is stored. A source that cannot be read is named in `missing`, never taken as "nothing".

mod activity;
mod cache;
pub mod decide;
mod github;
mod holder;
mod note;
mod overlap;
pub(crate) mod run;
#[cfg(all(test, unix))]
mod tests;
mod trees;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use atlas_core::heavy;
use serde::{Deserialize, Serialize};

pub use activity::Group;
pub use decide::{Ci, CiState, Next, OnBase, Why};
pub use holder::{Caller, Holder};
pub use note::session_note;
pub use overlap::Overlap;

use crate::check::{self, Proven};
use cache::Cache;
use run::Git;
use trees::{AgainstBase, Listed, against_base, base_of, list, processes, read_tree};

/// A live agent as hostd's `agents_overview` lists it. `project` and `worktree` are folder names.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub agent: String,
    pub title: Option<String>,
    pub state: String,
    pub now: serde_json::Value,
    pub needs: Option<String>,
    pub project: Option<String>,
    pub worktree: Option<String>,
    pub pane: Option<String>,
}

/// What this crate cannot know, and what tests replace.
pub struct Options {
    /// `Err`: why hostd did not answer.
    pub agents: Result<Vec<Agent>, String>,
    /// The services of `atlas dev` that failed; `Err` when its state cannot be read.
    pub failed_services: Result<Vec<String>, String>,
    pub gh: PathBuf,
    /// Where the agents keep their transcripts.
    pub home: PathBuf,
    pub caller: Caller,
}

impl Options {
    pub fn new(
        agents: Result<Vec<Agent>, String>,
        failed_services: Result<Vec<String>, String>,
    ) -> Self {
        Self {
            agents,
            failed_services,
            gh: "gh".into(),
            home: dirs::home_dir().unwrap_or_default(),
            caller: Caller::from_env(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Document {
    pub ok: bool,
    pub base: Option<Base>,
    pub rows: Vec<Row>,
    pub machine: Machine,
    pub missing: Vec<Missing>,
    /// The holds, claims and known failures of the board of the repository that have not ended.
    pub board: Vec<crate::board::Entry>,
}

#[derive(Debug, Serialize)]
pub struct Base {
    #[serde(rename = "ref")]
    pub name: String,
    pub sha: String,
}

#[derive(Debug, Serialize)]
pub struct Missing {
    /// `github`, `hostd`, `git`, `base`, `board` or `services`.
    pub source: &'static str,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct Machine {
    pub heavy_running: usize,
    pub heavy_queued: usize,
    pub disk_free_bytes: Option<u64>,
    pub failed_services: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub branch: Option<String>,
    pub head: String,
    pub worktree: Option<Worktree>,
    pub behind: Option<usize>,
    pub conflicts: Option<Vec<String>>,
    pub on_base: Option<OnBase>,
    pub pr: Option<Pr>,
    pub ci: Option<Ci>,
    /// Unix seconds: the newest of the HEAD reflog and the changed files. `null` with no worktree.
    pub last_activity: Option<u64>,
    pub group: Group,
    /// The last `atlas work check` of the tree of HEAD: asked of clean rows somebody may act on.
    pub proof: Option<Proven>,
    pub agents: Vec<Agent>,
    pub overlaps: Vec<Overlap>,
    pub next: Option<String>,
    pub why: String,
    pub why_code: &'static str,
    #[serde(skip)]
    pub reason: Why,
    pub needs_person: bool,
}

#[derive(Debug, Serialize)]
pub struct Worktree {
    pub path: String,
    pub main: bool,
    pub holder: Option<Holder>,
    pub mine: bool,
    /// Whether the holder is there: an agent or a process inside, or a session writing. `null` when unknown.
    pub alive: Option<bool>,
    pub processes: Option<usize>,
    pub dirty: Option<usize>,
    pub unpushed: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    pub head: String,
    pub draft: bool,
    pub mergeable: String,
}

/// The repository itself could not be read: the only failure of the command.
#[derive(Debug)]
pub struct Unreadable(pub String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

/// Drives futures together and keeps their order; a semaphore is the cap.
pub(crate) async fn all<F: Future>(futures: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    let mut pinned: Vec<_> = futures.into_iter().map(|f| Some(Box::pin(f))).collect();
    let mut done: Vec<Option<F::Output>> = pinned.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut waiting = false;
        for (slot, out) in pinned.iter_mut().zip(&mut done) {
            if let Some(f) = slot {
                match f.as_mut().poll(cx) {
                    std::task::Poll::Ready(v) => {
                        *out = Some(v);
                        *slot = None;
                    }
                    std::task::Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    done.into_iter().flatten().collect()
}

fn folder(path: &str) -> Option<&str> {
    Path::new(path).file_name()?.to_str()
}

fn agents_of(agents: &[Agent], project: Option<&str>, path: &str, main: bool) -> Vec<Agent> {
    let worktree = if main { None } else { folder(path) };
    agents
        .iter()
        .filter(|a| a.project.as_deref() == project && a.worktree.as_deref() == worktree)
        .cloned()
        .collect()
}

fn decided(mut row: Row, base: &str, blind: bool) -> Row {
    let next = decide::decide(&decide::Facts {
        branch: row.branch.as_deref(),
        tree: row.worktree.as_ref().map(|w| decide::Tree {
            path: &w.path,
            main: w.main,
            // A holder that is gone holds nothing.
            locked: w.holder.is_some() && w.alive != Some(false),
            mine: w.mine,
            processes: w.processes,
            dirty: w.dirty,
            unpushed: w.unpushed,
        }),
        base,
        behind: row.behind,
        conflicts: row.conflicts.as_deref().unwrap_or_default(),
        on_base: row.on_base.clone(),
        pr: row
            .pr
            .as_ref()
            .map(|p| (p.number, p.draft, p.mergeable == "CONFLICTING")),
        ci: row.ci.as_ref(),
        blind,
        proven: row.proof.as_ref().is_some_and(|p| p.fresh),
    });
    row.next = next.next;
    row.why = next.why.to_string();
    row.why_code = next.why.code();
    row.reason = next.why;
    row.needs_person = next.needs_person;
    row
}

fn row(branch: Option<String>, head: String) -> Row {
    Row {
        branch,
        head,
        worktree: None,
        behind: None,
        conflicts: None,
        on_base: None,
        pr: None,
        ci: None,
        last_activity: None,
        group: Group::default(),
        proof: None,
        agents: Vec::new(),
        overlaps: Vec::new(),
        next: None,
        why: String::new(),
        why_code: "",
        reason: Why::Nothing,
        needs_person: false,
    }
}

async fn with_pr(gh: &Path, repo: &Path, row: &mut Row, pr: &github::Pr) {
    let checks = pr.status_check_rollup.as_deref().unwrap_or_default();
    let mut ci = github::ci(&pr.head_ref_oid, checks);
    if ci.state == CiState::Red && github::lost_runner(gh, repo, checks).await {
        ci.state = CiState::Lost;
    }
    row.ci = Some(ci);
    row.pr = Some(Pr {
        number: pr.number,
        url: pr.url.clone(),
        head: pr.head_ref_oid.clone(),
        draft: pr.is_draft,
        mergeable: pr.mergeable.clone(),
    });
}

/// The status of the repository of `cwd`.
pub async fn status(cwd: &Path, opts: Options) -> Result<Document, Unreadable> {
    let git = Git::new();
    let trees = list(&git, cwd).await?;
    let repo = PathBuf::from(trees.first().map_or("", |t| t.path.as_str()));
    let repo = if trees.is_empty() {
        cwd
    } else {
        repo.as_path()
    };
    let mut missing = Vec::new();
    // Beside everything else, so it costs no time of its own.
    let refresh = crate::board::Refresh::start(repo);
    let paths: Vec<&str> = trees.iter().map(|t| t.path.as_str()).collect();
    // Before any git child of ours works inside a worktree.
    let inside = processes(&paths);
    let base = base_of(&git, repo).await;
    let base_tree = tree_of_base(&git, repo, base.as_ref(), &mut missing).await?;
    let agents = opts.agents.unwrap_or_else(|e| {
        missing.push(Missing {
            source: "hostd",
            detail: e,
        });
        Vec::new()
    });
    let mut cache = Cache::<AgainstBase>::read(&git, repo).await;
    // GitHub answers while git reads: each takes about as long as the other.
    let (hub, mut reads) = tokio::join!(
        github::read(&opts.gh, repo),
        all(trees
            .iter()
            .map(|t| read_tree(&git, t, base.as_ref(), &base_tree, &cache.base)))
    );
    for detail in &hub.errors {
        missing.push(Missing {
            source: "github",
            detail: detail.clone(),
        });
    }
    let seen = Seen {
        git,
        repo,
        gh: &opts.gh,
        base_name: base.as_ref().map_or("origin/main", |b| b.name.as_str()),
        blind: hub.open.is_none(),
    };
    mark_landed(&seen, &trees, &mut reads, &hub, &mut cache, &mut missing).await;
    let people = People {
        agents,
        inside,
        transcripts: holder::Transcripts::read(&opts.home),
        caller: opts.caller,
    };
    let (mut rows, mut changes) =
        worktree_rows(&seen, &trees, reads, &hub, &people, &mut missing).await;
    let now = activity::now();
    add_overlaps(
        &seen,
        &trees,
        &mut rows,
        &mut changes,
        &mut cache.pairs,
        now,
    )
    .await;
    rows.extend(pr_rows(&seen, &trees, &hub, base.as_ref(), &base_tree, &cache).await);
    let heads: HashSet<&str> = trees
        .iter()
        .map(|t| t.head.as_str())
        .chain(hub.open.iter().flatten().map(|p| p.head_ref_oid.as_str()))
        .chain(base.as_ref().map(|b| b.sha.as_str()))
        .collect();
    cache.write(&heads);

    let here = trees::containing(&trees, cwd).map(|i| trees[i].path.as_str());
    group(&mut rows, here, now);
    prove(&seen, &mut rows).await;
    rows.sort_by_key(|r| (r.group, std::cmp::Reverse(r.last_activity)));
    let machine = machine(seen.repo, opts.failed_services, &mut missing);
    let board = board_of(refresh, seen.repo, &mut missing);
    Ok(Document {
        ok: true,
        board,
        machine,
        base,
        rows,
        missing,
    })
}

/// The board as of now; a fetch still under way ends on its own and the next command reads it.
fn board_of(
    refresh: crate::board::Refresh,
    repo: &Path,
    missing: &mut Vec<Missing>,
) -> Vec<crate::board::Entry> {
    let unread = refresh.wait(std::time::Duration::from_millis(40));
    let read = crate::board::read(repo);
    if let Some(detail) = unread.or_else(|| read.as_ref().err().cloned()) {
        missing.push(Missing {
            source: "board",
            detail,
        });
    }
    let now = crate::board::now();
    read.map(|b| b.active(now).cloned().collect())
        .unwrap_or_default()
}

/// What every step of one reading shares.
struct Seen<'a> {
    git: Git,
    repo: &'a Path,
    gh: &'a Path,
    base_name: &'a str,
    /// GitHub could not be read.
    blind: bool,
}

struct People {
    agents: Vec<Agent>,
    inside: Option<Vec<usize>>,
    transcripts: holder::Transcripts,
    caller: Caller,
}

async fn tree_of_base(
    git: &Git,
    repo: &Path,
    base: Option<&Base>,
    missing: &mut Vec<Missing>,
) -> Result<String, Unreadable> {
    let Some(b) = base else {
        missing.push(Missing {
            source: "base",
            detail: "no origin/HEAD, origin/main or main to compare with".into(),
        });
        return Ok(String::new());
    };
    let tree = format!("{}^{{tree}}", b.sha);
    let found = git.ok(repo, &["rev-parse", &tree]).await;
    found.map(|t| t.trim().to_string()).map_err(Unreadable)
}

/// git calls a branch that went in inside a batch, or was squashed and then changed, unmerged: the merged pull request
/// that contains its head says otherwise.
async fn mark_landed(
    seen: &Seen<'_>,
    trees: &[Listed],
    reads: &mut [trees::Read],
    hub: &github::Answer,
    cache: &mut Cache<AgainstBase>,
    missing: &mut Vec<Missing>,
) {
    let into = seen.base_name.trim_start_matches("origin/");
    let heads: Vec<&str> = trees
        .iter()
        .zip(reads.iter())
        .filter(|(t, r)| {
            matches!(r.base.on_base, Some(OnBase::No)) && !cache.landed.contains(&t.head)
        })
        .map(|(t, _)| t.head.as_str())
        .collect();
    let merged: Vec<&str> = hub
        .merged
        .iter()
        .filter(|m| m.base_ref_name == into)
        .map(|m| m.head_ref_oid.as_str())
        .collect();
    match crate::merged::landed(seen.repo, &heads, &merged).await {
        Ok(found) => cache.landed.extend(found),
        Err(detail) => missing.push(Missing {
            source: "git",
            detail,
        }),
    }
    for (t, r) in trees.iter().zip(reads) {
        if matches!(r.base.on_base, Some(OnBase::No)) && cache.landed.contains(&t.head) {
            r.base.on_base = Some(OnBase::Yes);
            r.base.conflicts = Some(Vec::new());
            r.changes.committed.clear();
        }
    }
}

async fn worktree_rows(
    seen: &Seen<'_>,
    trees: &[Listed],
    reads: Vec<trees::Read>,
    hub: &github::Answer,
    people: &People,
    missing: &mut Vec<Missing>,
) -> (Vec<Row>, Vec<overlap::Changes>) {
    let project = trees.first().and_then(|t| folder(&t.path));
    let open = hub.open.as_deref().unwrap_or_default();
    let mut rows = Vec::with_capacity(trees.len() + open.len());
    let mut changes = Vec::with_capacity(trees.len());
    for (i, (t, r)) in trees.iter().zip(reads).enumerate() {
        missing.extend(r.errors.into_iter().map(|detail| Missing {
            source: "git",
            detail,
        }));
        let mut row = row(t.branch.clone(), t.head.clone());
        let pr = t.branch.as_deref().and_then(|b| {
            open.iter()
                .find(|p| !p.is_cross_repository && p.head_ref_name == b)
        });
        let pushed = !t.main && t.branch.is_some() && r.unpushed == Some(0);
        if let Some(pr) = pr {
            with_pr(seen.gh, seen.repo, &mut row, pr).await;
        } else if pushed && matches!(r.base.on_base, Some(OnBase::No)) {
            row.ci = hub.ci_of_head(&t.head);
        }
        row.agents = agents_of(&people.agents, project, &t.path, t.main);
        let processes = people.inside.as_ref().map(|c| c[i]);
        let counts = (r.dirty, r.unpushed);
        row.worktree = Some(worktree_of(t, &row.agents, processes, people, counts));
        row.behind = r.base.behind;
        row.conflicts = r.base.conflicts;
        row.on_base = r.base.on_base;
        let dir = Path::new(&t.path);
        row.last_activity =
            activity::of_git(dir).max(activity::of_files(dir, &r.changes.uncommitted));
        changes.push(r.changes);
        rows.push(decided(row, seen.base_name, seen.blind));
    }
    (rows, changes)
}

fn worktree_of(
    t: &Listed,
    agents: &[Agent],
    processes: Option<usize>,
    people: &People,
    (dirty, unpushed): (Option<usize>, Option<usize>),
) -> Worktree {
    let holder = t.lock.as_deref().map(Holder::of);
    let alive = if !agents.is_empty() || processes.is_some_and(|n| n > 0) {
        Some(true)
    } else {
        holder
            .as_ref()
            .filter(|h| h.kind == "session")
            .and_then(|h| people.transcripts.alive(h.id.as_deref()?))
    };
    Worktree {
        path: t.path.clone(),
        main: t.main,
        mine: t.lock.as_deref().is_some_and(|l| people.caller.owns(l)),
        holder,
        alive,
        processes,
        dirty,
        unpushed,
    }
}

/// Only work somebody may still be doing meets: alive or touched this week, and not landed.
async fn add_overlaps(
    seen: &Seen<'_>,
    trees: &[Listed],
    rows: &mut [Row],
    changes: &mut [overlap::Changes],
    cache: &mut cache::Kept<Vec<String>>,
    now: u64,
) {
    let working: Vec<usize> = (0..trees.len())
        .filter(|&i| {
            let row = &rows[i];
            !matches!(row.on_base, Some(OnBase::Yes))
                && (row.worktree.as_ref().is_some_and(|w| w.alive == Some(true))
                    || row
                        .last_activity
                        .is_some_and(|t| now.saturating_sub(t) <= activity::STALE_S))
        })
        .collect();
    for (i, c) in changes.iter_mut().enumerate() {
        if working.contains(&i) {
            overlap::expand(&seen.git, Path::new(&trees[i].path), &mut c.uncommitted).await;
        }
    }
    let sides: Vec<overlap::Side> = working
        .iter()
        .map(|&i| overlap::Side {
            branch: trees[i].branch.as_deref(),
            path: &trees[i].path,
            head: &trees[i].head,
            changes: &changes[i],
        })
        .collect();
    let overlaps = overlap::overlaps(&seen.git, seen.repo, &sides, cache).await;
    for (&i, found) in working.iter().zip(overlaps) {
        rows[i].overlaps = found;
    }
}

/// The open pull requests no worktree here holds.
async fn pr_rows(
    seen: &Seen<'_>,
    trees: &[Listed],
    hub: &github::Answer,
    base: Option<&Base>,
    base_tree: &str,
    cache: &Cache<AgainstBase>,
) -> Vec<Row> {
    let local = |p: &github::Pr| {
        !p.is_cross_repository
            && trees
                .iter()
                .any(|t| t.branch.as_deref() == Some(p.head_ref_name.as_str()))
    };
    let open = hub.open.iter().flatten().filter(|p| !local(p));
    all(open.map(|p| async {
        let mut row = row(Some(p.head_ref_name.clone()), p.head_ref_oid.clone());
        with_pr(seen.gh, seen.repo, &mut row, p).await;
        // A head this clone never fetched cannot be compared: the facts stay unknown.
        if let Some(b) = base {
            let head = &p.head_ref_oid;
            let found = against_base(&seen.git, seen.repo, b, base_tree, head, &cache.base).await;
            if let Ok(a) = found {
                row.behind = a.behind;
                row.conflicts = a.conflicts;
                row.on_base = a.on_base;
            }
        }
        decided(row, seen.base_name, seen.blind)
    }))
    .await
}

fn group(rows: &mut [Row], here: Option<&str>, now: u64) {
    for row in rows {
        let path = row.worktree.as_ref().map(|w| w.path.as_str());
        let here = path.is_some() && path == here;
        row.group = activity::group(row, here, now);
        row.needs_person &=
            !activity::held_elsewhere(row) && matches!(row.group, Group::Here | Group::NeedsYou);
    }
}

/// The last `atlas work check` of each clean row somebody may act on, and what it changes of the next command.
async fn prove(seen: &Seen<'_>, rows: &mut [Row]) {
    let asked: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            let acted = matches!(
                rows[i].group,
                Group::Here | Group::Working | Group::NeedsYou
            );
            acted
                && rows[i]
                    .worktree
                    .as_ref()
                    .is_some_and(|w| w.dirty == Some(0))
        })
        .collect();
    let trees = all(asked.iter().map(|&i| {
        let tree = format!("{}^{{tree}}", rows[i].head);
        async move {
            let found = seen.git.ok(seen.repo, &["rev-parse", &tree]).await;
            found.map(|t| t.trim().to_string()).unwrap_or_default()
        }
    }))
    .await;
    let trees: Vec<&str> = trees.iter().map(String::as_str).collect();
    for (i, proof) in asked.into_iter().zip(check::proofs(seen.repo, &trees)) {
        if proof.is_none() {
            continue;
        }
        let needs = rows[i].needs_person;
        let mut again = std::mem::replace(&mut rows[i], row(None, String::new()));
        again.proof = proof;
        rows[i] = decided(again, seen.base_name, seen.blind);
        rows[i].needs_person = needs;
    }
}

fn machine(
    repo: &Path,
    failed_services: Result<Vec<String>, String>,
    missing: &mut Vec<Missing>,
) -> Machine {
    let queue = heavy::Dir::default_dir().status(heavy::slots());
    let failed_services = failed_services
        .map_err(|detail| {
            missing.push(Missing {
                source: "services",
                detail,
            });
        })
        .ok();
    Machine {
        heavy_running: queue.running.len(),
        heavy_queued: queue.queued.len(),
        disk_free_bytes: atlas_core::sys::disk_space(repo).map(|(free, _)| free),
        failed_services,
    }
}
