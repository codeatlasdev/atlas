//! Validation of every [`Request`] before the helper acts on it. Pure functions: no filesystem, no
//! process, no uid lookups, so every rejection is a plain unit test.
//!
//! The rules are the helper's whole defence, since it runs as root: a fixed user shape, an argv
//! that is data (never a shell) with an allowed binary, a cwd inside that crewmate's directory,
//! and an environment without anything that changes how a binary loads.

use std::fmt;
use std::path::Path;

use super::protocol::{GitReq, MAX_MESSAGE, Request, SpawnReq};

/// Prefix of every crewmate's Linux user.
pub const USER_PREFIX: &str = "atlas-cm-";
/// Parent of every crewmate's directory (`<CM_ROOT>/<slug>/{home,work,crew-runtime}`).
pub const CM_ROOT: &str = atlas_core::heavy::CREW_CM_ROOT;
/// Whether `bin` is one of the binaries a crewmate can be started as by bare name: a built-in agent's, by bare name
/// (`data/agents.json`, compiled into this binary, so the root helper's allowlist is fixed at build time).
pub fn is_engine_binary(bin: &str) -> bool {
    atlas_core::agents::by_bin(bin).is_some()
}
/// Whether `argv` is the line of the `gate` tool (`devenv::gate::command_line`): the server's own `atlas`
/// ([`ATLAS_BIN`](super::layout::ATLAS_BIN)) as `run --heavy --label <label> -- sh -c <gate>`, and nothing else. `atlas`
/// is a general program (`down`, `dev`, `crew ...`), so no other subcommand, option, program after `--` or path is
/// accepted; the label is one word that is not an option; the gate is the text `sh` reads, as the agent's own shell would.
pub fn is_gate_run(argv: &[String]) -> bool {
    matches!(
        argv,
        [bin, run, heavy, label_flag, label, dashes, sh, c, _gate]
            if bin == super::layout::ATLAS_BIN
                && run == "run"
                && heavy == "--heavy"
                && label_flag == "--label"
                && !label.starts_with('-')
                && dashes == "--"
                && sh == "sh"
                && c == "-c"
    )
}
/// The only git subcommands hostd may run as a crewmate: what the guards, the checkout and the GitHub
/// reply read from the tree (`diff`, `ls-files`, `log`, `status`, `rev-parse`, `symbolic-ref`,
/// `merge-base`, `remote`, `worktree`, `rev-list`, `for-each-ref`), the ones that talk to the network (`clone`, `fetch`,
/// `pull`, `ls-remote`), the ones that start a task on a clean tree (`checkout`, `add`, `commit`: what the last task left is committed
/// on a leftover branch first, as [`COMMIT_IDENTITY`]), and `branch`, only as `branch -D` of the leftover or task branch
/// of the crewmate the request runs as (`check_branch`; no other form of `branch` is accepted), and `config`, only the three forms that
/// cut the clone's own config down (`check_config`).
pub const GIT_SUBCOMMANDS: [&str; 23] = [
    "clone",
    "fetch",
    "pull",
    "status",
    "rev-parse",
    "symbolic-ref",
    "remote",
    "diff",
    "ls-files",
    "log",
    "merge-base",
    "worktree",
    "rev-list",
    "for-each-ref",
    "branch",
    "checkout",
    "add",
    "commit",
    "config",
    "write-tree",
    "commit-tree",
    "update-ref",
    "ls-remote",
];
/// Who a `git commit` of hostd's is (author and committer): the crewmate has no identity of its own configured, and
/// the commit is Atlas's (the leftovers of a task), not the agent's.
pub const COMMIT_IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Atlas crew"),
    ("GIT_AUTHOR_EMAIL", "crew@atlas.invalid"),
    ("GIT_COMMITTER_NAME", "Atlas crew"),
    ("GIT_COMMITTER_EMAIL", "crew@atlas.invalid"),
];
/// Longest a git request may run before the helper ends it (a clone of a large repo).
pub const MAX_GIT_SECS: u64 = 3600;
/// Signals hostd may send: HUP, INT, KILL, TERM, CONT.
pub const SIGNALS: [i32; 5] = [1, 2, 9, 15, 18];
const MAX_ARGS: usize = 256;
const MAX_ENV: usize = 128;
const MAX_ITEM: usize = 16 * 1024;
const MAX_DIM: u16 = 1000;
/// Hex characters of a crewmate id kept in its user name (Linux user names are at most 32 bytes).
const SLUG_LEN: usize = 12;

/// Why a request was refused. Reasons name the rule, never echo large input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    BadUser(String),
    BadBinary(String),
    BadGit(String),
    BadArg(&'static str),
    BadCwd(String),
    BadEnv(String),
    BadSignal(i32),
    BadSize,
    BadTask,
    BadPeer,
    TooLarge,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadUser(u) => write!(f, "not a provisioned crewmate user: {u:?}"),
            Self::BadBinary(b) => write!(f, "binary not allowed: {b:?}"),
            Self::BadGit(g) => write!(f, "git subcommand not allowed: {g:?}"),
            Self::BadArg(why) => write!(f, "bad argv: {why}"),
            Self::BadCwd(c) => write!(f, "cwd outside the crewmate directory: {c:?}"),
            Self::BadEnv(k) => write!(f, "environment variable not allowed: {k:?}"),
            Self::BadSignal(s) => write!(f, "signal not allowed: {s}"),
            Self::BadSize => f.write_str("terminal size out of range"),
            Self::BadTask => {
                f.write_str("a task label is 1 to 64 letters, digits, `-`, `_` or `.`")
            }
            Self::BadPeer => {
                f.write_str("a hook connection is between IPv4 loopback or 198.18.0.0/15 addresses")
            }
            Self::TooLarge => f.write_str("message too large"),
        }
    }
}

impl std::error::Error for Refused {}

/// The user name of a crewmate: `atlas-cm-` and the first 12 hex digits of its id
/// (`3f2a9c1e-...` → `atlas-cm-3f2a9c1e....`). `None` when `id` is not a lowercase UUID.
pub fn user_for(id: &str) -> Option<String> {
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    let shape = id.len() == 36
        && id.chars().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
        });
    shape.then(|| format!("{USER_PREFIX}{}", &hex[..SLUG_LEN]))
}

/// The slug of a valid user name (`atlas-cm-<12 hex>`), the directory name under [`CM_ROOT`].
pub fn slug_of(user: &str) -> Result<&str, Refused> {
    user.strip_prefix(USER_PREFIX)
        .filter(|s| {
            s.len() == SLUG_LEN
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| Refused::BadUser(clip(user)))
}

/// The directory every path of this crewmate lives under.
pub fn dir_of(user: &str) -> Result<String, Refused> {
    dir_in(CM_ROOT, user)
}

/// [`dir_of`] under another root (tests use a temp dir; production is always [`CM_ROOT`]).
pub fn dir_in(root: &str, user: &str) -> Result<String, Refused> {
    Ok(format!("{root}/{}", slug_of(user)?))
}

fn clip(s: &str) -> String {
    s.chars().take(64).collect()
}

/// Check a whole request. `body_len` is the size of the JSON it arrived in.
pub fn check(req: &Request, body_len: usize) -> Result<(), Refused> {
    check_in(CM_ROOT, super::layout::CAPTURE_DIR, req, body_len)
}

/// [`check`] with the crewmates' parent directory and the capture runtime's given (the helper validates against the
/// ones it was configured with, the same `exec` re-checks).
pub fn check_in(root: &str, capture: &str, req: &Request, body_len: usize) -> Result<(), Refused> {
    if body_len > MAX_MESSAGE {
        return Err(Refused::TooLarge);
    }
    match req {
        Request::Spawn(s) => check_spawn_in(root, capture, s),
        Request::Signal { sig, .. } => SIGNALS
            .contains(sig)
            .then_some(())
            .ok_or(Refused::BadSignal(*sig)),
        Request::Reap { user }
        | Request::SetUserMemoryCap { user, .. }
        | Request::SetUserLimits { user, .. }
        | Request::LeafStats { user }
        | Request::EndHeavy { user, .. }
        | Request::ContainersUp { user }
        | Request::ContainersDown { user } => slug_of(user).map(|_| ()),
        Request::EndTask { user, task } => {
            slug_of(user)?;
            crate::crew::pane::is_plain_name(task)
                .then_some(())
                .ok_or(Refused::BadArg("task"))
        }
        Request::Git(g) => check_git_in(root, g),
        Request::PeerTask { user, peer, local } => {
            slug_of(user)?;
            (hook_address(peer.ip()) && hook_address(local.ip()))
                .then_some(())
                .ok_or(Refused::BadPeer)
        }
        Request::ReadFile(r) => {
            dir_in(root, &r.user)?;
            if !r.path.starts_with('/') || r.path.len() > MAX_ITEM || r.path.contains('\0') {
                return Err(Refused::BadArg("file path"));
            }
            Ok(())
        }
        Request::Wait { .. }
        | Request::Cwd { .. }
        | Request::MemoryCap
        | Request::Controllers
        | Request::Version
        | Request::SetMemoryCap { .. }
        | Request::SetHeavyMemory { .. } => Ok(()),
    }
}

/// An address a hook connection is between: IPv4 loopback, or an address of the crewmates' own network (`198.18.0.0/15`,
/// the veth of a crewmate in a network namespace of its own, #980: its agent reaches hostd at the host end of the pair).
fn hook_address(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback() || (v4.octets()[0] == 198 && matches!(v4.octets()[1], 18 | 19))
        }
        std::net::IpAddr::V6(_) => false,
    }
}

/// A task id as the helper takes it: it is only ever a label (kept in memory and in a JSON file, never a path), but it
/// is bounded and plain all the same.
pub fn is_task_label(t: &str) -> bool {
    (1..=64).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The rules for one spawn request (also what [`check`] runs for `Request::Spawn`).
pub fn check_spawn(s: &SpawnReq) -> Result<(), Refused> {
    check_spawn_in(CM_ROOT, super::layout::CAPTURE_DIR, s)
}

/// [`check_spawn`] with the crewmates' parent directory and the capture runtime's given.
pub fn check_spawn_in(root: &str, capture: &str, s: &SpawnReq) -> Result<(), Refused> {
    let dir = dir_in(root, &s.user)?;
    check_argv(&s.argv, capture, &dir)?;
    check_runner_env(s, capture)?;
    check_cwd(&s.cwd, &dir)?;
    check_env(s)?;
    if let Some(t) = &s.task
        && !is_task_label(t)
    {
        return Err(Refused::BadTask);
    }
    if s.cols == 0 || s.rows == 0 || s.cols > MAX_DIM || s.rows > MAX_DIM {
        return Err(Refused::BadSize);
    }
    Ok(())
}

/// The rules for one git request: a provisioned user, an allowed subcommand first, data-only arguments,
/// a cwd inside that crewmate's directory, a token that is one plain line, a bounded time.
pub fn check_git_in(root: &str, g: &GitReq) -> Result<(), Refused> {
    let dir = dir_in(root, &g.user)?;
    let sub = g.args.first().ok_or(Refused::BadArg("empty"))?;
    if !GIT_SUBCOMMANDS.contains(&sub.as_str()) {
        return Err(Refused::BadGit(clip(sub)));
    }
    if g.args.len() > MAX_ARGS {
        return Err(Refused::BadArg("too many arguments"));
    }
    for a in &g.args {
        if a.len() > MAX_ITEM {
            return Err(Refused::BadArg("argument too long"));
        }
        if a.contains('\0') {
            return Err(Refused::BadArg("NUL byte"));
        }
    }
    if sub == "branch" {
        check_branch(&g.user, &g.args)?;
    }
    if sub == "config" {
        check_config(&g.args)?;
    }
    if matches!(sub.as_str(), "write-tree" | "commit-tree" | "update-ref") {
        check_leftover_commit(&g.user, &g.args)?;
    }
    check_cwd(&g.cwd, &dir)?;
    if let Some(t) = &g.token
        && (t.is_empty()
            || t.len() > 1024
            || t.chars().any(|c| c.is_control() || c.is_whitespace()))
    {
        return Err(Refused::BadArg("token"));
    }
    if g.timeout_secs == 0 || g.timeout_secs > MAX_GIT_SECS {
        return Err(Refused::BadArg("timeout"));
    }
    Ok(())
}

/// The only `git branch` hostd needs: `branch -D` of one of the branches it made in the crewmate's clone, the
/// crewmate's own and nobody else's. Two shapes, where `id` is the crewmate the request runs as (its [`user_for`] is
/// `user`) and a plain name is letters, digits, `-` and `_` with no leading `-`:
///
/// - `crew/<id>/leftover-<task>`: what a task left in the tree (`leftovers::prune`);
/// - `atlas/<id>/task-<task>/<base>`: the branch of a task that had a worktree of its own (`project::remove_task_tree`),
///   `base` being the branch it started on: one or more segments, each plain but for `.` also allowed inside (a
///   release branch is `release/1.5`), never leading, and never `..`, an empty segment, or one ending in `.lock`.
///
/// Every other form (`-m`, `-c`, `--set-upstream-to`, a listing, extra arguments, another name or another crewmate's
/// branch) is refused: `branch` would otherwise rename, copy or delete whatever the crewmate has.
fn check_branch(user: &str, args: &[String]) -> Result<(), Refused> {
    let refuse = |why: &str| Err(Refused::BadGit(format!("branch: {why}")));
    let [_, flag, name] = args else {
        return refuse("only `branch -D <name>`");
    };
    if flag != "-D" {
        return refuse("only `branch -D <name>`");
    }
    let plain = |s: &str, dots: bool| {
        !s.is_empty()
            && !s.starts_with(['-', '.'])
            && !s.contains("..")
            && !s.ends_with(".lock")
            && s.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') || (dots && b == b'.')
            })
    };
    let mine = |id: &str| user_for(id).as_deref() == Some(user);
    let ok = if let Some(rest) = name.strip_prefix("crew/") {
        rest.split_once("/leftover-")
            .is_some_and(|(id, task)| mine(id) && plain(task, false))
    } else if let Some(rest) = name.strip_prefix("atlas/") {
        rest.split_once('/')
            .and_then(|(id, rest)| Some((id, rest.strip_prefix("task-")?)))
            .and_then(|(id, rest)| Some((id, rest.split_once('/')?)))
            .is_some_and(|(id, (task, base))| {
                mine(id) && plain(task, false) && base.split('/').all(|seg| plain(seg, true))
            })
    } else {
        false
    };
    if ok {
        Ok(())
    } else {
        refuse("not a leftover or task branch of this crewmate")
    }
}

/// The only forms of `write-tree`, `commit-tree` and `update-ref` hostd needs, to keep what a task left in its tree (#1004, N2):
/// `write-tree` (the index as a tree), `commit-tree <tree> [-p <parent>] -m <message>` (a commit object of it) and
/// `update-ref refs/heads/crew/<id>/leftover-<task> <commit>`, the crewmate's own leftover branch, and
/// `update-ref --no-deref -d refs/remotes/atlas-task/<task>/<branch>` (`--no-deref`: a symbolic ref the task wrote deletes itself, never
/// its target), the end of a task's own remote-tracking namespace, and nothing else.
/// The first two run in the task's write sandbox and write only objects of its own store; the others run in the clone, where no
/// task can write. Anything else (`--stdin`, another ref, a `-F` or `-S`) is refused: they would write refs or run a signer.
fn check_leftover_commit(user: &str, args: &[String]) -> Result<(), Refused> {
    let refuse = |why: &str| Err(Refused::BadGit(format!("{}: {why}", args[0])));
    let oid = |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a[..] {
        ["write-tree"] => Ok(()),
        ["commit-tree", tree, "-m", _] if oid(tree) => Ok(()),
        ["commit-tree", tree, "-p", parent, "-m", _] if oid(tree) && oid(parent) => Ok(()),
        ["update-ref", "--no-deref", "-d", name]
            if name
                .strip_prefix("refs/remotes/atlas-task/")
                .is_some_and(|r| {
                    r.split('/').count() >= 2
                        && r.split('/').all(|s| {
                            !s.is_empty()
                                && !s.starts_with(['-', '.'])
                                && !s.contains("..")
                                && !s.ends_with(".lock")
                                && s.bytes().all(|b| {
                                    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
                                })
                        })
                }) =>
        {
            Ok(())
        }
        ["update-ref", name, commit] if oid(commit) => {
            let ok = name
                .strip_prefix("refs/heads/crew/")
                .and_then(|r| r.split_once("/leftover-"))
                .is_some_and(|(id, task)| {
                    user_for(id).as_deref() == Some(user)
                        && !task.is_empty()
                        && !task.starts_with(['-', '.'])
                        && !task.contains("..")
                        && !task.ends_with(".lock")
                        && task
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                });
            if ok {
                Ok(())
            } else {
                refuse("only a leftover branch of this crewmate")
            }
        }
        _ => refuse(
            "only `write-tree`, `commit-tree <tree> [-p <parent>] -m <message>` and `update-ref <leftover branch> <commit>`",
        ),
    }
}

/// `branch.<name>.remote` = `origin` or `branch.<name>.merge` = `refs/heads/<branch>`: where a branch that hostd made tracks.
/// Git sets that up itself only from a remote's configured fetch refspec, and the clone has none for `origin` (a task fetches into
/// a namespace of its own, `sandbox::remote_env`), so hostd writes the two keys (`project::checkout_base`). Names are ref names
/// (what `git check-ref-format` accepts, as text).
fn tracking(key: &str, value: &str) -> bool {
    // A name git accepts for a branch (a base may hold `+`, `@` or `#`), minus what is not text or could be read as an option.
    let name = |r: &str| {
        !r.is_empty()
            && !r.starts_with(['-', '.', '/'])
            && !r.ends_with(['/', '.'])
            && !r.contains("..")
            && !r.contains("//")
            && !r.contains("@{")
            && !r.ends_with(".lock")
            && r.chars()
                .all(|c| !c.is_control() && !" ~^:?*[\\".contains(c))
    };
    let Some((branch, what)) = key.strip_prefix("branch.").and_then(|r| r.rsplit_once('.')) else {
        return false;
    };
    name(branch)
        && match what {
            "remote" => value == "origin",
            "merge" => value.strip_prefix("refs/heads/").is_some_and(name),
            _ => false,
        }
}

/// The only `git config` hostd needs, all of the clone's own file (`--local`): list the names set, remove one name, pin the
/// two settings that keep a clone's hooks and `fsmonitor` from running (`project::seal_clone`, #1004), and say what a branch it made
/// tracks ([`tracking`]). Every other form (a value, `--global`, `--system`, a file, an include) is refused: `config` would
/// otherwise write what git runs.
fn check_config(args: &[String]) -> Result<(), Refused> {
    let refuse = |why: &str| Err(Refused::BadGit(format!("config: {why}")));
    let key = |k: &str| {
        !k.is_empty() && !k.starts_with('-') && k.contains('.') && !k.contains(['\n', '\0'])
    };
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a[1..] {
        ["--local", "--list", "--name-only"] => Ok(()),
        ["--local", "--unset-all", k] if key(k) => Ok(()),
        ["--local", "core.hooksPath", "/dev/null"] | ["--local", "core.fsmonitor", "false"] => {
            Ok(())
        }
        ["--local", k, v] if tracking(k, v) => Ok(()),
        _ => refuse(
            "only `--local --list --name-only`, `--local --unset-all <key>`, the pinned core.hooksPath and core.fsmonitor, and a branch's tracking",
        ),
    }
}

/// The argv of a capture: the capture runtime's own Node (`layout::capture_node`, by its absolute path) and the runner of
/// that runtime, nothing else. Node is a general program, so it is never accepted with any other script or option, and
/// never as a bare `node` that a `PATH` could resolve to something else: the runner is the one script of a directory the
/// crewmate cannot change (`layout::CAPTURE_DIR`), and what it does as the crewmate is what its browser does, in the
/// crewmate's cgroup and chain.
fn is_capture_runner(argv: &[String], capture: &str) -> bool {
    matches!(argv, [node, script]
        if *node == super::layout::capture_node(capture) && *script == format!("{capture}/runner.mjs"))
}

/// The capture runner gets one variable from hostd, where the browsers are, and exactly that: `NODE_OPTIONS`, `NODE_PATH`,
/// `HTTPS_PROXY` and the like change what `node` loads or where it connects, and the request's env is the caller's text.
fn check_runner_env(s: &SpawnReq, capture: &str) -> Result<(), Refused> {
    if !is_capture_runner(&s.argv, capture) {
        return Ok(());
    }
    // Only the runner of a runtime from before `browser/` asks for it (`capture::old_runtime_env`).
    let browsers = format!("{capture}/browsers");
    for (k, v) in &s.env {
        if k != "PLAYWRIGHT_BROWSERS_PATH" || *v != browsers {
            return Err(Refused::BadEnv(clip(k)));
        }
    }
    Ok(())
}

/// The one line hostd forgets an engine account with (`engine_accounts::remove`, #1266): `rm -rf -- <dir>/home/.atlas-accounts/<id>`,
/// `id` one plain word. It runs as the crewmate, so it can delete nothing the crewmate could not delete itself; the shape is fixed
/// all the same, so the helper never starts `rm` for any other purpose.
fn is_account_forget(argv: &[String], dir: &str) -> bool {
    let [rm, flags, dashes, path] = argv else {
        return false;
    };
    let base = format!("{dir}/home/.atlas-accounts/");
    rm == "rm"
        && flags == "-rf"
        && dashes == "--"
        && path.strip_prefix(&base).is_some_and(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn check_argv(argv: &[String], capture: &str, dir: &str) -> Result<(), Refused> {
    let bin = argv.first().ok_or(Refused::BadArg("empty"))?;
    if !is_engine_binary(bin)
        && !is_capture_runner(argv, capture)
        && !is_gate_run(argv)
        && !is_account_forget(argv, dir)
    {
        return Err(Refused::BadBinary(clip(bin)));
    }
    if argv.len() > MAX_ARGS {
        return Err(Refused::BadArg("too many arguments"));
    }
    for a in argv {
        if a.len() > MAX_ITEM {
            return Err(Refused::BadArg("argument too long"));
        }
        if a.contains('\0') {
            return Err(Refused::BadArg("NUL byte"));
        }
    }
    Ok(())
}

/// The task a spawn or a git call with working directory `cwd` works for: `<dir>/tasks/<task>[/...]`, where `task` is one
/// plain path component. The request's `cwd` was checked to be inside `dir` ([`check_cwd`]).
pub fn task_of_cwd<'a>(dir: &str, cwd: &'a str) -> Option<&'a str> {
    let rest = Path::new(cwd).strip_prefix(dir).ok()?;
    let mut parts = rest.components();
    match (parts.next()?, parts.next()?) {
        (std::path::Component::Normal(t), std::path::Component::Normal(task)) if t == "tasks" => {
            let task = task.to_str()?;
            crate::crew::pane::is_plain_name(task).then_some(task)
        }
        _ => None,
    }
}

/// The engine account (`engine_accounts`, #1266) a spawn of claude runs as: the id in its `CLAUDE_CONFIG_DIR` when that is
/// exactly `<dir>/home/.atlas-accounts/<id>/claude`, where hostd keeps what the crewmate signed that account in with. Anything
/// else (the default sign-in has no such variable; a request cannot name another path) is `None`, so what the helper copies
/// into a task's engine home is only ever below the crewmate's own home.
#[cfg(any(target_os = "linux", test))]
pub fn claude_account<'a>(
    dir: &str,
    env: &'a std::collections::BTreeMap<String, String>,
) -> Option<&'a str> {
    let rest = Path::new(env.get("CLAUDE_CONFIG_DIR")?)
        .strip_prefix(format!("{dir}/home/.atlas-accounts"))
        .ok()?;
    let mut parts = rest.components();
    match (parts.next()?, parts.next()?, parts.next()) {
        (std::path::Component::Normal(id), std::path::Component::Normal(folder), None)
            if folder == "claude" =>
        {
            let id = id.to_str()?;
            (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(id)
        }
        _ => None,
    }
}

/// `cwd` is absolute, has no empty, `.` or `..` segment, and is `dir` or below it. Lexical on
/// purpose: the helper does the `chdir` only after dropping to the crewmate's user, so a symlink
/// inside the crewmate's own tree cannot lead anywhere that user could not already go.
pub(crate) fn check_cwd(cwd: &str, dir: &str) -> Result<(), Refused> {
    let bad = || Refused::BadCwd(clip(cwd));
    // `Path::components` folds `/./` and `//`, so the raw segments are checked as text.
    let segments_ok = cwd.strip_prefix('/').is_some_and(|rest| {
        rest.split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains('\0'))
    });
    if !segments_ok && cwd != "/" {
        return Err(bad());
    }
    Path::new(cwd)
        .starts_with(dir)
        .then_some(())
        .ok_or_else(bad)
}

/// Variable names the child can never set: they change how any binary loads or what it trusts.
pub(crate) fn env_forbidden(k: &str) -> bool {
    k.starts_with("LD_")
        || k.starts_with("DYLD_")
        || matches!(
            k,
            "BASH_ENV" | "ENV" | "IFS" | "PATH" | "HOME" | "USER" | "LOGNAME" | "SHELL"
        )
}

fn check_env(s: &SpawnReq) -> Result<(), Refused> {
    if s.env.len() > MAX_ENV {
        return Err(Refused::BadEnv("too many variables".into()));
    }
    for (k, v) in &s.env {
        let name_ok = !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !name_ok || env_forbidden(k) || v.contains('\0') || v.len() > MAX_ITEM {
            return Err(Refused::BadEnv(clip(k)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::spawn::protocol::Mode;
    use std::collections::BTreeMap;

    const ID: &str = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
    const USER: &str = "atlas-cm-3f2a9c1e5b7d";

    fn spawn() -> SpawnReq {
        SpawnReq {
            user: USER.into(),
            argv: vec!["claude".into(), "-p".into(), "hi; rm -rf /".into()],
            env: BTreeMap::new(),
            cwd: format!("{CM_ROOT}/3f2a9c1e5b7d/work"),
            mode: Mode::Pty,
            cols: 120,
            rows: 40,
            task: None,
        }
    }

    fn refused(f: impl FnOnce(&mut SpawnReq)) -> Refused {
        let mut s = spawn();
        f(&mut s);
        check(&Request::Spawn(s), 100).unwrap_err()
    }

    #[test]
    fn a_well_formed_spawn_is_accepted_and_shell_text_in_argv_is_just_data() {
        assert_eq!(check(&Request::Spawn(spawn()), 100), Ok(()));
    }

    // #1266: the one `rm` the helper starts is hostd forgetting an engine account's folder in the crewmate's own home.
    #[test]
    fn rm_is_started_only_to_forget_an_engine_account_folder_below_the_crewmates_home() {
        let home = format!("{CM_ROOT}/3f2a9c1e5b7d/home/.atlas-accounts");
        let rm = |argv: Vec<String>| {
            let mut s = spawn();
            s.cwd = format!("{CM_ROOT}/3f2a9c1e5b7d/home");
            s.argv = argv;
            check(&Request::Spawn(s), 100)
        };
        let ok = |p: &str| vec!["rm".into(), "-rf".into(), "--".into(), p.to_string()];
        assert_eq!(rm(ok(&format!("{home}/acc-3f2a9c1e5b7d"))), Ok(()));
        for bad in [
            ok(&home),
            ok(&format!("{home}/")),
            ok(&format!("{home}/../.ssh")),
            ok(&format!("{home}/..")),
            ok(&format!("{home}/.")),
            ok(&format!("{home}/acc-1\0")),
            ok(&format!("{home}/acc-1/../../work")),
            ok(&format!("{home}/a/b")),
            ok(&format!("{home}/a b")),
            ok(&format!(
                "{CM_ROOT}/other0000000/home/.atlas-accounts/acc-1"
            )),
            ok(&format!("{CM_ROOT}/3f2a9c1e5b7d/work")),
            ok("/"),
            vec!["rm".into(), "-rf".into(), format!("{home}/acc-1")],
            vec![
                "rm".into(),
                "-r".into(),
                "--".into(),
                format!("{home}/acc-1"),
            ],
            vec![
                "rm".into(),
                "-rf".into(),
                "--".into(),
                format!("{home}/acc-1"),
                "/".into(),
            ],
            vec![
                "/bin/rm".into(),
                "-rf".into(),
                "--".into(),
                format!("{home}/acc-1"),
            ],
        ] {
            assert!(
                matches!(rm(bad.clone()), Err(Refused::BadBinary(_))),
                "{bad:?} was accepted"
            );
        }
    }

    fn git(args: &[&str]) -> GitReq {
        GitReq {
            user: USER.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            cwd: format!("{CM_ROOT}/3f2a9c1e5b7d/work"),
            token: None,
            timeout_secs: 120,
        }
    }

    fn git_refused(f: impl FnOnce(&mut GitReq)) -> Refused {
        let mut g = git(&["status"]);
        f(&mut g);
        check(&Request::Git(g), 100).unwrap_err()
    }

    // `branch` is the one subcommand that changes what the crewmate has, so the helper takes only the shape hostd
    // needs: `-D` of a leftover branch of the crewmate the request runs as. Never a general `git branch`.
    #[test]
    fn a_branch_request_is_only_the_removal_of_this_crewmates_leftover_branch() {
        const ID: &str = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let ask = |args: &[&str]| check(&Request::Git(git(args)), 100);
        for ok in [
            format!("crew/{ID}/leftover-0a1b2c3d"),
            format!("crew/{ID}/leftover-task_1-2"),
        ] {
            assert_eq!(ask(&["branch", "-D", &ok]), Ok(()), "{ok}");
        }
        let mine = format!("crew/{ID}/leftover-x");
        let other = "crew/9f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b/leftover-x";
        let d = |name: &str| ["branch".to_string(), "-D".into(), name.to_string()];
        let refused: Vec<Vec<String>> = vec![
            vec!["branch".into()],
            vec!["branch".into(), "--list".into()],
            vec!["branch".into(), "-m".into(), mine.clone(), "stolen".into()],
            vec!["branch".into(), "-M".into(), mine.clone(), "stolen".into()],
            vec!["branch".into(), "-c".into(), mine.clone(), "copy".into()],
            vec![
                "branch".into(),
                "--set-upstream-to=origin/main".into(),
                mine.clone(),
            ],
            vec!["branch".into(), "-d".into(), mine.clone()],
            vec!["branch".into(), "-D".into()],
            vec!["branch".into(), "-D".into(), mine.clone(), mine.clone()],
            vec!["branch".into(), "-D".into(), "-f".into(), mine.clone()],
            vec!["branch".into(), mine.clone(), "-D".into()],
            d("main").to_vec(),
            d("atlas/x/task-1").to_vec(),
            d(other).to_vec(),
            d("crew/leftover-x").to_vec(),
            d("crew/not-an-id/leftover-x").to_vec(),
            d(&format!("crew/{ID}/leftover-")).to_vec(),
            d(&format!("crew/{ID}/leftover-../x")).to_vec(),
            d(&format!("crew/{ID}/leftover-a/b")).to_vec(),
            d(&format!("crew/{ID}/leftover--x")).to_vec(),
            d(&format!("crew/{ID}/leftover-a..b")).to_vec(),
            d(&format!("crew/{ID}/leftover-a b")).to_vec(),
            d(&format!("crew/{ID}/leftover-x/../../main")).to_vec(),
            d(&format!("crew/{ID}/other-x")).to_vec(),
            d(&format!("refs/heads/crew/{ID}/leftover-x")).to_vec(),
        ];
        for args in refused {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert!(
                matches!(ask(&args), Err(Refused::BadGit(_) | Refused::BadArg(_))),
                "{args:?} was accepted"
            );
        }
    }

    // The task's own branches (`atlas/<id>/task-<task>/<base>`, made for a worktree of its own) are the second thing
    // `branch -D` may remove, again only the crewmate's own: the id is the one the request runs as, the task part and
    // every segment of the base are plain.
    #[test]
    fn a_branch_request_may_also_remove_this_crewmates_task_branch_and_nothing_near_it() {
        const ID: &str = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let ask = |name: &str| check(&Request::Git(git(&["branch", "-D", name])), 100);
        for ok in ["main", "feat/parser", "release/1.5", "feat_x-2/sub/leaf"] {
            let name = format!("atlas/{ID}/task-0a1b_2-c/{ok}");
            assert_eq!(ask(&name), Ok(()), "{name}");
        }
        let other = "9f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let refused = [
            format!("atlas/{other}/task-t1/main"),
            format!("atlas/{ID}/task-t1"),
            format!("atlas/{ID}/task-t1/"),
            format!("atlas/{ID}/task-/main"),
            format!("atlas/{ID}/task--t1/main"),
            format!("atlas/{ID}/task-t1/../main"),
            format!("atlas/{ID}/task-t1/a/../b"),
            format!("atlas/{ID}/task-t1/a..b"),
            format!("atlas/{ID}/task-t1//main"),
            format!("atlas/{ID}/task-t1/-main"),
            format!("atlas/{ID}/task-t1/a/-b"),
            format!("atlas/{ID}/task-t1/.hidden"),
            format!("atlas/{ID}/task-t1/main.lock"),
            format!("atlas/{ID}/task-t1/a b"),
            format!("atlas/{ID}/task-t.1/main"),
            format!("atlas/{ID}/task-a/b/c/../../../../main"),
            format!("atlas/{ID}/main"),
            format!("atlas/{ID}/other-t1/main"),
            "atlas/not-an-id/task-t1/main".to_string(),
            format!("refs/heads/atlas/{ID}/task-t1/main"),
        ];
        for name in &refused {
            assert!(
                matches!(ask(name), Err(Refused::BadGit(_))),
                "{name} was accepted"
            );
        }
        let mine = format!("atlas/{ID}/task-t1/main");
        for args in [
            vec!["branch", "-D", &mine, &mine],
            vec!["branch", "-D", "-f", &mine],
            vec!["branch", "-m", &mine, "x"],
            vec!["branch", "-d", &mine],
            vec!["branch", &mine],
        ] {
            assert!(
                matches!(
                    check(&Request::Git(git(&args)), 100),
                    Err(Refused::BadGit(_))
                ),
                "{args:?} was accepted"
            );
        }
    }

    // A crewmate's helper never removes another crewmate's branch, even in a repository both can reach.
    #[test]
    fn a_branch_removal_of_another_crewmates_leftover_is_refused() {
        let req = Request::Git(git(&[
            "branch",
            "-D",
            "crew/9f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b/leftover-x",
        ]));
        assert_eq!(
            check(&req, 100),
            Err(Refused::BadGit(
                "branch: not a leftover or task branch of this crewmate".into()
            ))
        );
    }

    // #1004: `config` writes what git runs (`core.fsmonitor`, `core.sshCommand`, an include), so the helper takes it in the three
    // forms that cut the clone's config down and no other.
    #[test]
    fn a_config_request_is_only_what_seals_the_clone() {
        for ok in [
            vec!["config", "--local", "--list", "--name-only"],
            vec!["config", "--local", "--unset-all", "core.sshCommand"],
            vec!["config", "--local", "--unset-all", "remote.o.uploadpack"],
            vec!["config", "--local", "core.hooksPath", "/dev/null"],
            vec!["config", "--local", "core.fsmonitor", "false"],
            vec!["config", "--local", "branch.main.remote", "origin"],
            vec![
                "config",
                "--local",
                "branch.release/1.5.merge",
                "refs/heads/release/1.5",
            ],
            vec![
                "config",
                "--local",
                "branch.atlas/x/task-t/feat/x.merge",
                "refs/heads/feat/x",
            ],
        ] {
            assert_eq!(check(&Request::Git(git(&ok)), 100), Ok(()), "{ok:?}");
        }
        for bad in [
            vec!["config"],
            vec!["config", "core.fsmonitor", "/tmp/x"],
            vec!["config", "--local", "core.fsmonitor", "/tmp/x"],
            vec!["config", "--local", "core.hooksPath", "/tmp/hooks"],
            vec!["config", "--local", "alias.x", "!sh"],
            vec!["config", "--global", "--unset-all", "core.x"],
            vec!["config", "--local", "--unset-all", "--file=/etc/x"],
            vec!["config", "--local", "--unset-all", "nodot"],
            vec!["config", "--local", "--list"],
            vec!["config", "--local", "--get", "core.x"],
            vec!["config", "-f", "/x", "--list", "--name-only"],
            vec!["config", "--local", "branch.main.remote", "/tmp/evil"],
            vec!["config", "--local", "branch.main.remote", "evil"],
            vec!["config", "--local", "branch.main.merge", "HEAD"],
            vec!["config", "--local", "branch.main.merge", "refs/heads/../x"],
            vec!["config", "--local", "branch.main.pushremote", "origin"],
            vec!["config", "--local", "branch.main.mergeoptions", "x"],
            vec!["config", "--local", "branch..remote", "origin"],
            vec!["config", "--local", "branch.-x.remote", "origin"],
            vec!["config", "--local", "branch.a b.remote", "origin"],
            vec!["config", "--local", "branch.a\nb.remote", "origin"],
        ] {
            assert!(
                matches!(
                    check(&Request::Git(git(&bad)), 100),
                    Err(Refused::BadGit(_))
                ),
                "{bad:?}"
            );
        }
    }

    // #1004 (N2): what a task left is kept with three commands, the first two in the task's sandbox. Nothing else of them is taken:
    // no `-d`, no `--stdin`, no signer, no other ref than a leftover branch of the crewmate the request runs as.
    #[test]
    fn the_commands_that_keep_a_leftover_take_only_their_own_shapes() {
        let t = "0123456789abcdef0123456789abcdef01234567";
        let p = "89abcdef0123456789abcdef0123456789abcdef";
        let mine = format!("refs/heads/crew/{ID}/leftover-t_1-2");
        let ask = |args: &[&str]| check(&Request::Git(git(args)), 100);
        for ok in [
            vec!["write-tree"],
            vec!["commit-tree", t, "-m", "m"],
            vec!["commit-tree", t, "-p", p, "-m", "m"],
            vec!["update-ref", mine.as_str(), t],
            vec![
                "update-ref",
                "--no-deref",
                "-d",
                "refs/remotes/atlas-task/t1/feature/x.y",
            ],
        ] {
            assert_eq!(ask(&ok), Ok(()), "{ok:?}");
        }
        let other = format!(
            "refs/heads/crew/{}/leftover-x",
            "0f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b"
        );
        for bad in [
            vec!["write-tree", "--missing-ok"],
            vec!["commit-tree", t, "-S", "-m", "m"],
            vec!["commit-tree", t, "-F", "/x"],
            vec!["commit-tree", "HEAD^{tree}", "-m", "m"],
            vec!["commit-tree", t, "-p", "HEAD", "-m", "m"],
            vec!["commit-tree", t],
            // Without `--no-deref` the delete follows a symbolic ref.
            vec!["update-ref", "-d", "refs/remotes/atlas-task/t1/feature/x.y"],
            vec!["update-ref", "--no-deref", "-d", mine.as_str()],
            vec!["update-ref", "--no-deref", "-d", "refs/heads/main"],
            vec!["update-ref", "--no-deref", "-d", "refs/remotes/origin/main"],
            vec![
                "update-ref",
                "--no-deref",
                "-d",
                "refs/remotes/atlas-task/t/../../origin/main",
            ],
            vec![
                "update-ref",
                "--no-deref",
                "-d",
                "refs/remotes/atlas-task/t",
            ],
            vec!["update-ref", "--stdin"],
            vec!["update-ref", "HEAD", t],
            vec!["update-ref", "refs/heads/main", t],
            vec!["update-ref", "refs/heads/crew/x/../../main", t],
            vec!["update-ref", other.as_str(), t],
            vec!["update-ref", mine.as_str(), "HEAD"],
            vec!["update-ref", mine.as_str(), t, t],
        ] {
            assert!(
                matches!(ask(&bad), Err(Refused::BadGit(_))),
                "{bad:?}: {:?}",
                ask(&bad)
            );
        }
    }

    // The helper runs git as a crewmate for hostd, so what it accepts is the whole attack surface: a listed
    // subcommand first (never an option such as `-c` or `--exec-path`), data-only arguments, the crewmate's
    // own directory, a plain token, a bounded time.
    #[test]
    fn a_git_request_needs_an_allowed_subcommand_first_the_crewmates_directory_and_sane_limits() {
        // `branch`, `config` and the leftover commands are checked by their exact shapes
        // (`a_branch_request_is_only_the_removal_of_this_crewmates_leftover_branch`, `a_config_request_is_only_what_seals_the_clone`,
        // `the_commands_that_keep_a_leftover_take_only_their_own_shapes`).
        for sub in GIT_SUBCOMMANDS.into_iter().filter(|s| {
            !matches!(
                *s,
                "branch" | "config" | "write-tree" | "commit-tree" | "update-ref"
            )
        }) {
            assert_eq!(
                check(&Request::Git(git(&[sub, "--quiet"])), 100),
                Ok(()),
                "{sub}"
            );
        }
        for bad in [
            "config",
            "-c",
            "--exec-path=/x",
            "push",
            "reset",
            "gc",
            "hook",
            "daemon",
            "",
            "status;id",
            "STATUS",
        ] {
            assert!(
                matches!(git_refused(|g| g.args[0] = bad.into()), Refused::BadGit(_)),
                "{bad:?}"
            );
        }
        assert_eq!(git_refused(|g| g.args.clear()), Refused::BadArg("empty"));
        assert_eq!(
            git_refused(|g| g.args.push("a\0b".into())),
            Refused::BadArg("NUL byte")
        );
        assert!(matches!(
            git_refused(|g| g.user = "root".into()),
            Refused::BadUser(_)
        ));
        for cwd in [
            "/tmp",
            "/var/lib/atlas-cm",
            "/var/lib/atlas-cm/aaaaaaaaaaaa/work",
            "/var/lib/atlas-cm/3f2a9c1e5b7d/../aaaaaaaaaaaa",
            "work",
        ] {
            assert!(
                matches!(git_refused(|g| g.cwd = cwd.into()), Refused::BadCwd(_)),
                "{cwd}"
            );
        }
        for tok in ["", "a b", "a\nb", &"x".repeat(2000)] {
            assert_eq!(
                git_refused(|g| g.token = Some(tok.into())),
                Refused::BadArg("token")
            );
        }
        for secs in [0, MAX_GIT_SECS + 1] {
            assert_eq!(
                git_refused(|g| g.timeout_secs = secs),
                Refused::BadArg("timeout")
            );
        }
        let mut ok = git(&["fetch"]);
        ok.token = Some("gho_abc123".into());
        ok.timeout_secs = MAX_GIT_SECS;
        assert_eq!(check(&Request::Git(ok), 100), Ok(()));
    }

    #[test]
    fn the_user_of_a_crewmate_is_its_prefix_and_twelve_id_digits() {
        assert_eq!(user_for(ID).as_deref(), Some(USER));
        for bad in [
            "",
            "3f2a9c1e",
            "3F2A9C1E-5B7D-4E8F-9A0B-1C2D3E4F5A6B",
            "../../etc/passwd",
            &format!("{ID}x"),
        ] {
            assert_eq!(user_for(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_provisioned_shaped_user_is_accepted() {
        for bad in [
            "root",
            "atlas-crew",
            "atlas-cm-",
            "atlas-cm-3f2a9c1e5b7",
            "atlas-cm-3f2a9c1e5b7dd",
            "atlas-cm-3F2A9C1E5B7D",
            "atlas-cm-3f2a9c1e5b7/",
            "atlas-cm-../..",
            "x-atlas-cm-3f2a9c1e5b7d",
            "atlas-cm-3f2a9c1e5b7d\0",
        ] {
            assert!(
                matches!(refused(|s| s.user = bad.into()), Refused::BadUser(_)),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_the_built_in_agents_binaries_by_bare_name_may_run() {
        assert!(atlas_core::agents::all().len() >= 4);
        for ok in atlas_core::agents::all().iter().map(|a| a.bin.as_str()) {
            let mut s = spawn();
            s.argv = vec![ok.into()];
            assert_eq!(check(&Request::Spawn(s), 1), Ok(()));
        }
        for bad in [
            "sh",
            "bash",
            "/bin/sh",
            "/usr/bin/claude",
            "./claude",
            "claude ",
            "Claude",
            "env",
            "sudo",
            "su",
            "",
        ] {
            assert!(
                matches!(refused(|s| s.argv[0] = bad.into()), Refused::BadBinary(_)),
                "{bad:?}"
            );
        }
        assert_eq!(refused(|s| s.argv.clear()), Refused::BadArg("empty"));
    }

    // #693: the one program besides an engine the helper starts is the capture runner, as exactly
    // `<runtime>/node/bin/node <runtime>/runner.mjs`: node alone is a general program, so no other script, no extra argument,
    // no option and no other `node` (a bare name a `PATH` resolves, the distro's, Bun's shim) reaches it.
    #[test]
    fn node_runs_the_capture_runner_and_nothing_else() {
        let ask = |argv: &[&str]| {
            let mut s = spawn();
            s.argv = argv.iter().map(|a| a.to_string()).collect();
            check(&Request::Spawn(s), 100)
        };
        use crate::crew::spawn::layout::{CAPTURE_DIR, capture_node};
        let runner = format!("{CAPTURE_DIR}/runner.mjs");
        let node = capture_node(CAPTURE_DIR);
        assert_eq!(node, "/usr/local/lib/atlas-crew/capture/node/bin/node");
        assert_eq!(ask(&[&node, &runner]), Ok(()));
        for bad in [
            vec![node.as_str()],
            vec![&node, "-e", "process.exit(0)"],
            vec![&node, "/tmp/x.mjs"],
            vec![&node, "runner.mjs"],
            vec![&node, "/usr/local/lib/atlas-crew/capture/../runner.mjs"],
            vec![&node, &runner, "--inspect"],
            vec![&node, "--eval", "1", &runner],
            // Not the runtime's own Node: a bare name, the distro's, Bun's shim, another directory's.
            vec!["node", &runner],
            vec!["/usr/bin/node", &runner],
            vec!["/root/.bun/bin/node", &runner],
            vec![
                "/usr/local/lib/atlas-crew/capture/node/bin/../../../x/node",
                &runner,
            ],
            vec!["nodejs", &runner],
        ] {
            assert!(
                matches!(ask(&bad), Err(Refused::BadBinary(_))),
                "{bad:?}: {:?}",
                ask(&bad)
            );
        }
        // Another runtime directory is another server's: a helper configured for one accepts only that one.
        let mut s = spawn();
        s.argv = vec![
            "/srv/capture/node/bin/node".into(),
            "/srv/capture/runner.mjs".into(),
        ];
        assert_eq!(check_spawn_in(CM_ROOT, "/srv/capture", &s), Ok(()));
        assert!(check_spawn_in(CM_ROOT, "/usr/local/lib/atlas-crew/capture", &s).is_err());
    }

    // #967: the `gate` tool runs `atlas run --heavy -- sh -c <gate>` as the crewmate. The helper starts the server's own
    // `atlas` for that form and no other: not another subcommand, not another flag, not another path.
    #[test]
    fn the_gates_command_line_is_accepted_and_no_other_atlas_is() {
        use crate::crew::devenv::gate::command_line;
        use crate::crew::spawn::layout::ATLAS_BIN;
        let ask = |argv: &[&str]| {
            let mut s = spawn();
            s.argv = argv.iter().map(|a| a.to_string()).collect();
            check(&Request::Spawn(s), 100)
        };
        // The very line hostd builds, with the program it resolves for itself on a server.
        let (_, args) = command_line("bun run check && echo 'a b'", "crew x t1");
        let mut gate = vec![ATLAS_BIN.to_string()];
        gate.extend(args);
        let gate: Vec<&str> = gate.iter().map(String::as_str).collect();
        assert_eq!(ask(&gate), Ok(()), "{gate:?}");
        let with = |i: usize, v: &'static str| {
            let mut a = gate.clone();
            a[i] = v;
            a
        };
        let mut shorter = gate.clone();
        shorter.truncate(gate.len() - 1);
        let mut longer = gate.clone();
        longer.push("extra");
        for bad in [
            // Another path, even one named atlas.
            with(0, "atlas"),
            with(0, "/tmp/atlas"),
            with(0, "/usr/local/bin/atlas"),
            with(0, "/usr/local/lib/atlas-crew/atlas.new"),
            with(0, "/usr/local/lib/atlas-crew/../atlas-crew/atlas"),
            // Another subcommand, another option, another program after `--`, another shape.
            with(1, "down"),
            with(1, "dev"),
            with(2, "--cache"),
            with(3, "--dir"),
            with(4, "--cache"),
            with(4, "-x"),
            with(5, "--cache"),
            with(6, "bash"),
            with(6, "rm"),
            with(7, "-lc"),
            shorter,
            longer,
            vec![ATLAS_BIN],
            vec![ATLAS_BIN, "down", "--dir", "/"],
            vec![ATLAS_BIN, "run", "--heavy", "--", "sh", "-c", "id"],
            vec![ATLAS_BIN, "run", "--", "sh", "-c", "id"],
        ] {
            assert!(
                matches!(ask(&bad), Err(Refused::BadBinary(_))),
                "{bad:?}: {:?}",
                ask(&bad)
            );
        }
    }

    // F5: the runner may have PLAYWRIGHT_BROWSERS_PATH, equal to <capture>/browsers, and no other variable; an engine keeps
    // the env it had.
    #[test]
    fn the_capture_runner_gets_no_environment_but_the_browsers_path() {
        let capture = crate::crew::spawn::layout::CAPTURE_DIR;
        let runner = |env: &[(&str, &str)]| {
            let mut s = spawn();
            s.argv = vec![
                crate::crew::spawn::layout::capture_node(capture),
                format!("{capture}/runner.mjs"),
            ];
            s.env = env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            check(&Request::Spawn(s), 100)
        };
        let browsers = format!("{capture}/browsers");
        assert_eq!(runner(&[]), Ok(()));
        assert_eq!(runner(&[("PLAYWRIGHT_BROWSERS_PATH", &browsers)]), Ok(()));
        for bad in [
            vec![("NODE_OPTIONS", "--require /tmp/x.js")],
            vec![("NODE_PATH", "/tmp")],
            vec![("HTTPS_PROXY", "http://evil")],
            vec![("PLAYWRIGHT_BROWSERS_PATH", "/tmp/browsers")],
            vec![
                ("PLAYWRIGHT_BROWSERS_PATH", browsers.as_str()),
                ("NODE_OPTIONS", "x"),
            ],
            vec![("PLAYWRIGHT_BROWSERS_PATH", "0")],
        ] {
            assert!(
                matches!(runner(&bad), Err(Refused::BadEnv(_))),
                "{bad:?}: {:?}",
                runner(&bad)
            );
        }
        // An engine is not the runner: its env (the crewmate's secrets, hostd's ATLAS_*) is checked as it always was.
        let mut s = spawn();
        s.env.insert("NODE_OPTIONS".into(), "x".into());
        assert_eq!(check(&Request::Spawn(s), 100), Ok(()));
    }

    #[test]
    fn argv_limits_and_nul_bytes_are_refused() {
        assert_eq!(
            refused(|s| s.argv.extend((0..MAX_ARGS).map(|i| i.to_string()))),
            Refused::BadArg("too many arguments")
        );
        assert_eq!(
            refused(|s| s.argv.push("x".repeat(MAX_ITEM + 1))),
            Refused::BadArg("argument too long")
        );
        assert_eq!(
            refused(|s| s.argv.push("a\0b".into())),
            Refused::BadArg("NUL byte")
        );
    }

    #[test]
    fn cwd_must_be_inside_this_crewmates_directory() {
        let ok = |p: &str| {
            let mut s = spawn();
            s.cwd = p.into();
            check(&Request::Spawn(s), 1)
        };
        assert_eq!(ok("/var/lib/atlas-cm/3f2a9c1e5b7d"), Ok(()));
        assert_eq!(ok("/var/lib/atlas-cm/3f2a9c1e5b7d/home/.claude"), Ok(()));
        for bad in [
            "/",
            "/tmp",
            "/var/lib/atlas-cm",
            "/var/lib/atlas-cm/",
            "/var/lib/atlas-cm/aaaaaaaaaaaa/work", // another crewmate
            "/var/lib/atlas-cm/3f2a9c1e5b7d/../aaaaaaaaaaaa", // traversal out
            "/var/lib/atlas-cm/3f2a9c1e5b7d/work/../../..",
            "/var/lib/atlas-cm/3f2a9c1e5b7dd/work", // prefix of the name, not the dir
            "/var/lib/atlas-cm/3f2a9c1e5b7d/./work",
            "/var/lib/atlas-cm/3f2a9c1e5b7d//work",
            "/var/lib/atlas-cm/3f2a9c1e5b7d/work/",
            "var/lib/atlas-cm/3f2a9c1e5b7d/work", // relative
            "work",
            "",
            "/var/lib/atlas-cm/3f2a9c1e5b7d/work\0/x",
            "/var/lib/atlas-crew/crew/x",
        ] {
            assert!(matches!(ok(bad), Err(Refused::BadCwd(_))), "{bad:?}");
        }
    }

    #[test]
    fn environment_that_changes_how_a_binary_loads_or_who_it_is_is_refused() {
        for k in [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "DYLD_INSERT_LIBRARIES",
            "BASH_ENV",
            "ENV",
            "IFS",
            "PATH",
            "HOME",
            "USER",
            "LOGNAME",
            "SHELL",
            "",
            "1A",
            "A=B",
            "A B",
            "ÄÖ",
            "A-B",
        ] {
            assert!(
                matches!(
                    refused(|s| {
                        s.env.insert(k.into(), "v".into());
                    }),
                    Refused::BadEnv(_)
                ),
                "{k:?}"
            );
        }
        assert!(matches!(
            refused(|s| {
                s.env.insert("OK".into(), "a\0b".into());
            }),
            Refused::BadEnv(_)
        ));
        assert!(matches!(
            refused(|s| {
                s.env.insert("OK".into(), "x".repeat(MAX_ITEM + 1));
            }),
            Refused::BadEnv(_)
        ));
        assert!(matches!(
            refused(|s| s
                .env
                .extend((0..=MAX_ENV).map(|i| (format!("K{i}"), "v".into())))),
            Refused::BadEnv(_)
        ));
        // Ordinary agent environment, secrets included, passes.
        let mut s = spawn();
        s.env.extend([
            ("ANTHROPIC_API_KEY".into(), "sk-ant".into()),
            ("ATLAS_CREW".into(), "1".into()),
            ("_X".into(), "".into()),
        ]);
        assert_eq!(check(&Request::Spawn(s), 1), Ok(()));
    }

    #[test]
    fn terminal_size_is_bounded() {
        for (c, r) in [(0, 40), (120, 0), (MAX_DIM + 1, 40), (120, MAX_DIM + 1)] {
            assert_eq!(
                refused(|s| {
                    s.cols = c;
                    s.rows = r;
                }),
                Refused::BadSize
            );
        }
    }

    #[test]
    fn oversized_messages_are_refused_before_anything_else() {
        assert_eq!(
            check(&Request::Spawn(spawn()), MAX_MESSAGE + 1),
            Err(Refused::TooLarge)
        );
        assert_eq!(check(&Request::Spawn(spawn()), MAX_MESSAGE), Ok(()));
    }

    #[test]
    fn only_the_listed_signals_pass() {
        for sig in SIGNALS {
            assert_eq!(check(&Request::Signal { session: 1, sig }, 1), Ok(()));
        }
        for sig in [0, 3, 6, 11, 17, 19, 31, 64, -1, i32::MAX] {
            assert_eq!(
                check(&Request::Signal { session: 1, sig }, 1),
                Err(Refused::BadSignal(sig))
            );
        }
    }

    // #1004 (N4): `EndTask` kills a cgroup as root, named by the crewmate's user and a plain task name.
    #[test]
    fn end_task_accepts_only_a_crewmate_user_and_a_plain_task_name() {
        let end = |user: &str, task: &str| {
            check(
                &Request::EndTask {
                    user: user.into(),
                    task: task.into(),
                },
                1,
            )
        };
        assert_eq!(end(USER, "task-1_a"), Ok(()));
        for bad in ["root", "atlas-cm-", ""] {
            assert!(matches!(end(bad, "t"), Err(Refused::BadUser(_))), "{bad:?}");
        }
        for bad in ["", "../x", "a/b", ".", "..", "a\0b"] {
            assert_eq!(end(USER, bad), Err(Refused::BadArg("task")), "{bad:?}");
        }
    }

    // Reap kills every process of a user as root: the one request where a wrong name is not a
    // failed spawn but a killed system service. Only the exact crewmate shape reaches it.
    #[test]
    fn reap_accepts_only_a_crewmate_user() {
        assert_eq!(check(&Request::Reap { user: USER.into() }, 1), Ok(()));
        for bad in [
            "root",
            "atlas-crew",
            "atlas-cm-",
            "atlas-cm-3f2a9c1e5b7d ",
            "atlas-cm-*",
            "-1",
            "",
            "atlas-cm-3F2A9C1E5B7D",
        ] {
            assert!(
                matches!(
                    check(&Request::Reap { user: bad.into() }, 1),
                    Err(Refused::BadUser(_))
                ),
                "{bad:?}"
            );
        }
        assert_eq!(
            check(&Request::Reap { user: USER.into() }, MAX_MESSAGE + 1),
            Err(Refused::TooLarge)
        );
    }

    // #951 with #980: a hook connection is between loopback addresses, or between a crewmate in a network namespace of its
    // own (`198.18.0.0/15`) and the host end of its pair; nothing else is looked up.
    #[test]
    fn a_peer_lookup_is_for_loopback_and_the_crewmate_network_only() {
        let q = |p: &str, l: &str| Request::PeerTask {
            user: USER.into(),
            peer: p.parse().unwrap(),
            local: l.parse().unwrap(),
        };
        for (p, l) in [
            ("127.0.0.1:50000", "127.0.0.1:47631"),
            ("198.18.4.2:50000", "198.18.4.1:47631"),
            ("198.19.255.2:50000", "198.19.255.1:47631"),
        ] {
            assert_eq!(check(&q(p, l), 1), Ok(()), "{p} {l}");
        }
        for (p, l) in [
            ("198.20.0.2:5", "198.18.0.1:47631"),
            ("198.17.0.2:5", "198.18.0.1:47631"),
            ("10.0.0.2:5", "198.18.0.1:47631"),
            ("198.18.0.2:5", "8.8.8.8:47631"),
            ("[::1]:5", "127.0.0.1:47631"),
        ] {
            assert_eq!(check(&q(p, l), 1), Err(Refused::BadPeer), "{p} {l}");
        }
    }

    #[test]
    fn long_hostile_input_is_clipped_in_the_reason() {
        let r = refused(|s| s.user = "x".repeat(10_000));
        assert!(r.to_string().len() < 200, "{r}");
    }
}
