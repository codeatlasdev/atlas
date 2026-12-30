//! `git worktree …`: who may create, remove, move and unlock a worktree. Locks are git's own. `prune`, `lock`, `list`
//! and `repair` are not decided: prune deletes no files and skips locked entries, the others change no checkout.

use std::path::{Path, PathBuf};

use atlas_core::worktree_lock::owner_of;

use super::checkouts::{locked_by_me, under_scratch};
use super::{Action, Ctx, Tree, Verdict};

fn quote(w: &str) -> String {
    if !w.is_empty()
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./~-".contains(c))
    {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', r"'\''"))
    }
}

/// The worktree `arg` names: its path, or the last path components when they are unique (git's rule).
fn find_worktree(ctx: &Ctx, tree: &Tree, arg: &str, dir: &Path) -> Option<PathBuf> {
    let abs = ctx.physical(arg, dir);
    if tree.all.contains(&abs) {
        return Some(abs);
    }
    let tail = Path::new(arg);
    let mut matches = tree.all.iter().filter(|w| w.ends_with(tail));
    match (matches.next(), matches.next()) {
        (Some(w), None) => Some(w.clone()),
        _ => None,
    }
}

fn add_verdict(ctx: &Ctx, rest: &[String], dir: &Path) -> Verdict {
    let mut positional = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    let mut lock = false;
    let mut reason: Option<&str> = None;
    let mut args = rest.iter();
    while let Some(a) = args.next() {
        if a == "--lock" {
            lock = true;
        } else if a == "--reason" {
            reason = Some(args.next().map_or("", String::as_str));
        } else if let Some(r) = a.strip_prefix("--reason=") {
            reason = Some(r);
        } else {
            kept.push(a);
            if a == "-b" || a == "-B" {
                kept.push(args.next().map_or("", String::as_str));
            } else if !a.starts_with('-') {
                positional.push(a.as_str());
            }
        }
    }
    let target = *positional.first()?;
    let unreadable = target.contains(['$', '`', '*', '?', '[', '{']);
    if !unreadable && under_scratch(ctx, &ctx.physical(target, dir)) {
        return None;
    }
    let owner = reason.filter(|_| lock).and_then(owner_of);
    let mine = match ctx.session.as_deref() {
        Some(s) => owner.and_then(|o| o.strip_prefix("session:")) == Some(s),
        None => owner.is_some_and(|o| o.starts_with("session:")),
    };
    if mine || !ctx.strict(dir) {
        return None;
    }
    let session = ctx.session.as_deref().unwrap_or("<your-session-id>");
    let kept: Vec<String> = kept.iter().map(|w| quote(w)).collect();
    let fix = format!(
        "git worktree add --lock --reason \"owner=session:{session} <short-name>\" {}",
        kept.join(" ")
    );
    let why = if !lock || reason.is_none() {
        "has no `--lock --reason`"
    } else if owner.is_none() {
        "has a lock reason that names no owner"
    } else {
        "locks it for another session"
    };
    ctx.deny(
        Action::Write,
        format!(
            "refused: this `git worktree add` {why}. A worktree is locked as it is created, with its owner in the reason, so a cleanup (git worktree remove --force, prune) cannot take it from the session that uses it: {fix}\nOr let Atlas do it: atlas work new <branch>"
        ),
    )
}

/// `args`: what follows `git worktree`; `dir`: where git runs (after `-C`, `GIT_DIR`, `--work-tree`).
pub(super) fn verdict(ctx: &Ctx, args: &[String], dir: &Path) -> Verdict {
    let at = args.iter().position(|a| !a.starts_with('-'))?;
    let sub = args[at].as_str();
    if !matches!(sub, "add" | "remove" | "move" | "unlock") {
        return None;
    }
    let rest = &args[at + 1..];
    if sub == "add" {
        return add_verdict(ctx, rest, dir);
    }
    let tree = ctx.tree_at(dir)?;

    let mut force = 0;
    let mut positional = Vec::new();
    for a in rest {
        if a == "--force" {
            force += 1;
        } else if a.len() > 1
            && a.starts_with('-')
            && a[1..].chars().all(|c| c.is_ascii_lowercase())
        {
            force += a.matches('f').count();
        } else if !a.starts_with('-') {
            positional.push(a.as_str());
        }
    }
    let Some(target) = positional
        .first()
        .filter(|t| !t.contains(['$', '`', '*', '?', '[', '{']))
    else {
        // Targets from stdin (`xargs`), a variable or a glob: it may be anyone's worktree.
        return ctx.deny(
            Action::Delete,
            format!(
                "refused: `git worktree {sub}` with a target the guard cannot read (a variable, a loop, a glob, a command substitution or stdin) may hit a worktree that is not yours. Name each worktree literally: git worktree {sub} <dir>."
            ),
        );
    };
    // An unknown worktree: git reports it itself.
    let w = find_worktree(ctx, &tree, target, dir)?;
    let shown = w.display();
    if w == tree.main {
        return ctx.deny(
            Action::Delete,
            format!("refused: {shown} is the primary checkout; `git worktree {sub}` never applies to it."),
        );
    }
    if under_scratch(ctx, &w) || locked_by_me(ctx, &tree, &w) {
        return None;
    }
    if let Some(lock) = tree.locks.get(&w) {
        let by = owner_of(lock).map_or_else(
            || "locked by someone the guard does not know (a lock without `owner=`)".to_string(),
            |o| format!("owned by {o}"),
        );
        let quoted = if lock.is_empty() {
            String::new()
        } else {
            format!(": \"{lock}\"")
        };
        return ctx.deny(
            Action::Delete,
            format!(
                "refused: worktree {shown} is {by}{quoted}. Only its owner removes, moves or unlocks it (`atlas work done`); leave it, or ask the maintainer."
            ),
        );
    }
    if sub == "remove" && ctx.tree().is_none_or(|t| t.root != w) {
        return ctx.deny(
            Action::Delete,
            format!(
                "refused: worktree {shown} is not locked by your session, so it is not yours to remove: an unlocked worktree names no owner and someone may be working in it. Leave it, or ask the maintainer. One you created stays locked until you remove it: atlas work done <name>, or git worktree unlock <dir> && git worktree remove <dir>."
            ),
        );
    }
    if sub == "remove" && force > 0 {
        return ctx.deny(
            Action::Delete,
            format!(
                "refused: `git worktree remove --force` on {shown} discards uncommitted work without asking. Drop --force: git refuses a dirty worktree on its own, and that is the answer to respect (`atlas work save` keeps the work)."
            ),
        );
    }
    if sub == "move" {
        return ctx.deny(
            Action::Write,
            format!("refused: {shown} is not locked by your session, so it is not yours to move. Leave it where it is."),
        );
    }
    None
}
