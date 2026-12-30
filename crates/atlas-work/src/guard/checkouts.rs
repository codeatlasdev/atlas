//! Checkouts that are not the session's: who may delete or move them. A checkout is "foreign" unless it is the
//! session's own, lives in a scratch dir, or is locked with `owner=session:<this session>`.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{Action, Ctx, Tree, Verdict};

pub(super) fn under_scratch(ctx: &Ctx, p: &Path) -> bool {
    // ~/.atlas is the agents' own state, but the worktrees in it are somebody's work like any other.
    let worktrees = ctx.home.join(".atlas").join("worktrees");
    ctx.scratch.iter().any(|d| p.starts_with(d))
        && !p.starts_with(ctx.physical(&worktrees.to_string_lossy(), &ctx.cwd))
}

/// The deepest checkout of `all` that contains `p`.
fn deepest<'a>(all: &'a [PathBuf], p: &Path) -> Option<&'a PathBuf> {
    all.iter()
        .filter(|w| p.starts_with(w))
        .max_by_key(|w| w.as_os_str().len())
}

/// Locked by this very session (its lock reason is `owner=session:<id>`).
pub(super) fn locked_by_me(ctx: &Ctx, tree: &Tree, root: &Path) -> bool {
    match (tree.locks.get(root), ctx.session.as_deref()) {
        (Some(reason), Some(session)) => atlas_core::worktree_lock::owner_of(reason)
            .and_then(|o| o.strip_prefix("session:"))
            .is_some_and(|id| id == session),
        _ => false,
    }
}

/// Is the checkout `root` someone else's?
pub(super) fn foreign(ctx: &Ctx, root: &Path, tree: &Tree) -> bool {
    ctx.tree().is_none_or(|t| t.root != root)
        && !under_scratch(ctx, root)
        && !locked_by_me(ctx, tree, root)
}

/// The foreign checkout that contains `dir`, if any.
pub(super) fn foreign_checkout(ctx: &Ctx, dir: &Path) -> Option<PathBuf> {
    let tree = ctx.tree_at(dir)?;
    let root = deepest(&tree.all, dir)?;
    foreign(ctx, root, &tree).then(|| root.clone())
}

/// The checkout whose git directory is `git_dir` (what `--git-dir` / `GIT_DIR` select).
pub(super) fn of_git_directory(ctx: &Ctx, git_dir: &Path) -> Option<PathBuf> {
    let gitdir_of = |file: &Path| {
        std::fs::read_to_string(file).ok().and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("gitdir:"))
                .map(|v| v.trim().to_string())
        })
    };
    let mut g = git_dir.to_path_buf();
    if g.is_file()
        && let Some(target) = gitdir_of(&g)
        && let Some(parent) = g.parent()
    {
        g = ctx.physical(&target, parent);
    }
    let linked = g
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "worktrees");
    let common = if linked {
        g.parent()?.parent()?.to_path_buf()
    } else {
        g.clone()
    };
    let tree = ctx.tree_at(common.parent()?)?;
    if !linked {
        return Some(tree.main.clone());
    }
    // `<main>/.git/worktrees/<name>`: the linked worktree whose `.git` file points back here.
    tree.all.iter().find_map(|w| {
        let dot = w.join(".git");
        if dot.is_dir() {
            return (g.starts_with(&dot) && !g.starts_with(dot.join("worktrees")))
                .then(|| w.clone());
        }
        let target = gitdir_of(&dot)?;
        g.starts_with(ctx.physical(&target, w)).then(|| w.clone())
    })
}

const SKIP_DIRS: [&str; 5] = ["node_modules", ".git", "target", ".cache", ".venv"];
const SCAN_DEPTH: usize = 3;
const SCAN_BUDGET: usize = 4000;
const GLOB_LIMIT: usize = 2000;

type Hits = BTreeMap<PathBuf, Rc<Tree>>;

/// Checkouts below `root` (a directory that is not itself inside one), found by their `.git`, a few levels down.
fn scan_below(ctx: &Ctx, root: &Path, out: &mut Hits) {
    let mut queue = VecDeque::from([(root.to_path_buf(), 0)]);
    let mut seen = 0;
    while let Some((dir, depth)) = queue.pop_front() {
        seen += 1;
        if seen > SCAN_BUDGET {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir())
                || SKIP_DIRS.iter().any(|s| e.file_name() == *s)
            {
                continue;
            }
            let d = e.path();
            if d.join(".git").exists() {
                if let Some(t) = ctx.tree_at(&d) {
                    for w in t.all.iter().filter(|w| w.starts_with(root)) {
                        out.insert(w.clone(), Rc::clone(&t));
                    }
                }
            } else if depth + 1 < SCAN_DEPTH {
                queue.push_back((d, depth + 1));
            }
        }
    }
}

/// Every checkout the path `abs` is, lies in, or contains.
fn hits_at(ctx: &Ctx, abs: &Path, out: &mut Hits) {
    let tree = ctx.tree_at(abs);
    let mut inside_one = false;
    if let Some(tree) = tree {
        let own = deepest(&tree.all, abs);
        if let Some(own) = own {
            inside_one = true;
            out.insert(own.clone(), Rc::clone(&tree));
        }
        for w in tree
            .all
            .iter()
            .filter(|w| Some(*w) != own && w.starts_with(abs))
        {
            out.insert(w.clone(), Rc::clone(&tree));
        }
    }
    if !inside_one {
        scan_below(ctx, abs, out);
    }
}

/// The real paths a command word names: itself, or what its glob matches (`atlas-wt-*`).
fn targets(ctx: &Ctx, raw: &str, base: &Path) -> Vec<PathBuf> {
    let Some(g) = raw.find(['*', '?', '[', '{']) else {
        return vec![ctx.physical(raw, base)];
    };
    let cut = raw[..g].rfind('/');
    let dir = match cut {
        None => ".",
        Some(0) => "/",
        Some(c) => &raw[..c],
    };
    let dir = ctx.physical(dir, base);
    let pattern = &raw[cut.map_or(0, |c| c + 1)..];
    // `**` may reach anything below: the whole directory is the target.
    if pattern.contains("**") {
        return vec![dir];
    }
    let mut found = vec![dir.clone()];
    for part in pattern.split('/').filter(|p| !p.is_empty()) {
        if !part.contains(['*', '?', '[', '{']) {
            found = found
                .into_iter()
                .map(|d| d.join(part))
                .filter(|p| p.symlink_metadata().is_ok())
                .collect();
            continue;
        }
        let Ok(glob) = globset::GlobBuilder::new(part)
            .literal_separator(true)
            .build()
        else {
            return vec![dir];
        };
        let glob = glob.compile_matcher();
        found = found
            .into_iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flat_map(|entries| entries.flatten())
            .filter(|e| glob.is_match(e.file_name()))
            .map(|e| e.path())
            .take(GLOB_LIMIT)
            .collect();
    }
    found
        .into_iter()
        .map(|p| ctx.physical(&p.to_string_lossy(), base))
        .collect()
}

/// Refuse `what` (a command or code that deletes, moves or makes unusable the path `raw`) when it hits a checkout that
/// is not the session's: the path is inside one, is one, or contains one.
pub(super) fn delete_verdict(ctx: &Ctx, raw: &str, base: &Path, what: &str) -> Verdict {
    if raw.is_empty() || raw.contains(['$', '`']) || raw.starts_with("/dev/") {
        return None; // cannot be resolved statically
    }
    let mut hits = Hits::new();
    for t in targets(ctx, raw, base) {
        hits_at(ctx, &t, &mut hits);
    }
    let roots: Vec<&PathBuf> = hits
        .iter()
        .filter(|(root, tree)| foreign(ctx, root, tree))
        .map(|(root, _)| root)
        .collect();
    if roots.is_empty() {
        return None;
    }
    let mut list = roots
        .iter()
        .take(5)
        .map(|r| r.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if roots.len() > 5 {
        list.push_str(&format!(" and {} more", roots.len() - 5));
    }
    let whose = if roots.len() == 1 {
        "a checkout that is".to_string()
    } else {
        format!("{} checkouts that are", roots.len())
    };
    ctx.deny(
        Action::Delete,
        format!(
            "refused: {what} {raw} would delete or move files of {whose} not yours: {list}. A worktree belongs to whoever created it (its lock reason names the owner); nothing in it is yours to remove, and `rm` ignores git's locks. Remove only a worktree you created, with `atlas work done <name>` (or git worktree unlock <dir> && git worktree remove <dir>; it is locked with your session as owner). Anything else: leave it, or ask the maintainer."
        ),
    )
}
