//! Keeps the registry true to git and the disk (#1437). It only edits Atlas's records: no folder,
//! branch or git worktree is ever touched.
//!
//! A linked worktree leaves when its repository answers and git no longer lists it, or lists it as
//! prunable, and the folder is gone for sure. A missing path alone is never proof: an unmounted
//! volume, a folder that cannot be read, an offline host and a lock all keep the entry. Every applied
//! change is journaled beside the registry so it can be undone.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::naming::free_offset;
use super::registry::{Entry, edit_at, id_for_host, load_at, write_atomic};

#[derive(Debug, Default, Clone)]
pub struct Options {
    /// Write the changes (`false`: report them only).
    pub apply: bool,
    /// Started by Atlas, not by a person: what was undone stays as it is.
    pub auto: bool,
    /// Also remove projects (not only linked worktrees) whose folder is gone for sure.
    pub projects: bool,
    /// Folders holding removable mounts, besides the system's own.
    pub removable: Vec<PathBuf>,
}

/// Why an entry that looks gone (or cannot be verified) stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The volume it lives on is not mounted.
    Volume,
    /// The folder cannot be read (permissions, I/O).
    Denied,
    /// Git cannot be asked: the repository is unreachable or its host is offline.
    Repository,
    /// git has it locked.
    Locked,
    /// A gone project: it leaves only when a person asks.
    Project,
    /// A project some worktree still hangs from.
    Worktrees,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub id: String,
    pub root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
}

fn item(e: &Entry, why: Option<Why>) -> Item {
    Item {
        id: e.id.clone(),
        root: e.root.clone(),
        branch: e.branch.clone(),
        parent: e.parent.clone(),
        why,
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// Entries that left (for [`undo`]: that came back).
    pub removed: Vec<Item>,
    /// Worktrees moved under their repository's root.
    pub moved: Vec<Item>,
    /// Repository roots registered to hold them.
    pub added: Vec<Item>,
    /// Gone or unverifiable entries that stay, each with why.
    pub kept: Vec<Item>,
    /// What [`undo`] takes back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch: Option<u64>,
}

impl Report {
    pub fn changed(&self) -> bool {
        !(self.removed.is_empty() && self.moved.is_empty() && self.added.is_empty())
    }
}

/// What the disk says about a local checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    /// A folder; `git` says whether it has a `.git`.
    Present {
        git: bool,
    },
    /// Gone for sure: its parent is readable and on a mounted volume.
    Gone,
    Unreadable(Why),
}

/// Where removable and network volumes are mounted.
const MOUNTS: &[&str] = if cfg!(target_os = "macos") {
    &["/Volumes"]
} else if cfg!(unix) {
    &["/media", "/run/media", "/mnt"]
} else {
    &[]
};

pub fn folder(path: &Path, removable: &[PathBuf]) -> Folder {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => Folder::Present {
            git: path.join(".git").exists(),
        },
        Ok(_) => Folder::Gone,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => {
            if unmounted(path, removable) {
                Folder::Unreadable(Why::Volume)
            } else {
                Folder::Gone
            }
        }
        Err(_) => Folder::Unreadable(Why::Denied),
    }
}

/// `path` is under a mount folder and nothing between the two is a mounted volume, or its drive is absent.
fn unmounted(path: &Path, removable: &[PathBuf]) -> bool {
    if path
        .ancestors()
        .last()
        .is_some_and(|root| !root.as_os_str().is_empty() && std::fs::metadata(root).is_err())
    {
        return true;
    }
    MOUNTS
        .iter()
        .map(Path::new)
        .chain(removable.iter().map(PathBuf::as_path))
        .filter(|mounts| path.starts_with(mounts))
        .any(|mounts| {
            !path
                .ancestors()
                .take_while(|a| *a != mounts)
                .any(|a| mounted(a, mounts))
        })
}

#[cfg(unix)]
fn mounted(dir: &Path, mounts: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    match (std::fs::metadata(dir), std::fs::metadata(mounts)) {
        (Ok(d), Ok(m)) => d.dev() != m.dev(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn mounted(dir: &Path, _: &Path) -> bool {
    dir.is_dir()
}

/// Whom to ask for one repository's worktree list: `git worktree list --porcelain` in the first of
/// `dirs` that answers.
#[derive(Debug)]
pub struct Query {
    /// The parent entry's id: the key of the answer.
    pub repo: String,
    pub host: Option<String>,
    pub dirs: Vec<String>,
}

/// One query per parent of linked worktrees: its root, then (it may have moved) a few of its worktrees.
pub fn queries(entries: &[Entry]) -> Vec<Query> {
    let mut by_parent: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for e in entries {
        if let Some(p) = &e.parent {
            by_parent.entry(p).or_default().push(e);
        }
    }
    by_parent
        .into_iter()
        .map(|(repo, kids)| {
            let parent = entries.iter().find(|e| e.id == repo);
            let host = parent
                .and_then(|p| p.host.clone())
                .or_else(|| kids[0].host.clone());
            let dirs = parent
                .map(|p| p.root.clone())
                .into_iter()
                .chain(
                    kids.iter()
                        .filter(|k| k.host.is_some() || Path::new(&k.root).join(".git").exists())
                        .take(3)
                        .map(|k| k.root.clone()),
                )
                .collect();
            Query {
                repo: repo.to_string(),
                host,
                dirs,
            }
        })
        .collect()
}

/// `git worktree list --porcelain` in `dir` on this machine; `None` when git cannot answer.
pub fn local_list(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let mut cmd = std::process::Command::new("git");
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(["worktree", "list", "--porcelain"])
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(std::process::Stdio::null());
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The answers for every local repository (SSH ones stay unanswered: they are kept).
pub fn gather_local(entries: &[Entry]) -> HashMap<String, String> {
    answer_local(queries(entries))
}

pub fn answer_local(queries: Vec<Query>) -> HashMap<String, String> {
    queries
        .into_iter()
        .filter(|q| q.host.is_none())
        .filter_map(|q| {
            let list = q.dirs.iter().find_map(|d| local_list(Path::new(d)))?;
            Some((q.repo, list))
        })
        .collect()
}

#[derive(Default, Clone, Copy)]
struct Listed {
    locked: bool,
    prunable: bool,
}

/// One repository's list, keyed for constant-time lookup.
struct Repo {
    /// The main worktree (`None` for a bare repository).
    main: Option<(String, String)>,
    worktrees: HashMap<String, Listed>,
}

/// One spelling of a folder; an SSH path is never resolved against this machine's disk.
fn key(path: &str, remote: bool) -> String {
    if remote {
        path.trim_end_matches('/').to_string()
    } else {
        atlas_core::worktree_lock::norm(path)
    }
}

fn parse(list: &str, remote: bool) -> Repo {
    let mut repo = Repo {
        main: None,
        worktrees: HashMap::new(),
    };
    for (i, block) in list.replace("\r\n", "\n").split("\n\n").enumerate() {
        let mut path = None;
        let (mut state, mut bare) = (Listed::default(), false);
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                path = Some(p);
            } else if l == "bare" {
                bare = true;
            } else if l == "locked" || l.starts_with("locked ") {
                state.locked = true;
            } else if l == "prunable" || l.starts_with("prunable ") {
                state.prunable = true;
            }
        }
        let Some(path) = path else { continue };
        let k = key(path, remote);
        if i == 0 && !bare {
            repo.main = Some((k.clone(), path.to_string()));
        }
        repo.worktrees.insert(k, state);
    }
    repo
}

/// One applied run, enough to take it back.
#[derive(Debug, Serialize, Deserialize)]
struct Batch {
    id: u64,
    removed: Vec<Entry>,
    /// `(id, parent before, offset before)`.
    moved: Vec<(String, Option<String>, u16)>,
    added: Vec<String>,
    /// `(id, branch)` a promoted main checkout had.
    #[serde(default)]
    branches: Vec<(String, String)>,
    /// The ids in the order they were in.
    #[serde(default)]
    order: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Journal {
    batches: Vec<Batch>,
    /// Ids an undo brought back: automatic runs leave them alone.
    held: HashSet<String>,
}

/// Undo goes back this many runs.
const BATCHES: usize = 10;

fn journal_path(registry: &Path) -> PathBuf {
    registry.with_file_name("tidy.json")
}

/// A hint only: unreadable means nothing to undo.
fn read_journal(registry: &Path) -> Journal {
    std::fs::read_to_string(journal_path(registry))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_journal(registry: &Path, journal: &Journal) -> Result<(), String> {
    let text = serde_json::to_string(journal).map_err(|e| e.to_string())?;
    write_atomic(&journal_path(registry), &text)
}

/// Reconcile the registry at `registry` with `lists` (parent id → that repository's worktree list;
/// see [`queries`]). The disk is read again under the registry lock, so another process cannot have
/// its edit judged by a stale look.
pub fn run(
    registry: &Path,
    lists: &HashMap<String, String>,
    opts: &Options,
) -> Result<Report, String> {
    if !opts.apply {
        let mut entries = load_at(registry)?;
        let journal = read_journal(registry);
        return Ok(reconcile(&mut entries, lists, opts, &journal.held).0);
    }
    edit_at(registry, |entries| {
        let mut journal = read_journal(registry);
        let (mut report, mut batch) = reconcile(entries, lists, opts, &journal.held);
        if report.changed() {
            batch.id = journal.batches.last().map_or(1, |b| b.id + 1);
            report.batch = Some(batch.id);
            for id in batch
                .removed
                .iter()
                .map(|e| &e.id)
                .chain(batch.moved.iter().map(|m| &m.0))
            {
                journal.held.remove(id);
            }
            journal.batches.push(batch);
            let extra = journal.batches.len().saturating_sub(BATCHES);
            journal.batches.drain(..extra);
            write_journal(registry, &journal)?;
        }
        Ok(report)
    })
}

fn reconcile(
    entries: &mut Vec<Entry>,
    lists: &HashMap<String, String>,
    opts: &Options,
    held: &HashSet<String>,
) -> (Report, Batch) {
    let mut report = Report::default();
    let repos: HashMap<&str, Repo> = lists
        .iter()
        .map(|(id, list)| {
            let remote = entries
                .iter()
                .any(|e| e.host.is_some() && (e.id == *id || e.parent.as_deref() == Some(id)));
            (id.as_str(), parse(list, remote))
        })
        .collect();
    let folders: Vec<Option<Folder>> = entries
        .iter()
        .map(|e| (!e.is_remote()).then(|| folder(Path::new(&e.root), &opts.removable)))
        .collect();
    let keys: Vec<String> = entries
        .iter()
        .map(|e| key(&e.root, e.is_remote()))
        .collect();
    let skip = |id: &str| opts.auto && held.contains(id);

    // Linked worktrees: what git and the disk prove gone.
    let mut gone = vec![false; entries.len()];
    let mut why: Vec<Option<Why>> = vec![None; entries.len()];
    for (i, e) in entries.iter().enumerate() {
        let Some(parent) = &e.parent else { continue };
        let folder = folders[i];
        let missing = !matches!(folder, None | Some(Folder::Present { .. }));
        let Some(repo) = repos.get(parent.as_str()) else {
            if missing {
                why[i] = Some(match folder {
                    Some(Folder::Unreadable(w)) => w,
                    _ => Why::Repository,
                });
            }
            continue;
        };
        let proven = match (repo.worktrees.get(&keys[i]), folder) {
            (Some(l), _) if l.locked => {
                if missing {
                    why[i] = Some(Why::Locked);
                }
                false
            }
            (Some(l), f) => l.prunable && matches!(f, None | Some(Folder::Gone)),
            // Not listed: a leftover folder without `.git` is no worktree either.
            (None, f) => matches!(
                f,
                None | Some(Folder::Gone | Folder::Present { git: false })
            ),
        };
        if let Some(Folder::Unreadable(w)) = folder {
            why[i].get_or_insert(w);
        }
        gone[i] = proven && !skip(&e.id);
    }

    // Worktrees belong to the repository, not to a subfolder of it or to another of its worktrees.
    let mut moves: Vec<(usize, Option<String>)> = Vec::new();
    let mut added: Vec<Entry> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let Some(parent) = &e.parent else { continue };
        if gone[i] || skip(&e.id) {
            continue;
        }
        let Some(repo) = repos.get(parent.as_str()) else {
            continue;
        };
        let Some((main, main_path)) = &repo.main else {
            continue;
        };
        let at = entries.iter().position(|p| p.id == *parent);
        if at.is_some_and(|p| keys[p] == *main) || !repo.worktrees.contains_key(&keys[i]) {
            continue;
        }
        if keys[i] == *main {
            moves.push((i, None));
            continue;
        }
        if !e.is_remote() && !Path::new(main_path).is_dir() {
            continue;
        }
        // In the registry's spelling (git prints Windows paths its own way): the id is a hash of it.
        let main_root = if e.is_remote() {
            main_path.clone()
        } else {
            atlas_core::paths::canonical(Path::new(main_path))
                .map_or_else(|_| main_path.clone(), |p| p.to_string_lossy().into_owned())
        };
        // The root may already be registered, even filed as a child (older versions did): it is
        // promoted where it is, never added twice.
        let main_id = id_for_host(e.host.as_deref(), Path::new(&main_root));
        let there = entries
            .iter()
            .enumerate()
            .filter(|(t, x)| {
                x.host == e.host && (keys[*t] == *main || (x.id == main_id && x.parent.is_none()))
            })
            .min_by_key(|(_, x)| x.parent.is_some());
        let there = match there {
            Some((t, x)) if x.parent.is_some() => {
                if skip(&x.id) {
                    continue;
                }
                moves.push((t, None));
                Some(x.id.clone())
            }
            there => there.map(|(_, x)| x.id.clone()),
        };
        let target = there
            .or_else(|| {
                added
                    .iter()
                    .find(|x| x.host == e.host && x.root == main_root)
                    .map(|x| x.id.clone())
            })
            .unwrap_or_else(|| {
                let id = main_id;
                added.push(Entry {
                    id: id.clone(),
                    root: main_root.clone(),
                    pinned: false,
                    added: atlas_core::time::utc_rfc3339_now(),
                    parent: None,
                    port_offset: 0,
                    branch: None,
                    host: e.host.clone(),
                    identity: None,
                    project: false,
                    order: None,
                });
                id
            });
        moves.push((i, Some(target)));
    }

    // Projects, only when a person asked: gone for sure and nothing alive hangs from them.
    let moved: HashSet<usize> = moves.iter().map(|m| m.0).collect();
    for (i, e) in entries.iter().enumerate() {
        if e.parent.is_some() || folders[i] == Some(Folder::Present { git: true }) {
            continue;
        }
        match folders[i] {
            Some(Folder::Gone) => {}
            Some(Folder::Unreadable(w)) => {
                why[i] = Some(w);
                continue;
            }
            _ => continue,
        }
        if !opts.projects {
            why[i] = Some(Why::Project);
            continue;
        }
        let kids: Vec<usize> = (0..entries.len())
            .filter(|&k| entries[k].parent.as_deref() == Some(&e.id) && !moved.contains(&k))
            .collect();
        if kids
            .iter()
            .any(|&k| !gone[k] && (folders[k] != Some(Folder::Gone) || why[k] == Some(Why::Locked)))
        {
            why[i] = Some(Why::Worktrees);
            continue;
        }
        gone[i] = true;
        for k in kids {
            gone[k] = true;
        }
    }

    let mut batch = Batch {
        id: 0,
        removed: Vec::new(),
        moved: Vec::new(),
        added: added.iter().map(|e| e.id.clone()).collect(),
        branches: Vec::new(),
        order: entries.iter().map(|e| e.id.clone()).collect(),
    };
    report.added = added.iter().map(|e| item(e, None)).collect();
    for (i, e) in entries.iter().enumerate() {
        if gone[i] {
            report.removed.push(item(e, None));
            batch.removed.push(e.clone());
        } else if let Some(w) = why[i] {
            report.kept.push(item(e, Some(w)));
        }
    }
    let mut dropped = gone.iter();
    let moves: HashMap<String, Option<String>> = moves
        .into_iter()
        .filter(|(i, _)| !gone[*i])
        .map(|(i, p)| (entries[i].id.clone(), p))
        .collect();
    entries.retain(|_| !dropped.next().copied().unwrap_or(false));
    entries.extend(added);
    for i in 0..entries.len() {
        let Some(target) = moves.get(&entries[i].id) else {
            continue;
        };
        let (before, offset) = (entries[i].parent.clone(), entries[i].port_offset);
        // Keep the ports a running stack has, unless a sibling already uses them.
        let port_offset = match target {
            None => 0,
            Some(p)
                if entries
                    .iter()
                    .any(|x| x.parent.as_ref() == Some(p) && x.port_offset == offset) =>
            {
                free_offset(entries, p)
            }
            Some(_) => offset,
        };
        // A main checkout has no branch of its own.
        if target.is_none()
            && let Some(branch) = entries[i].branch.take()
        {
            batch.branches.push((entries[i].id.clone(), branch));
        }
        entries[i].parent = target.clone();
        entries[i].port_offset = port_offset;
        batch.moved.push((entries[i].id.clone(), before, offset));
        report.moved.push(item(&entries[i], None));
    }
    (report, batch)
}

/// Take back run `batch` (the latest when `None`): entries, parents and offsets. What comes back is
/// left alone by automatic runs.
pub fn undo(registry: &Path, batch: Option<u64>) -> Result<Report, String> {
    edit_at(registry, |entries| {
        let mut journal = read_journal(registry);
        let at = match batch {
            Some(id) => journal.batches.iter().position(|b| b.id == id),
            None => journal.batches.len().checked_sub(1),
        };
        let Some(at) = at else {
            return Ok(Report::default());
        };
        let b = journal.batches.remove(at);
        let mut report = Report {
            batch: Some(b.id),
            ..Report::default()
        };
        let have: HashSet<String> = entries.iter().map(|e| e.id.clone()).collect();
        let moved: HashSet<String> = b.moved.iter().map(|m| m.0.clone()).collect();
        let order: HashMap<&str, usize> = b
            .order
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        for (id, branch) in b.branches {
            if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
                e.branch = Some(branch);
            }
        }
        for (id, parent, offset) in b.moved {
            if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
                e.parent = parent;
                e.port_offset = offset;
                report.moved.push(item(e, None));
                journal.held.insert(id);
            }
        }
        for mut e in b.removed {
            if have.contains(&e.id) {
                continue;
            }
            // A worktree created since may have taken its ports.
            if let Some(p) = &e.parent
                && e.port_offset != 0
                && entries.iter().any(|x| {
                    !order.contains_key(x.id.as_str())
                        && x.parent.as_ref() == Some(p)
                        && x.port_offset == e.port_offset
                })
            {
                e.port_offset = free_offset(entries, p);
            }
            journal.held.insert(e.id.clone());
            report.removed.push(item(&e, None));
            entries.push(e);
        }
        for id in b.added {
            // Older journals list a root they had also moved: it was there before.
            if moved.contains(&id) || entries.iter().any(|e| e.parent.as_ref() == Some(&id)) {
                continue;
            }
            if let Some(i) = entries.iter().position(|e| e.id == id) {
                report.added.push(item(&entries.remove(i), None));
            }
        }
        entries.sort_by_key(|e| order.get(e.id.as_str()).copied().unwrap_or(usize::MAX));
        write_journal(registry, &journal)?;
        Ok(report)
    })
}

#[cfg(test)]
mod tests;
