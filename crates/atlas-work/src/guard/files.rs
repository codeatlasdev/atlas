//! The rules for files: writes, deletes, and targets nobody can read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::checkouts::{delete_verdict, foreign, under_scratch};
use super::shell::{self, Segment, close_paren};
use super::{Action, Ctx, Verdict};

/// Where a command line stands while it is read.
#[derive(Clone, Default)]
pub(super) struct State {
    pub cwd: PathBuf,
    /// Variables assigned so far in the command line.
    pub env: HashMap<String, String>,
    /// The `cd` target that could not be read: relative paths point nowhere known until an absolute `cd`.
    pub lost: Option<String>,
}

/// The value of a `for` or `read` variable: unknown, and one of many.
pub(super) const LOOP: &str = "$(loop)";

// ── writes ──────────────────────────────────────────────────────────────────────────────────────────────────────

/// Why a write to the real path `abs` is refused.
pub(super) fn write_block(ctx: &Ctx, abs: &Path) -> Option<String> {
    let t = ctx.tree()?;
    let shown = abs.display();
    let root = t.root.display();
    if t.primary {
        // A session in the primary checkout writes where it likes, unless the maintainer closed it, but never in a
        // worktree somebody else holds. By default that is one somebody else locked: a plain `git worktree add` of its
        // own leaves no owner to tell. Strict takes an unlocked one as somebody's too.
        let held = || t.locks.keys().any(|w| *w != t.root && abs.starts_with(w));
        if (held() || ctx.strict(abs))
            && let why @ Some(_) = other_checkout(ctx, abs)
        {
            return why;
        }
        if !t.deny_primary || !abs.starts_with(&t.root) {
            return None;
        }
        let session = ctx.session.as_deref().unwrap_or("<your-session-id>");
        return Some(format!(
            "refused: {shown} is in the main checkout {root}, which is kept free of agent edits (git config atlas.agentWrites=deny). Work in your own worktree (atlas work new <branch>, or git worktree add --lock --reason \"owner=session:{session} <short-name>\" -b <type/short-desc> <dir> origin/main), then use absolute paths under <dir>."
        ));
    }
    let strict = ctx.strict(abs);
    if abs.starts_with(&t.root) {
        let data = abs
            .strip_prefix(&t.root)
            .is_ok_and(|r| r.starts_with(".git"));
        return (data && strict).then(|| format!(
            "refused: {shown} is git's own data for your worktree (hooks, config, HEAD); change it with git commands, not by editing files."
        ));
    }
    if !strict {
        return other_checkout(ctx, abs);
    }
    if let Some(other) = t.all.iter().find(|w| **w != t.root && abs.starts_with(w)) {
        let kind = if *other == t.main {
            "the main checkout"
        } else {
            "another worktree"
        };
        let mine = abs
            .strip_prefix(other)
            .map(|r| t.root.join(r))
            .unwrap_or_else(|_| t.root.clone());
        return Some(format!(
            "refused: {shown} is in {kind} {}, outside your worktree {root}; use the absolute path under your worktree: {}",
            other.display(),
            mine.display()
        ));
    }
    if ctx.scratch.iter().any(|d| abs.starts_with(d)) {
        return None;
    }
    Some(format!(
        "refused: {shown} is outside your worktree {root}; use the absolute path under your worktree (or the temp dir for scratch files)."
    ))
}

/// The default level: only a checkout of this repository that is somebody else's.
fn other_checkout(ctx: &Ctx, abs: &Path) -> Option<String> {
    let t = ctx.tree()?;
    let other = t
        .all
        .iter()
        .filter(|w| abs.starts_with(w))
        .max_by_key(|w| w.as_os_str().len())?;
    if !foreign(ctx, other, &t) {
        return None;
    }
    let kind = if *other == t.main {
        "the main checkout"
    } else {
        "another worktree"
    };
    Some(format!(
        "refused: {} is in {kind} {}, which is not yours. Work in your own checkout {} (a new one: atlas work new <branch>).",
        abs.display(),
        other.display(),
        t.root.display()
    ))
}

pub(super) fn write_verdict(ctx: &Ctx, raw: &str, base: &Path) -> Verdict {
    if raw.contains(['$', '`']) || raw.starts_with("/dev/") || raw == "NUL" {
        return None; // cannot be resolved statically
    }
    let path = match raw.find(['*', '?', '[', '{']) {
        None => raw,
        Some(0) => ".",
        Some(g) => &raw[..g],
    };
    let why = write_block(ctx, &ctx.physical(path, base))?;
    ctx.deny(Action::Write, why)
}

// ── targets nobody can read ─────────────────────────────────────────────────────────────────────────────────────

fn is_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

/// The variable named at the start of `s` (`$NAME`, `${NAME}`, `${NAME:-x}`): its name and its length.
fn variable(s: &str) -> Option<(&str, usize)> {
    let rest = s.strip_prefix('$')?;
    let (braced, body) = match rest.strip_prefix('{') {
        Some(b) => (true, b),
        None => (false, rest),
    };
    if !is_name(body) {
        return None;
    }
    let end = body
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(body.len());
    let name = &body[..end];
    if !braced {
        return Some((name, end + 1));
    }
    let after = &body[end..];
    let close = after.find('}')?;
    let modifier = &after[..close];
    let default = modifier.strip_prefix(':').unwrap_or(modifier);
    (modifier.is_empty() || default.starts_with(['-', '?', '=']))
        .then_some((name, 2 + end + close + 1))
}

fn lookup(ctx: &Ctx, state: &State, name: &str) -> Option<String> {
    if let Some(v) = state.env.get(name) {
        return (!v.contains(['$', '`'])).then(|| v.clone());
    }
    match name {
        "HOME" => Some(ctx.home.to_string_lossy().into_owned()),
        "TMPDIR" => Some(ctx.temp.to_string_lossy().into_owned()),
        "PWD" if state.lost.is_none() => Some(state.cwd.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// What `$(inner)` prints, for the few commands whose answer is certain enough.
fn substitution(ctx: &Ctx, state: &State, inner: &str) -> Option<String> {
    let segments = shell::parse(inner);
    let [Segment { words, .. }] = segments.as_slice() else {
        return None;
    };
    let words: Vec<String> = words.iter().map(|w| expand(ctx, state, w)).collect();
    let (cmd, mut args) = words.split_first().map(|(c, a)| (c.as_str(), a))?;
    let show = |p: PathBuf| p.to_string_lossy().into_owned();
    match cmd {
        "pwd" => state.lost.is_none().then(|| show(state.cwd.clone())),
        "git" => {
            let mut dir = ".";
            if args.first().is_some_and(|a| a == "-C") {
                dir = args.get(1)?;
                args = &args[2..];
            }
            if args != ["rev-parse", "--show-toplevel"]
                || dir.contains(['$', '`'])
                || (state.lost.is_some() && !Path::new(dir).is_absolute())
            {
                return None;
            }
            ctx.tree_at(&ctx.physical(dir, &state.cwd))
                .map(|t| show(t.root.clone()))
        }
        "mktemp" => {
            let temp = ctx.temp.to_string_lossy().into_owned();
            let mut parent: Option<String> = None;
            let mut template: Option<&str> = None;
            let mut in_temp = false;
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if a == "-p" {
                    parent = it.next().cloned();
                } else if let Some(rest) = a.strip_prefix("--tmpdir") {
                    let dir = rest.strip_prefix('=').filter(|d| !d.is_empty());
                    parent = Some(dir.map_or_else(|| temp.clone(), str::to_string));
                } else if a == "-t" {
                    in_temp = true;
                } else if !a.starts_with('-') {
                    template = Some(a);
                }
            }
            if in_temp {
                parent.get_or_insert_with(|| temp.clone());
            }
            let name = template.unwrap_or("mktemp.XXXXXX");
            let path = match (&parent, template) {
                (Some(p), _) => show(Path::new(p).join(name)),
                (None, None) => show(ctx.temp.join(name)),
                (None, Some(t)) => t.to_string(),
            };
            if path.contains(['$', '`'])
                || (state.lost.is_some() && !Path::new(&path).is_absolute())
            {
                return None;
            }
            Some(show(ctx.physical(&path, &state.cwd)))
        }
        _ => None,
    }
}

/// `word` with what can be known put in; the rest stays as written.
pub(super) fn expand(ctx: &Ctx, state: &State, word: &str) -> String {
    if !word.contains('$') {
        return word.to_string();
    }
    let mut out = String::new();
    let mut rest = word;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with("$(") {
            let close = close_paren(rest.as_bytes(), 2);
            let whole = &rest[..(close + 1).min(rest.len())];
            match substitution(ctx, state, &rest[2..close]) {
                Some(v) => out.push_str(&v),
                None => out.push_str(whole),
            }
            rest = &rest[whole.len()..];
        } else if let Some((name, len)) = variable(rest) {
            match lookup(ctx, state, name) {
                Some(v) => out.push_str(&v),
                None => out.push_str(&rest[..len]),
            }
            rest = &rest[len..];
        } else {
            out.push('$');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Can `path` not be told: something unknown in it, or relative to an unknown directory.
pub(super) fn unresolved(state: &State, path: &str) -> bool {
    path.contains(['$', '`'])
        || (state.lost.is_some() && !Path::new(path).is_absolute() && !path.starts_with('~'))
}

pub(super) fn refers_to_loop(state: &State, word: &str) -> bool {
    word.split('$').skip(1).any(|rest| {
        let rest = rest.strip_prefix('{').unwrap_or(rest);
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        is_name(rest) && state.env.get(&rest[..end]).is_some_and(|v| v == LOOP)
    })
}

/// `/tmp/x-$i`: whatever the unknown part is, it lands under a temp dir.
pub(super) fn under_temp(ctx: &Ctx, path: &str) -> bool {
    let Some(at) = path.find(['$', '`']) else {
        return false;
    };
    if path[at..].contains("..") {
        return false;
    }
    let dir = &path[..path[..at].rfind('/').map_or(0, |i| i + 1)];
    Path::new(dir).is_absolute() && under_scratch(ctx, &ctx.physical(dir, &ctx.cwd))
}

pub(super) fn unresolved_verdict(ctx: &Ctx, what: &str, target: &str) -> Verdict {
    ctx.deny(
        Action::Delete,
        format!(
            "refused: {what} on `{target}`, which the guard cannot resolve (a shell variable, a loop, xargs or a command substitution), so it may be a checkout that is not yours. Write the literal path, or assign it in the same command (D=/absolute/path, or D=$(mktemp -d) for scratch)."
        ),
    )
}

/// The first of `paths` that a delete of `what` is refused for.
pub(super) fn first_delete<'a>(
    ctx: &Ctx,
    paths: impl IntoIterator<Item = &'a str>,
    base: &Path,
    what: &str,
) -> Verdict {
    paths
        .into_iter()
        .find_map(|p| delete_verdict(ctx, p, base, what))
}
