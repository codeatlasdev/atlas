//! The rules for `git` and `gh`.

use std::path::{Path, PathBuf};

use super::checkouts::{foreign_checkout, of_git_directory};
use super::files::{State, unresolved_verdict, write_block};
use super::paths::rooted;
use super::{Action, Ctx, Refusal, Verdict, protected, worktree};

/// Git subcommands that change the files of the checkout they run in.
const MUTATES_TREE: &[&str] = &[
    "add",
    "rm",
    "mv",
    "commit",
    "checkout",
    "switch",
    "restore",
    "reset",
    "merge",
    "rebase",
    "pull",
    "cherry-pick",
    "revert",
    "apply",
    "am",
    "clean",
    "stash",
];

pub(super) const MERGE_REFUSED: &str = "refused: agents never merge a pull request (no `gh pr merge`, no `bun run pr:merge`, no API merge, no auto-merge). Leave it open and tell the maintainer it is ready; a maintainer merges it. `bun run pr:merge <N> --dry-run` is fine: it only prints what it would do.";

const BOARD_REFUSED: &str = "refused: the board of the repository is written by Atlas only: `atlas work hold`, `release`, `claim` or `known`.";

/// A push that writes the board's ref by hand.
fn board_verdict(ctx: &Ctx, dests: &[String]) -> Verdict {
    let board = |d: &String| d.starts_with("refs/atlas/") || d == "atlas/board";
    if dests.iter().any(board) {
        return ctx.deny(Action::Push, BOARD_REFUSED.into());
    }
    None
}

/// A short-option cluster (`-fd`) containing `short`.
fn cluster(a: &str, short: &[char]) -> bool {
    a.len() > 1
        && a.starts_with('-')
        && a[1..].chars().all(|c| c.is_ascii_alphabetic())
        && a.contains(short)
}

fn push_verdict(ctx: &Ctx, args: &[String], dir: &Path) -> Verdict {
    let strict = ctx.strict(dir);
    let push = |message: String| {
        if strict {
            ctx.deny(Action::Push, message)
        } else {
            None
        }
    };
    let mut positional = Vec::new();
    let mut force = false;
    let mut delete = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--no-verify" {
            if let v @ Some(_) = push(
                "refused: git push --no-verify skips the repo's pre-push guard; remove the flag."
                    .into(),
            ) {
                return v;
            }
        } else if a == "--all" || a == "--mirror" {
            if let v @ Some(_) = push(format!(
                "refused: git push {a} pushes main as well; push your branch by name (git push -u origin <branch>)."
            )) {
                return v;
            }
            // A mirror also overwrites and deletes whatever the remote has that this clone does not.
            force |= a == "--mirror" && !strict;
        } else if a == "--delete" || a == "--prune" {
            delete = true;
        } else if a == "--force"
            || a.starts_with("--force-with-lease")
            || a == "--force-if-includes"
        {
            force = true;
        } else if cluster(a, &['f', 'd']) {
            force |= a.contains('f');
            delete |= a.contains('d');
        } else if ["--repo", "-o", "--push-option", "--receive-pack", "--exec"].contains(&a) {
            i += 1;
        } else if !a.starts_with('-') {
            positional.push(a);
        }
        i += 1;
    }
    let refspecs = positional.get(1..).unwrap_or_default();
    let current = ctx.branch(dir).unwrap_or_default();
    let mut dests = Vec::new();
    if refspecs.is_empty() {
        dests.push(current.clone());
    }
    for spec in refspecs {
        let mut spec = *spec;
        if let Some(rest) = spec.strip_prefix('+') {
            force = true;
            spec = rest;
        }
        let mut split = spec.split(':');
        let src = split.next().unwrap_or_default();
        let dst = split.next().unwrap_or(src);
        delete |= src.is_empty();
        let named = if dst.is_empty() { src } else { dst };
        let dest = if named == "HEAD" { &current } else { named };
        dests.push(dest.strip_prefix("refs/heads/").unwrap_or(dest).to_string());
    }
    if let v @ Some(_) = board_verdict(ctx, &dests) {
        return v;
    }
    for dest in &dests {
        if protected(dest) || dest.contains('*') {
            let to = if dest.is_empty() {
                "the current branch"
            } else {
                dest
            };
            if let v @ Some(_) = push(format!(
                "refused: git push to {to}. main and release/* change only through a reviewed pull request: push your branch (git push -u origin <type/short-desc>) and open a draft PR (gh pr create --draft)."
            )) {
                return v;
            }
        }
    }
    if force
        && let v @ Some(_) = ctx.deny(
            Action::ForcePush,
            "refused: force-push rewrites remote history and can destroy other people's commits. Push a new commit instead (git push); if a rebase really is needed, ask the maintainer.".into(),
        )
    {
        return v;
    }
    if delete {
        return ctx.deny(
            Action::Delete,
            "refused: deleting remote branches or tags is a maintainer action; leave the branch, GitHub removes it when the PR merges.".into(),
        );
    }
    None
}

/// Does `git <sub> <rest>` throw away work: uncommitted changes or untracked files.
pub(super) fn discards(sub: &str, rest: &[String]) -> bool {
    let has = |long: &[&str], short: Option<char>| {
        rest.iter()
            .any(|a| long.contains(&a.as_str()) || short.is_some_and(|s| cluster(a, &[s])))
    };
    match sub {
        "reset" => has(&["--hard", "--merge", "--keep"], None),
        "clean" => has(&["--force"], Some('f')) && !has(&["--dry-run"], Some('n')),
        "checkout" => has(&["--force", "--", "."], Some('f')),
        "switch" => has(&["--force", "--discard-changes"], Some('f')),
        "restore" => !has(&["--staged"], Some('S')) || has(&["--worktree"], Some('W')),
        "rm" => !has(&["--cached", "--dry-run"], Some('n')),
        _ => false,
    }
}

/// `git <sub>` changes the files of the checkout containing `dir`: refuse it when that loses somebody's work, or, when
/// strict, when the checkout is not yours.
fn mutation_verdict(ctx: &Ctx, sub: &str, rest: &[String], dir: &Path) -> Verdict {
    if ctx.strict(dir) {
        if ctx.tree().is_some() {
            if let Some(why) = write_block(ctx, dir) {
                let shown = dir.display().to_string();
                let tail = why
                    .strip_prefix("refused: ")
                    .and_then(|w| w.split_once(' '))
                    .map_or(why.as_str(), |(_, t)| t);
                return ctx.deny(
                    Action::Write,
                    format!("refused: git {sub} would change files in {shown}, which {tail}"),
                );
            }
        } else if let Some(other) = foreign_checkout(ctx, dir) {
            // Outside mode: the session runs in no checkout, so every checkout is someone else's.
            let session = ctx.session.as_deref().unwrap_or("<your-session-id>");
            return ctx.deny(
                Action::Write,
                format!(
                    "refused: git {sub} would change files in the checkout {}, which is not yours: this session runs in no checkout, and a checkout belongs to the session that works in it. Do your work in a worktree you create (atlas work new <branch>, or git worktree add --lock --reason \"owner=session:{session} <short-name>\" …).",
                    other.display()
                ),
            );
        }
    }
    if sub != "stash"
        && discards(sub, rest)
        && let Some(other) = foreign_checkout(ctx, dir)
        && ctx.dirty(&other)
    {
        return ctx.deny(
            Action::Write,
            format!(
                "refused: git {sub} would discard uncommitted work in {}, which is not your checkout. Its owner saves it first (atlas work save <name>); work in your own worktree (atlas work new <branch>).",
                other.display()
            ),
        );
    }
    None
}

fn config_verdict(ctx: &Ctx, rest: &[String], dir: &Path) -> Verdict {
    let words: Vec<String> = rest
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(|a| a.to_lowercase())
        .collect();
    let read = words.first().is_some_and(|w| w == "get" || w == "list")
        || rest
            .iter()
            .any(|a| ["--get", "--get-all", "--get-regexp", "--list", "-l"].contains(&a.as_str()));
    if read {
        return None;
    }
    let section = rest.iter().any(|a| {
        let a = a.strip_prefix("--").unwrap_or(a);
        a == "remove-section" || a == "rename-section"
    });
    let key = words.iter().find(|w| {
        if section {
            *w == "atlas" || *w == "core"
        } else {
            [
                "core.hookspath",
                "atlas.agentwrites",
                "atlas.agentguard",
                "atlas.maintainerok",
            ]
            .contains(&w.as_str())
        }
    })?;
    // A project moves its own hooks path freely; the keys that open the guard are never an agent's.
    if key.starts_with("core") && !ctx.strict(dir) {
        return None;
    }
    ctx.deny(
        Action::Config,
        format!("refused: {key} configures the agent guards; only a maintainer changes it."),
    )
}

/// Where a `git` command acts, read from its global options and environment.
struct Target {
    /// The checkout of the subcommand.
    dir: PathBuf,
    /// Every checkout whose files it may change.
    touched: Vec<PathBuf>,
    /// Set while the checkout the command acts on cannot be told.
    lost: Option<String>,
    /// Index of the subcommand in the arguments.
    sub: usize,
}

/// The options before the subcommand; `Err` is a refusal one of them earns.
fn target(
    ctx: &Ctx,
    args: &[String],
    state: &State,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Target, Refusal> {
    let mut dir = state.cwd.clone();
    let mut lost = state.lost.clone();
    let mut chooses = |v: &str| {
        if v.contains(['$', '`']) {
            lost = Some(v.to_string());
        } else if rooted(v) || v.starts_with('~') {
            lost = None;
        }
    };
    let (git_dir_env, work_tree_env) = (env("GIT_DIR"), env("GIT_WORK_TREE"));
    for v in [&git_dir_env, &work_tree_env].into_iter().flatten() {
        chooses(v);
    }
    let known = |v: &Option<String>| -> Option<PathBuf> {
        v.as_deref()
            .filter(|v| !v.contains(['$', '`']))
            .map(|v| ctx.physical(v, &state.cwd))
    };
    let mut work_tree = known(&work_tree_env);
    let mut git_dir = known(&git_dir_env);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (flag, joined) = match a.split_once('=') {
            Some((f, v)) if f == "--work-tree" || f == "--git-dir" => (f, Some(v)),
            _ => (a, None),
        };
        if matches!(flag, "-C" | "--work-tree" | "--git-dir") {
            let value = joined.unwrap_or_else(|| {
                i += 1;
                args.get(i).map_or(".", String::as_str)
            });
            chooses(value);
            let to = ctx.physical(value, &dir);
            match flag {
                "-C" => dir = to,
                "--work-tree" => work_tree = Some(to),
                _ => git_dir = Some(to),
            }
        } else if a == "-c" {
            i += 1;
            if let Some(refusal) = config_override(ctx, args.get(i), &dir) {
                return Err(refusal);
            }
        } else if ["--namespace", "--super-prefix", "--exec-path"].contains(&a) {
            i += 1;
        } else if !a.starts_with('-') {
            break;
        }
        i += 1;
    }
    // The checkout a command acts on: `--work-tree` wins, then the checkout that owns `--git-dir`. With only a git dir,
    // git also treats the current directory as the work tree, so both are affected.
    let mut touched = Vec::new();
    if let Some(w) = work_tree {
        dir = w;
    } else if let Some(g) = git_dir {
        touched.push(dir.clone());
        dir = of_git_directory(ctx, &g).unwrap_or(dir);
    }
    if !touched.contains(&dir) {
        touched.push(dir.clone());
    }
    Ok(Target {
        dir,
        touched,
        lost,
        sub: i,
    })
}

/// `git -c <key=value>`.
fn config_override(ctx: &Ctx, setting: Option<&String>, dir: &Path) -> Verdict {
    let hooks = setting.is_some_and(|v| v.to_lowercase().starts_with("core.hookspath="));
    if !hooks || !ctx.strict(dir) {
        return None;
    }
    ctx.deny(
        Action::Push,
        "refused: git -c core.hooksPath=… switches off the repo's git hooks (the pre-push guard); remove it.".into(),
    )
}

pub(super) fn verdict(
    ctx: &Ctx,
    args: &[String],
    state: &State,
    env: &dyn Fn(&str) -> Option<String>,
) -> Verdict {
    let target = match target(ctx, args, state, env) {
        Ok(t) => t,
        Err(refusal) => return Some(refusal),
    };
    let sub = args.get(target.sub)?.as_str();
    let rest = &args[target.sub + 1..];
    if let Some(lost) = &target.lost
        && discards(sub, rest)
        && let v @ Some(_) = unresolved_verdict(ctx, &format!("git {sub}"), lost)
    {
        return v;
    }
    let reads_stash =
        sub == "stash" && matches!(rest.first().map(String::as_str), Some("list" | "show"));
    if MUTATES_TREE.contains(&sub) && !reads_stash {
        for d in &target.touched {
            if let v @ Some(_) = mutation_verdict(ctx, sub, rest, d) {
                return v;
            }
        }
    }
    let dir = &target.dir;
    match sub {
        "worktree" => worktree::verdict(ctx, rest, dir),
        "stash" if !reads_stash => stash_verdict(ctx, dir),
        "push" => push_verdict(ctx, rest, dir),
        "branch" | "tag" | "update-ref" => local_ref_verdict(ctx, sub, rest, dir),
        "config" => config_verdict(ctx, rest, dir),
        _ => None,
    }
}

fn stash_verdict(ctx: &Ctx, dir: &Path) -> Verdict {
    let shared = ctx.strict(dir) || ctx.tree_at(dir).is_some_and(|t| t.all.len() > 1);
    if !shared {
        return None;
    }
    ctx.deny(
        Action::Stash,
        "refused: git stash is shared by every worktree of this repository (one refs/stash), so another agent's `git stash pop` applies your work. Keep it with `atlas work save <name>`, commit a WIP commit on your branch, or save a patch: git diff > /tmp/x.patch, and apply it with git apply.".into(),
    )
}

/// Deleting or moving a local branch, tag or ref.
fn local_ref_verdict(ctx: &Ctx, sub: &str, rest: &[String], dir: &Path) -> Verdict {
    let has = |test: &dyn Fn(&str) -> bool| rest.iter().any(|a| test(a));
    let (removes, message) = match sub {
        "branch" => (
            has(&|a| a == "--delete" || cluster(a, &['d', 'D'])),
            "refused: deleting branches is a maintainer action; leave it, `atlas work done` and the PR merge clean up.",
        ),
        "tag" => (
            has(&|a| a == "--delete" || a == "--force" || cluster(a, &['d', 'f', 'D'])),
            "refused: deleting or moving a tag is a maintainer action (v* tags are immutable); create a new tag instead.",
        ),
        _ => (
            has(&|a| a == "-d"),
            "refused: git update-ref -d deletes a ref; that is a maintainer action.",
        ),
    };
    if !removes || !ctx.strict(dir) {
        return None;
    }
    ctx.deny(Action::Delete, message.into())
}

pub(super) fn gh_verdict(ctx: &Ctx, args: &[String], cwd: &Path) -> Verdict {
    let positional: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with('-'))
        .collect();
    let merge = || {
        if ctx.strict(cwd) {
            ctx.deny(Action::Merge, MERGE_REFUSED.into())
        } else {
            None
        }
    };
    if positional.starts_with(&["pr", "merge"]) {
        return merge();
    }
    if positional.first() != Some(&"api") {
        return None;
    }
    let text = args.join(" ");
    let merges = text.contains("mergePullRequest")
        || text.contains("enablePullRequestAutoMerge")
        || text.split("pulls/").skip(1).any(|rest| {
            let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            tail.len() < rest.len() && tail.starts_with("/merge")
        });
    if merges {
        return merge();
    }
    let upper = text.to_uppercase();
    let writes = text.contains("updateRef")
        || args.iter().any(|a| {
            ["-f", "-F", "--field", "--raw-field", "--input"]
                .iter()
                .any(|f| a.starts_with(f))
        })
        || ["-X", "--METHOD"].iter().any(|flag| {
            ["", " ", "="].iter().any(|sep| {
                ["POST", "PATCH", "PUT", "DELETE"]
                    .iter()
                    .any(|m| upper.contains(&format!("{flag}{sep}{m}")))
            })
        });
    if writes && text.contains("refs/atlas/") {
        return ctx.deny(Action::Push, BOARD_REFUSED.into());
    }
    let deletes = ["-X", "--METHOD"].iter().any(|flag| {
        ["", " ", "="]
            .iter()
            .any(|sep| upper.contains(&format!("{flag}{sep}DELETE")))
    });
    if deletes && text.contains("git/refs/") {
        return ctx.deny(
            Action::Delete,
            "refused: deleting branches or tags through the API is a maintainer action.".into(),
        );
    }
    None
}
