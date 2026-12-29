//! The agent guard: a tool call in, allow or refuse out, with what to do instead. It reads commands, it is not a
//! sandbox: a script file can still do harm.
//!
//! Two levels. Every project gets the rules that keep somebody's work from being lost: other people's worktrees and
//! checkouts, a shared `git stash`, discarding uncommitted work that is not the caller's, force-push, deleting remote
//! branches and tags. `agents.guard: strict` in `atlas.yaml` adds the rest (writes only inside one's own worktree,
//! protected branches, merging). Heavy commands are refused wherever an action declares `heavy: true`.
//!
//! `testdata/agent-guard-cases.json` is the contract; the TypeScript guard of this repository answers the same file.

mod bulk;
mod checkouts;
mod context;
mod files;
mod git;
pub mod heavy;
mod inline;
pub mod paths;
mod payload;
mod prepush;
mod shell;
mod walk;
mod worktree;

use std::path::PathBuf;

pub use context::{Ctx, GRANT_KEY, OVERRIDE_ENV, Tree};
pub use payload::{from_hook, from_omp, hook_session, root_session};
pub use prepush::{PushRef, decide_push, parse_push_lines};

/// What a maintainer's override can lift (comma list in `ATLAS_MAINTAINER_OK`, or `all`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Write,
    Push,
    ForcePush,
    Merge,
    Stash,
    Delete,
    Config,
    Heavy,
    /// The command tried to give itself the override: nothing lifts it.
    SelfOverride,
}

impl Action {
    pub const LIFTABLE: [Action; 8] = [
        Action::Write,
        Action::Push,
        Action::ForcePush,
        Action::Merge,
        Action::Stash,
        Action::Delete,
        Action::Config,
        Action::Heavy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Action::Write => "write",
            Action::Push => "push",
            Action::ForcePush => "force-push",
            Action::Merge => "merge",
            Action::Stash => "stash",
            Action::Delete => "delete",
            Action::Config => "config",
            Action::Heavy => "heavy",
            Action::SelfOverride => "self-override",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub action: Action,
    pub message: String,
}

/// `None`: the call may run.
pub type Verdict = Option<Refusal>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lang {
    Py,
    Js,
    Perl,
    Ruby,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Write {
        paths: Vec<String>,
    },
    Bash {
        command: String,
        cwd: Option<PathBuf>,
    },
    Eval {
        lang: Lang,
        code: String,
    },
    /// A tool call that changes files the guard cannot tell from its input.
    Unreadable {
        tool: String,
    },
}

/// The branches only a reviewed change may move.
fn protected(branch: &str) -> bool {
    branch == "main" || branch == "master" || branch.starts_with("release/")
}

/// Whether Atlas, doing `action` (`Merge`, or `Push` to `branch`) for a caller, needs the person's grant: the rule a
/// tool call of theirs would meet. A person never does, nor anybody at the default level; [`Ctx::lifted`] says whether
/// the grant is there.
pub fn needs_grant(ctx: &Ctx, agent: bool, action: Action, branch: &str) -> bool {
    agent && ctx.strict(&ctx.cwd) && (action != Action::Push || protected(branch))
}

/// The one decision. Everything it knows about the machine comes through `ctx`.
pub fn decide(call: &Call, ctx: &Ctx) -> Verdict {
    match call {
        Call::Write { paths } => paths
            .iter()
            .find_map(|p| files::write_verdict(ctx, p, &ctx.cwd)),
        Call::Unreadable { tool } => ctx.deny(
            Action::Write,
            format!(
                "refused: the guard cannot read which files this `{tool}` call changes, so it may be another checkout. Name every file in the form the tool documents (`@@:open <path>` at column zero for each file, or `[path#TAG]`), or pass `path`; for a new or whole file use `write`."
            ),
        ),
        Call::Bash { command, cwd } => {
            if command.contains(OVERRIDE_ENV) {
                return Some(self_override("command"));
            }
            let base = cwd
                .as_ref()
                .map_or_else(|| ctx.cwd.clone(), |c| ctx.physical(&c.to_string_lossy(), &ctx.cwd));
            walk::command(ctx, command, &base).or_else(|| {
                if ctx.heavy_job {
                    return None;
                }
                let queued = heavy::queued_form(command, &base, false)?;
                ctx.deny(Action::Heavy, queued.refusal)
            })
        }
        Call::Eval { lang, code } => {
            if code.contains(OVERRIDE_ENV) {
                return Some(self_override("code"));
            }
            walk::eval(ctx, lang, code)
        }
    }
}

fn self_override(what: &str) -> Refusal {
    Refusal {
        action: Action::SelfOverride,
        message: format!(
            "refused: the {what} mentions {OVERRIDE_ENV}. Only a maintainer sets it, in the environment the session was launched with. Remove it; if you need that action, ask the maintainer to run it, or to grant it on this machine (docs/contributing.md \"Machine grant\")."
        ),
    }
}

#[cfg(test)]
mod tests;
