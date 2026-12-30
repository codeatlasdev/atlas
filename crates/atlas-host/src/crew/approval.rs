//! hostd decides every tool call of a crewmate whose agent can ask (claude, omp) (#642).
//!
//! The agent is always launched in ask mode, explicitly, and never with its bypass flags (`engine::claude`,
//! `engine::omp`, `triggers::yolo_for`), so each call that needs a decision reaches hostd: claude through its
//! permission-prompt tool (`mcp__atlas__approve`), omp through the approval extension, a terminal agent through its
//! hook. All of them end in [`decide`], in this order:
//!
//! 1. the **rails** no mode removes: protected paths (`.git` internals, agent config, shell rc files, `.env*`,
//!    key files) and tasks started by a stranger's text (`Task::no_auto`: GitHub, webhooks without `allow_auto`);
//! 2. the **policy** ([`policy`], #681): `deny`, then `hold`, then `allow` rules from hostd's shipped defaults and
//!    its policy files; the most restrictive matching rule wins, in every mode ([`classify_under`]);
//! 3. the crewmate's **current** mode: `edits` lets file edits inside its work tree run, `bypass` lets everything run;
//! 4. the task's **grants** (`agent_approve` with `scope: task`): the same kind of call, for that task only, for
//!    the grant's time to live ([`approval_records::TTL_DEFAULT_MIN`] minutes, `grant_ttl_minutes` in the crew's
//!    policy file);
//! 5. otherwise the call is held for a person ([`AgentHub::open`]), who may allow once, allow for the task, or deny,
//!    with a comment the agent gets. Nobody answering in [`CREWMATE_DECISION_WAIT`] is a deny, and the owner is told.
//!
//! A held call is bound to the exact action: its `action_hash` ([`approval_records`]) travels in the `agent_approval`
//! event, an `agent_approve` that carries another hash is refused with `crew.approval.stale` ([`stale`]), and the
//! wait is recorded in the crewmate's `approvals.jsonl` (asked, then decided or expired, with who decided).
//!
//! Every decision is one `approval_decision` audit entry, whoever or whatever made it; one a policy rule decided
//! or held names it (`rule`; `source: "policy"` when the rule decided alone). A waiting call is
//! decided again the moment the mode, the crew's settings or the task's grants change ([`State::changed`]).
//!
//! What the agent is told (the AX): a short fragment states the mode, what runs without asking, the rails and
//! "if denied, find a safer path or ask" ([`fragment`]). It goes with the first prompt of a turn and again when the
//! mode changed since the agent was last told: with the prompt of the next turn (claude, terminal agents) and, for
//! omp, at once, as a steering message the approval extension injects with the next decision. A deny always carries
//! its reason and the person's comment; an allow's comment reaches omp as a steering message and claude with its
//! next turn (the permission-prompt tool has no channel for it).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

mod tally;

use super::actor::Actor;
use super::approval_records;
use super::policy::{self, Effect, Hit, Who};
use super::store::{Crewmate, Mode, ProjectRef, Task, now_s};
use super::{events, pane, project};
use crate::agents::hook_server::CREWMATE_DECISION_WAIT;
use crate::agents::{Answer, ApproveScope};
use crate::engine_events::RunEvent;
use crate::protocol::{
    APPROVAL_BYPASS_DISABLED, APPROVAL_FORBIDDEN, APPROVAL_FULL_DISABLED, APPROVAL_INPUT_UNSEEN,
    APPROVAL_STALE, APPROVAL_UNSUPPORTED_ENGINE, Failure,
};
use crate::server::Hub;
use atlas_core::progress::Coded;

/// The longest comment that reaches the agent (characters): it is text a person typed into its context.
pub(crate) const MAX_COMMENT: usize = 2000;

// ── the call ─────────────────────────────────────────────────────────────────

/// One tool call, as the agent reported it.
pub(crate) struct Call<'a> {
    pub tool: &'a str,
    pub input: &'a Value,
    /// The crewmate's work tree; `None` when it is not known (nothing then counts as inside it).
    pub work_dir: Option<&'a Path>,
    /// The task came from text strangers can write and its trigger did not opt in (`Task::no_auto`).
    pub no_auto: bool,
}

/// What the rails, the policy, the mode and the grants make of a call, before any person is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Auto {
    /// Runs without asking; the source is `mode` or `grant`.
    Allow(&'static str),
    /// A person decides; the rail that forced the question, when one did.
    Hold(Option<&'static str>),
    /// A policy rule decided: its effect says how (`allow` runs, `hold` asks a person, `deny` ends the call).
    Rule(Hit),
    /// Full bypass let the call run where another mode would have asked a person: the rail and the rule (a `hold`, or
    /// an `allow`) that stood in front of it, for the audit (`crew::full_bypass`).
    Full {
        rail: Option<&'static str>,
        rule: Option<Hit>,
    },
    /// The agent asked a question of its own (`ask`, `AskUserQuestion`) and nobody answers in Full bypass: the call ends at
    /// once and the agent is told so (`full_bypass::ASK_ANSWER`).
    FullAnswered,
}

/// [`classify`] with the policy in front of the mode: the rails, then the rule `policy` finds (deny, hold, allow:
/// see [`policy`]), then the mode, the grants and a person. `policy` runs only when no rail already holds the call.
pub(crate) fn classify_under(
    policy: impl FnOnce() -> Option<Hit>,
    mode: Mode,
    call: &Call,
    granted: impl Fn(&str) -> bool,
) -> Auto {
    if mode == Mode::Full {
        let mut policy = Some(policy);
        return super::full_bypass::classify(&mut || policy.take().and_then(|p| p()), call);
    }
    // A secret read (`crew::secrets`) has no mode and no grant: a rule decides, else it runs, except for a task that read
    // untrusted content, which waits for the owner. A rule is read before the taint so an `allow` can lift it.
    if call.tool == super::secrets::TOOL {
        return match policy() {
            Some(hit) => Auto::Rule(hit),
            None if call.no_auto => Auto::Hold(Some("no_auto")),
            None => Auto::Allow("secret"),
        };
    }
    if let Some(rail) = rail(call) {
        // A deny is not a question: a rule that denies the call ends it before a person is asked about the rail, so a card
        // is never the way past an owner's deny (#920).
        return match policy() {
            Some(hit) if hit.effect == Effect::Deny => Auto::Rule(hit),
            _ => Auto::Hold(Some(rail)),
        };
    }
    match policy() {
        Some(hit) => Auto::Rule(hit),
        None => classify(mode, call, granted),
    }
}

/// The rails, then the mode, then the grants (`granted` says whether the task holds a grant for a key). The policy
/// goes between the rails and the mode: [`classify_under`].
pub(crate) fn classify(mode: Mode, call: &Call, granted: impl Fn(&str) -> bool) -> Auto {
    if mode == Mode::Full {
        return super::full_bypass::classify(&mut || None, call);
    }
    if let Some(rail) = rail(call) {
        return Auto::Hold(Some(rail));
    }
    match mode {
        Mode::Bypass => return Auto::Allow("mode"),
        Mode::Edits if is_tree_edit(call) => return Auto::Allow("mode"),
        _ => {}
    }
    if granted(&grant_key(call)) {
        return Auto::Allow("grant");
    }
    Auto::Hold(None)
}

/// The rail a call is under, if any: `no_auto` (a task a stranger's text started), and `protected_path`, a call that
/// writes or may write a protected path (`rails::writes_protected`: a read, or text that only mentions one, is not).
/// No mode but Full bypass removes one.
pub(crate) fn rail(call: &Call) -> Option<&'static str> {
    if call.no_auto {
        return Some("no_auto");
    }
    let hit = if is_edit_tool(call.tool) {
        paths_of(call.input)
            .iter()
            .any(|p| protected(p, call.work_dir))
    } else {
        super::rails::writes_protected(call)
    };
    hit.then_some("protected_path")
}

/// Whether a call destroys data the way a person must see before it runs (#648): a spoken "allow" never approves
/// one, only a tap does. Word-based like [`rail`]: every command of every string of the input is read (split where
/// a shell chains them), so `ls && rm -rf build` counts and `git status` does not. An edit tool names files, it
/// does not run commands, so what it writes is never read as one.
///
/// `rm -r`/`-rf`, `git push --force`/`-f`/`--force-with-lease` (or a `+ref`), `git reset --hard`, `git clean -f`,
/// `git branch -D`, `DROP TABLE|DATABASE`, `TRUNCATE`, `mkfs`, `dd of=`, `chmod -R 777`, a redirect into `/dev/sd*`
/// (and its NVMe, IDE and virtio kin). Over-matching only asks for a tap, which is the safe side.
pub(crate) fn destructive(call: &Call) -> bool {
    if is_edit_tool(call.tool) {
        return false;
    }
    let mut hit = false;
    commands_of(call.input, &mut |s| {
        hit = hit || destructive_line(s, call.work_dir)
    });
    hit
}

/// [`destructive`] for one string that may chain commands (a shell line, a `package.json` script body). `work` is the
/// crewmate's work tree: an `rm -r` whose every target lies inside it (or in a temporary directory) is the agent cleaning
/// up after itself, not data loss (#1296). A line that changes directory first (`cd`, `pushd`) has no such target: a
/// relative path is no longer the tree's.
pub(crate) fn destructive_line(s: &str, work: Option<&Path>) -> bool {
    let cmds: Vec<&str> = s.split(['\n', ';', '|', '&', '(', ')', '`']).collect();
    let moves = cmds
        .iter()
        .any(|c| matches!(first_word(c), Some("cd" | "pushd")));
    let work = work.filter(|_| !moves);
    cmds.into_iter().any(|c| destructive_command(c, work))
}

/// The program word of one command of a chain.
fn first_word(cmd: &str) -> Option<&str> {
    words(skip_assignments(cmd)).next()
}

/// Every string in `v` that could be a command line: each string, and a list of strings joined as an argv
/// (`["rm", "-rf", "x"]` is one command).
pub(crate) fn commands_of(v: &Value, f: &mut dyn FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => {
            let argv: Option<Vec<&str>> = a.iter().map(Value::as_str).collect();
            if let Some(argv) = argv {
                f(&argv.join(" "));
            }
            a.iter().for_each(|x| commands_of(x, f));
        }
        Value::Object(o) => o.values().for_each(|x| commands_of(x, f)),
        _ => {}
    }
}

/// `cmd` without the `NAME=value` words that start it (`FOO=1 rm -rf x` runs rm).
fn skip_assignments(cmd: &str) -> &str {
    let mut rest = cmd.trim_start();
    while let Some((first, tail)) = rest.split_once(char::is_whitespace) {
        let is_assignment = first.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        if !is_assignment {
            break;
        }
        rest = tail.trim_start();
    }
    rest
}

/// The programs that run another program given as their arguments. [`destructive_command`] reads through them, and
/// so does the policy's command reader (`policy::command`), which is why the list is shared.
pub(crate) const WRAPPERS: [&str; 19] = [
    "sudo", "doas", "env", "nohup", "time", "nice", "xargs", "exec", "command", "builtin",
    "ionice", "timeout", "sh", "bash", "zsh", "dash", "eval", "-exec", "-execdir",
];

/// One command of a chain: [`destructive`] for the words between two separators.
pub(crate) fn destructive_command(cmd: &str, work: Option<&Path>) -> bool {
    const DEVICES: [&str; 4] = ["/dev/sd", "/dev/nvme", "/dev/hd", "/dev/vd"];
    if cmd
        .split('>')
        .skip(1)
        .any(|after| DEVICES.iter().any(|d| after.trim_start().starts_with(d)))
    {
        return true;
    }
    let cmd = skip_assignments(cmd);
    let toks: Vec<&str> = words(cmd).collect();
    // The program names, whatever folder they are run from, in any case.
    let names: Vec<String> = toks
        .iter()
        .map(|t| t.rsplit('/').next().unwrap_or(t).to_ascii_lowercase())
        .collect();
    // `n` is what runs: the first word, or behind wrappers (`sudo`, `sh -c`, `xargs`, `find -exec`) and their
    // options. `grep -rn rm src` names rm; it does not run it.
    let runs = |n: &str| {
        names.iter().enumerate().any(|(i, t)| {
            t == n
                && (i > 0 && matches!(names[i - 1].as_str(), "-exec" | "-execdir")
                    || toks[..i].iter().zip(&names).all(|(raw, w)| {
                        WRAPPERS.contains(&w.as_str())
                            || raw.starts_with('-')
                            || raw.chars().all(|c| c.is_ascii_digit())
                    }))
        })
    };
    let has = |n: &str| names.iter().any(|t| t == n);
    let flags = || toks.iter().filter(|t| t.starts_with('-') && t.len() > 1);
    // `-rf`, `-fr`, `-R`: a short flag cluster that holds the letter (case matters: `-D` is not `-d`).
    let short = |c: char| flags().any(|t| !t.starts_with("--") && t[1..].contains(c));
    let long = |name: &str| flags().any(|t| t.starts_with(name));
    if runs("rm")
        && (short('r') || short('R') || long("--recursive"))
        && !rm_stays_home(&toks, work)
    {
        return true;
    }
    if runs("git") {
        let forced = short('f') || long("--force");
        let pushed_ref = toks.iter().any(|t| t.starts_with('+') && t.len() > 1);
        if (has("push") && (forced || pushed_ref))
            || (has("reset") && toks.contains(&"--hard"))
            || (has("clean") && forced)
            || (has("branch") && (short('D') || ((short('d') || long("--delete")) && forced)))
        {
            return true;
        }
    }
    if names
        .windows(2)
        .any(|w| w[0] == "drop" && (w[1] == "table" || w[1] == "database"))
    {
        return true;
    }
    if runs("truncate") || names.iter().any(|n| n.starts_with("mkfs") && runs(n)) {
        return true;
    }
    if runs("dd") && has("of") {
        return true;
    }
    runs("chmod")
        && (short('R') || long("--recursive"))
        && toks.iter().any(|t| t.trim_start_matches('0') == "777")
}

/// Whether every target of the `rm` in `toks` is inside the work tree (never the tree itself) or a temporary directory:
/// literal paths only. A variable, `~`, a command substitution, a path that leaves the tree, a glob that reaches the
/// root of a temporary directory and a command with no target (`xargs rm -r`) are not.
fn rm_stays_home(toks: &[&str], work: Option<&Path>) -> bool {
    let Some(at) = toks.iter().position(|t| {
        t.rsplit('/')
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("rm"))
    }) else {
        return false;
    };
    let mut targets = vec![];
    let mut options = true;
    for t in &toks[at + 1..] {
        if options && *t == "--" {
            options = false;
        } else if !(options && t.starts_with('-')) {
            targets.push(*t);
        }
    }
    !targets.is_empty() && targets.iter().all(|t| path_stays_home(t, work))
}

fn path_stays_home(t: &str, work: Option<&Path>) -> bool {
    if t.contains(['$', '`', '~']) && !t.starts_with("$TMPDIR/") && !t.starts_with("${TMPDIR}/") {
        return false;
    }
    let glob = t.find(['*', '?', '[', '{']);
    // What is named before the first glob character: the directory it reaches into.
    let stem = glob.map_or(t, |g| &t[..g]);
    if let Some(rest) = t
        .strip_prefix("$TMPDIR/")
        .or_else(|| t.strip_prefix("${TMPDIR}/"))
    {
        return !rest.is_empty() && !stem.contains("..") && !rest.starts_with(['*', '?', '[', '{']);
    }
    if t.starts_with('/') {
        let clean = lexical(stem);
        for tmp in TEMP_ROOTS {
            if let Some(rest) = clean.strip_prefix(tmp).and_then(|r| r.strip_prefix('/')) {
                // `/tmp/*` reaches every other task's files; `/tmp/review-*` and `/tmp/x` do not.
                return !rest.is_empty();
            }
        }
    }
    let Some(work) = work else {
        return false;
    };
    let work = real(work);
    let at = real(&resolve(&work, if stem.is_empty() { "." } else { stem }));
    // A glob may start at the tree's root (`./*`, `*.o`); a path never names the root itself.
    at.starts_with(&work) && (glob.is_some() || at != work)
}

/// Temporary directories an agent cleans: its own `$TMPDIR` is under them on a server.
const TEMP_ROOTS: [&str; 3] = ["/tmp", "/var/tmp", "/private/tmp"];

/// Whether `tool` writes files by name.
pub(crate) fn is_edit_tool(tool: &str) -> bool {
    matches!(
        tool.to_ascii_lowercase().as_str(),
        "edit"
            | "write"
            | "multiedit"
            | "notebookedit"
            | "notebook_edit"
            | "ast_edit"
            | "apply_patch"
            | "str_replace_editor"
            | "str_replace_based_edit_tool"
    )
}

/// A file edit whose every target is inside the crewmate's work tree (symlinks followed, `..` resolved).
fn is_tree_edit(call: &Call) -> bool {
    let Some(work) = call.work_dir else {
        return false;
    };
    if !is_edit_tool(call.tool) {
        return false;
    }
    let paths = paths_of(call.input);
    let work = real(work);
    !paths.is_empty()
        && paths.iter().all(|p| {
            !p.contains("://") && !p.starts_with('~') && real(&resolve(&work, p)).starts_with(&work)
        })
}

/// What "allow for this task" covers: file edits inside the tree as one kind (any file, never a protected
/// one: the rails come first), and for everything else the same tool with the same command or target.
fn grant_key(call: &Call) -> String {
    if is_tree_edit(call) {
        return "edit".into();
    }
    let what = call.input["command"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| paths_of(call.input).join(","));
    format!("{}:{what}", call.tool.to_ascii_lowercase())
}

// ── paths ────────────────────────────────────────────────────────────────────

/// The keys of a call's input that hold one file name, and those that hold a list of them ([`paths_of`]).
pub(crate) const PATH_KEYS: [&str; 6] = [
    "file_path",
    "path",
    "notebook_path",
    "filePath",
    "target_file",
    "file",
];
pub(crate) const PATH_LIST_KEYS: [&str; 2] = ["paths", "files"];

/// The file names a call's input gives: the usual keys, and for omp's `edit` the headers of its patch text.
pub(crate) fn paths_of(input: &Value) -> Vec<String> {
    let mut out = vec![];
    for key in PATH_KEYS {
        if let Some(p) = input[key].as_str() {
            out.push(p.to_string());
        }
    }
    for key in PATH_LIST_KEYS {
        if let Some(list) = input[key].as_array() {
            out.extend(list.iter().filter_map(|p| p.as_str().map(str::to_string)));
        }
    }
    if let Some(text) = input["input"].as_str() {
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix('[')
                && let Some(header) = rest.strip_suffix(']')
            {
                // `[path#TAG]`
                out.push(
                    header
                        .rsplit_once('#')
                        .map_or(header, |(p, _)| p)
                        .to_string(),
                );
            } else if let Some(rest) = line.strip_prefix("*** ") {
                // `*** Add File: p`, `*** Update File: p`, `*** Delete File: p`, `*** Edit File: p`, `*** Move to: p`
                if let Some((_, p)) = rest
                    .split_once("File:")
                    .or_else(|| rest.split_once("Move to:"))
                {
                    out.push(p.trim().to_string());
                }
            } else if let Some(dest) = line.strip_prefix("MV ") {
                out.push(dest.trim().trim_matches(['"', '\'']).to_string());
            }
        }
    }
    out
}

/// Every string in `v`, however deep.
pub(crate) fn strings_of(v: &Value, f: &mut dyn FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter().for_each(|x| strings_of(x, f)),
        Value::Object(o) => o.values().for_each(|x| strings_of(x, f)),
        _ => {}
    }
}

/// The words of a command line: split where a shell would, and at the characters that join a path to an option.
pub(super) fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '\'' | '"' | ';' | '|' | '&' | '<' | '>' | '(' | ')' | '=' | ',' | '`'
            )
    })
    .filter(|w| !w.is_empty())
}

/// Whether `p` names something no mode may touch without asking. Relative to `work` when it is under it,
/// so a work tree that itself lives under a dot directory does not protect every file in it.
pub(super) fn protected(p: &str, work: Option<&Path>) -> bool {
    let rel = work
        .and_then(|w| Path::new(p).strip_prefix(w).ok())
        .map(|r| r.to_string_lossy().into_owned());
    let p = rel.as_deref().unwrap_or(p);
    p.split(['/', '\\'])
        .map(|c| c.trim_start_matches(['!', '@', '^']).to_ascii_lowercase())
        .any(|c| protected_name(&c))
}

fn protected_name(c: &str) -> bool {
    const EXACT: [&str; 31] = [
        ".git",
        ".claude",
        ".omp",
        ".codex",
        ".opencode",
        "opencode.json",
        "opencode.jsonc",
        ".claude.json",
        "mcp.json",
        ".mcp.json",
        ".ssh",
        ".gnupg",
        ".aws",
        ".netrc",
        ".npmrc",
        ".pgpass",
        ".bashrc",
        ".bash_profile",
        ".bash_login",
        ".bash_logout",
        ".profile",
        ".zshrc",
        ".zshenv",
        ".zprofile",
        ".zlogin",
        ".zlogout",
        ".cshrc",
        ".kshrc",
        "config.fish",
        "id_rsa",
        "id_ed25519",
    ];
    const KEY_EXT: [&str; 6] = ["pem", "key", "p12", "pfx", "jks", "keystore"];
    EXACT.contains(&c)
        || matches!(c, "id_dsa" | "id_ecdsa")
        || c.starts_with(".env")
        || c.rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && KEY_EXT.contains(&ext))
}

/// `p` against `work`, `..` and `.` resolved without touching the disk.
pub(crate) fn resolve(work: &Path, p: &str) -> PathBuf {
    let joined = work.join(p);
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// `p` with the symlinks of its longest existing part followed (a file that does not exist yet is judged by the
/// folder it would be created in).
fn real(p: &Path) -> PathBuf {
    let mut existing = p.to_path_buf();
    let mut tail = vec![];
    // tree-access: resolves where a path a call names points (existence and links, never a file's content, and
    // nothing is opened or run), to decide whether the call stays inside the crewmate's tree
    while !existing.exists() {
        let Some(name) = existing.file_name().map(|n| n.to_os_string()) else {
            return p.to_path_buf();
        };
        tail.push(name);
        existing.pop();
    }
    // tree-access: same: the canonical form of the longest part that exists, to follow links out of the tree
    let mut out = existing.canonicalize().unwrap_or(existing);
    out.extend(tail.iter().rev());
    out
}

// ── what the agent is told ───────────────────────────────────────────────────

/// The words a mode goes by in the fragment.
fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Ask => "Ask",
        Mode::Edits => "Accept edits",
        Mode::Bypass => "Bypass",
        Mode::Full => "Full bypass",
    }
}

/// The AX fragment: the mode, what runs without asking, the rails, and what to do when denied. For the agent
/// (a prompt, never shown in a client), so it is not translated.
pub(crate) fn fragment(mode: Mode, no_auto: bool) -> String {
    if mode == Mode::Full {
        return super::full_bypass::fragment();
    }
    let what = match mode {
        Mode::Ask => "Ask: every tool call waits for the owner to allow it.",
        Mode::Edits => {
            "Accept edits: file edits inside your working tree run without asking. Everything else (commands, \
             edits elsewhere, web, MCP tools) waits for the owner."
        }
        Mode::Bypass => "Bypass: every tool call runs without asking, except the rails below.",
        Mode::Full => unreachable!("Full bypass has its own fragment"),
    };
    let strangers = if no_auto {
        " This task started from GitHub or a webhook, so every tool call waits for the owner, whatever the mode."
    } else {
        ""
    };
    format!(
        "[Atlas permissions] Your permission mode is {name}. {what}\n\
         Rails, in every mode, always wait for the owner: protected paths (.git internals, .claude/.omp/.codex \
         config and .mcp.json, shell rc files, .env files, key files) and tasks started from GitHub or a \
         webhook.{strangers}\n\
         The owner can change your mode at any time and it applies from your next tool call; you are told when it \
         changes.\n\
         If a call is denied, the reason comes back with it: find a safer path, or ask the user. Do not retry the \
         same call.",
        name = mode_name(mode),
    )
}

/// Whether hostd decides every tool call of the crewmate's agent: it can ask for a person (`can_ask` in
/// `data/agents.json`), or hostd's gate stands in front of its engine (`engine::decides`, R16). A terminal agent
/// (no `engine`) is judged by `can_ask` alone. What the mode, the fragment and `approval_supported` mean for it.
pub(crate) fn can_ask(c: &Crewmate) -> bool {
    match &c.engine {
        Some(e) => super::engine::decides(&e.kind),
        None => atlas_core::agents::get(&c.agent).is_some_and(|a| a.can_ask),
    }
}

/// Whether a task that is not the owner's (a schedule, a delegation, a stranger's text) may run on the crewmate without
/// the A3 opt-in, because nothing the agent does can take its calls out of hostd's decision: it asks by itself, or
/// its gate cannot be removed by it. Neither codex's hook nor opencode's plugin is that where the agent can write the
/// configuration they are loaded from: they are out of its reach in a `CODEX_HOME` and an opencode `XDG_CONFIG_HOME` that
/// hostd owns (`engine::sealed_home`), which an isolated crewmate has. The crewmate that is not isolated runs under the
/// gate for the owner's tasks and under the A3 rules for the rest.
pub(crate) fn unattended_ok(hub: &Hub, c: &Crewmate) -> bool {
    unattended(hub, c, true)
}

/// [`unattended_ok`] that never writes (the crewmate list asks it): a home that is not sealed yet is not rendered, only
/// reported.
pub(crate) fn unattended_ok_unrendered(hub: &Hub, c: &Crewmate) -> bool {
    unattended(hub, c, false)
}

fn unattended(hub: &Hub, c: &Crewmate, render: bool) -> bool {
    let Some(e) = &c.engine else {
        return can_ask(c);
    };
    if super::engine::can_ask(&e.kind) {
        return true;
    }
    match super::engine::gate_of(&e.kind) {
        // codex's hook and opencode's plugin both run where the agent can write its own configuration (a hook or a
        // plugin of its own comes before or beside them), so both are out of its reach only in a directory hostd owns
        // (`engine::sealed_home`).
        Some("pre_tool_use_hook" | "plugin") => {
            // Looked at first, rendered only when it is not sealed yet (a crewmate's first task, before any turn).
            super::engine::sealed_home::is_sealed(hub, c) == Some(true)
                || (render && super::engine::sealed_home::prepare(hub, c) == Some(true))
        }
        _ => false,
    }
}

/// Whether the engine of `agent` hears a steering message in the reply of a decision (omp's extension, codex's hook),
/// so a mode change or an allow's comment reaches it at once; claude and opencode hear it with the next turn.
fn steers(agent: &str) -> bool {
    agent == "omp" || super::engine::gate_of(agent) == Some("pre_tool_use_hook")
}

/// Whether `pane` belongs to a crewmate that runs a headless engine (a terminal agent has none).
fn is_headless(hub: &Hub, pane: &str) -> bool {
    pane::crewmate_id(pane)
        .and_then(|id| hub.crew.store.load_crewmate(id).ok())
        .is_some_and(|c| c.engine.is_some())
}

/// `owner/repo` of the crewmate's project when it is on github.com.
fn project_repo(c: &Crewmate) -> Option<String> {
    match &c.project {
        Some(ProjectRef::Git { url, .. }) => policy::conditions::repo_of_project(url),
        _ => None,
    }
}

/// A call that is let run and posts a review of a pull request: hostd writes down which crewmate's task it was, before the
/// review exists (`reviewed`), so a merge condition can tell that crewmate's review from anyone else's.
async fn note_review(hub: &Hub, pane: &str, payload: &Value) {
    // Most calls are no review: a look at the text is cheaper than reading the call as commands.
    if !payload["tool_input"].to_string().contains("review") {
        return;
    }
    let Some(crewmate) =
        pane::crewmate_id(pane).and_then(|id| hub.crew.store.load_crewmate(id).ok())
    else {
        return;
    };
    let task_id = pane::task_id(pane, &crewmate.id);
    let work = work_dir_of(hub, &crewmate, task_id);
    let call = Call {
        tool: payload["tool_name"].as_str().unwrap_or_default(),
        input: &payload["tool_input"],
        work_dir: Some(work.as_path()),
        no_auto: false,
    };
    let repo = project_repo(&crewmate);
    let api = hub.crew.github();
    super::reviewed::note(
        &super::reviewed::Ledger::of(&hub.crew.store),
        &*api,
        &call,
        repo.as_deref(),
        &crewmate.id,
        task_id.unwrap_or_default(),
    )
    .await;
}

/// A hold that conditions may lift (`policy::conditions`) read against the pull request its call merges: the allow when every
/// condition holds, else the hold with the evidence of what failed. Anything else is returned as it is. The
/// evidence is put in `evidence` for the audit.
async fn read_conditions(
    hub: &Hub,
    pane: &str,
    payload: &Value,
    auto: Auto,
    evidence: &std::sync::OnceLock<Value>,
) -> Auto {
    let Auto::Rule(hit) = auto else { return auto };
    if !hit.pending_conditions() {
        return Auto::Rule(hit);
    }
    let crewmate = pane::crewmate_id(pane).and_then(|id| hub.crew.store.load_crewmate(id).ok());
    let task = task_of(hub, pane);
    let work = crewmate
        .as_ref()
        .map(|c| work_dir_of(hub, c, pane::task_id(pane, &c.id)));
    let call = Call {
        tool: payload["tool_name"].as_str().unwrap_or_default(),
        input: &payload["tool_input"],
        work_dir: work.as_deref(),
        no_auto: false,
    };
    let repo = crewmate.as_ref().and_then(project_repo);
    let api = hub.crew.github();
    let hit = policy::conditions::evaluate(
        &*api,
        hit,
        &call,
        repo.as_deref(),
        crewmate.as_ref().map_or("", |c| c.id.as_str()),
        task.as_ref().is_none_or(Task::untrusted),
        &super::reviewed::Ledger::of(&hub.crew.store),
    )
    .await;
    if let Some(v) = hit.conditions_value() {
        let _ = evidence.set(v);
    }
    Auto::Rule(hit)
}

/// [`classify_pane`], except that a call of a gated engine's state-only tools (`engine::gate::inert`) that nothing but
/// the mode would hold runs: in `ask` they would cost a card each. A rail, a policy rule or a deny still decide it.
fn classify_gated(hub: &Hub, agent: &str, pane: &str, payload: &Value) -> Auto {
    let auto = classify_pane(hub, pane, payload);
    if matches!(auto, Auto::Hold(None))
        && super::engine::gate_of(agent).is_some()
        && super::engine::gate::inert(payload["tool_name"].as_str().unwrap_or_default())
    {
        return Auto::Allow("inert");
    }
    auto
}

// ── shared state ─────────────────────────────────────────────────────────────

/// Something that can change a waiting call's decision happened; `device` is who did it.
#[derive(Clone, Default)]
pub(crate) struct Change {
    generation: u64,
    pub(crate) device: String,
}

/// The approval state of a crew server (in memory: a restart asks again, which is the safe side).
pub(crate) struct State {
    /// Task grants by pane key (`crew:<crewmate>:<task>`): the keys ([`grant_key`]) the owner allowed for it, and
    /// when (unix seconds, [`State::now`]): a grant stops matching after its time to live.
    grants: Mutex<HashMap<String, Vec<(String, u64)>>>,
    /// Calls a restart interrupted, to link a re-ask to its earlier record (`approval_records`).
    interrupted: Mutex<approval_records::Interrupted>,
    /// Seconds the clock of the grants is ahead: a test seam, always 0 in a running hostd.
    skew_s: std::sync::atomic::AtomicU64,
    /// The mode each pane's agent was last told ([`fragment`]).
    announced: Mutex<HashMap<String, Mode>>,
    /// What an allow's comment says, for a claude crewmate's next turn (by crewmate id).
    notes: Mutex<HashMap<String, Vec<String>>>,
    /// What the gate of an engine that cannot ask has done in the turn of each pane: the tripwire ([`GateTally`]).
    gate: Mutex<HashMap<String, GateTally>>,
    /// Bumped when a mode, the crew's settings or a grant changed: every waiting call decides again.
    changed: watch::Sender<Change>,
    /// Tasks whose held call was just suspended and whose turn has not ended yet (`runner::suspend`): every other call of
    /// the task is refused at once, and the runner takes the entry when the turn ends and parks the task.
    suspensions: Mutex<HashMap<String, super::runner::suspend::Suspension>>,
    /// The engine session of the turn each task just ran, by task id: what a suspension pins. The crewmate's `session.json` is
    /// one file for all its tasks and another task may have saved over it.
    turn_sessions: Mutex<HashMap<String, super::store::CrewmateSession>>,
    /// Tasks whose run ended parked on a card of a suspended call: what they hold (the repository's rules, a work tree of their
    /// own) stays until the card ends (`runner::suspend::release_kept`), not with the run.
    kept: Mutex<std::collections::HashSet<String>>,
    /// One-shot tickets of the resumed turn of a task (by pane key): the call the owner allowed while it was suspended.
    tickets: Mutex<HashMap<String, Vec<Ticket>>>,
    /// How many questions of its own each task asked in Full bypass and was answered automatically (`full_bypass::answers_card`).
    pub(crate) full_asks: Mutex<HashMap<String, u32>>,
}

/// What the gate of one turn did, and what the engine's own stream says ran (R16): the evidence that the gate was
/// there. codex fails open when its hook does not run, so hostd checks it (it detects, it does not prevent).
#[derive(Debug, Default, Clone)]
struct GateTally {
    /// What the turn's gate must say when it reports in: made when the turn starts, put in the hook's environment.
    nonce: String,
    /// The engine told hostd its hooks run (`gate_ready`, with the nonce, once).
    ready: bool,
    /// Calls the gate got an allow for and the stream has not shown yet, by [`engine::gate::fingerprint`]: only calls
    /// the stream reports are kept, so an inert tool's allow pays for nothing.
    allowed: HashMap<String, u64>,
    /// A held turn's (`engine::held`): where the report and each allow are written down for the hostd after this one.
    log: Option<std::path::PathBuf>,
    /// The secrets its journal writes over with `*`: a call is compared as the journal holds it.
    #[cfg_attr(windows, allow(dead_code))]
    hide: Vec<String>,
}

/// Why the tripwire ended a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateTrip {
    /// A tool ran and the hooks had not reported in: codex did not load them.
    NotReady,
    /// A call ran that the gate had not allowed: one never reached it.
    Ungated,
}

/// `p` without `.` and empty segments and with `..` applied: a lexical clean, no file system.
fn lexical(p: &str) -> String {
    let mut out: Vec<&str> = vec![];
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    format!("/{}", out.join("/"))
}

/// Whole-path equality, where macOS spells the same directory with and without its `/private` prefix.
fn same_path(a: &str, b: &str) -> bool {
    a == b
        || (cfg!(target_os = "macos")
            && (a.strip_prefix("/private") == Some(b) || b.strip_prefix("/private") == Some(a)))
}

impl Default for State {
    fn default() -> Self {
        Self {
            grants: Mutex::default(),
            interrupted: Mutex::default(),
            skew_s: std::sync::atomic::AtomicU64::new(0),
            announced: Mutex::default(),
            notes: Mutex::default(),
            gate: Mutex::default(),
            changed: watch::channel(Change::default()).0,
            suspensions: Mutex::default(),
            turn_sessions: Mutex::default(),
            kept: Mutex::default(),
            tickets: Mutex::default(),
            full_asks: Mutex::default(),
        }
    }
}

impl State {
    /// A turn of `pane` starts: the tally starts over (a new process, new hooks, new call ids). Returns the nonce this turn's
    /// gate must report in with.
    pub(crate) fn gate_begin(&self, pane: &str) -> String {
        let nonce = crate::paths::new_id();
        self.gate.lock().insert(
            pane.to_string(),
            GateTally {
                nonce: nonce.clone(),
                ..GateTally::default()
            },
        );
        nonce
    }

    /// The engine's hooks (or plugin) of this turn reported in with `nonce`. Once per turn: a second report, or one with
    /// another nonce (left over from an earlier turn, or from another user), changes nothing. Whether it was taken.
    pub(crate) fn gate_ready(&self, pane: &str, nonce: &str) -> bool {
        let mut all = self.gate.lock();
        match all.get_mut(pane) {
            Some(t) if !t.ready && !t.nonce.is_empty() && t.nonce == nonce => {
                t.ready = true;
                t.note(tally::GATE_READY);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn is_gate_ready(&self, pane: &str) -> bool {
        self.gate.lock().get(pane).is_some_and(|t| t.ready)
    }

    /// The gate allowed a call: when the engine's stream reports such calls (`fingerprint` is `Some`), one more of them may run.
    fn gate_decided(&self, pane: &str, fingerprint: Option<String>) {
        if let Some(key) = fingerprint {
            let mut all = self.gate.lock();
            let t = all.entry(pane.to_string()).or_default();
            // On disk before the hook has its answer: the call cannot run before hostd can know it was allowed.
            if let Ok(line) = serde_json::to_string(&key) {
                t.note(&line);
            }
            *t.allowed.entry(key).or_default() += 1;
        }
    }

    /// The engine's stream says a call of this turn ran, with its `fingerprint`. `needs_ready`: its hooks must have reported in
    /// first. `Some` when the gate was not there for it: no unused allow of the same call.
    pub(crate) fn gate_seen(
        &self,
        pane: &str,
        needs_ready: bool,
        fingerprint: Option<String>,
        work_dir: &str,
    ) -> Option<GateTrip> {
        let mut all = self.gate.lock();
        let t = all.entry(pane.to_string()).or_default();
        if needs_ready && !t.ready {
            return Some(GateTrip::NotReady);
        }
        let key = fingerprint?;
        // A patch the stream shows (absolute paths) is paid for by an allow of a patch naming the same files, each path of the
        // patch resolved against the turn's work directory and compared whole (O2 of the final review: an allow for `pre-commit`
        // must not cover `.git/hooks/pre-commit`).
        if let Some(files) = key.strip_prefix("apply_patch@stream:") {
            let shown: Vec<String> = files.split('\0').map(lexical).collect();
            let paid = t.allowed.iter_mut().find(|(k, n)| {
                **n > 0
                    && k.strip_prefix("apply_patch:").is_some_and(|written| {
                        let written: Vec<String> = written
                            .split('\0')
                            .map(|rel| {
                                if rel.starts_with('/') {
                                    lexical(rel)
                                } else {
                                    lexical(&format!("{work_dir}/{rel}"))
                                }
                            })
                            .collect();
                        let mut a = written;
                        let mut b = shown.clone();
                        a.sort_unstable();
                        b.sort_unstable();
                        a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| same_path(x, y))
                    })
            });
            return match paid {
                Some((_, n)) => {
                    *n -= 1;
                    None
                }
                None => Some(GateTrip::Ungated),
            };
        }
        match t.allowed.get_mut(&key) {
            Some(n) if *n > 0 => {
                *n -= 1;
                None
            }
            _ => Some(GateTrip::Ungated),
        }
    }
}

impl State {
    /// The clock the grants run on (unix seconds).
    pub(crate) fn now(&self) -> u64 {
        now_s() + self.skew_s.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Move the grants' clock forward by `secs`: how a test lets a grant's time to live pass.
    #[cfg(all(test, unix))]
    pub(crate) fn skew_clock(&self, secs: u64) {
        self.skew_s
            .fetch_add(secs, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the task of `pane` holds a grant for `key` that is younger than `ttl_s`.
    fn granted(&self, pane: &str, key: &str, ttl_s: u64) -> bool {
        let now = self.now();
        self.grants
            .lock()
            .get(pane)
            .is_some_and(|g| g.iter().any(|(k, at)| k == key && now < at + ttl_s))
    }

    /// Remember that the sweep at start found these calls interrupted.
    pub(crate) fn set_interrupted(&self, found: approval_records::Interrupted) {
        *self.interrupted.lock() = found;
    }

    /// A receiver that sees every change from here on (`bump`): a waiting call decides again on each.
    pub(crate) fn subscribe(&self) -> watch::Receiver<Change> {
        let mut rx = self.changed.subscribe();
        rx.borrow_and_update();
        rx
    }

    pub(crate) fn bump(&self, device: &str) {
        self.changed.send_modify(|c| {
            c.generation += 1;
            c.device = device.to_string();
        });
    }

    /// A task ended: its grants and what its agent was told end with it.
    pub(crate) fn forget(&self, pane: &str) {
        self.grants.lock().remove(pane);
        self.announced.lock().remove(pane);
        self.gate.lock().remove(pane);
    }

    /// The call of `task` that was just suspended is the only one that asks: from here its other calls are refused. `Err`: the
    /// task already was suspending (a parallel call of the same turn).
    pub(crate) fn try_suspend(&self, task: &str, s: super::runner::suspend::Suspension) -> bool {
        let mut all = self.suspensions.lock();
        if all.contains_key(task) {
            return false;
        }
        all.insert(task.to_string(), s);
        true
    }

    pub(crate) fn keep(&self, task: &str) {
        self.kept.lock().insert(task.to_string());
    }

    /// Whether the run of `task` that just ended parked it on a suspended call (taken).
    pub(crate) fn take_kept(&self, task: &str) -> bool {
        self.kept.lock().remove(task)
    }

    pub(crate) fn set_turn_session(&self, task: &str, s: super::store::CrewmateSession) {
        self.turn_sessions.lock().insert(task.to_string(), s);
    }

    /// Whether a turn that ended and is not yet parked, of a task other than `task`, returned the session `id`.
    pub(crate) fn turn_session_is_another_tasks(&self, task: &str, id: &str) -> bool {
        self.turn_sessions
            .lock()
            .iter()
            .any(|(t, s)| t != task && s.session_id.as_deref() == Some(id))
    }

    /// The session of the turn of `task` that just ended, if it returned one (taken: a later turn sets its own).
    pub(crate) fn take_turn_session(&self, task: &str) -> Option<super::store::CrewmateSession> {
        self.turn_sessions.lock().remove(task)
    }

    pub(crate) fn is_suspending(&self, task: &str) -> bool {
        self.suspensions.lock().contains_key(task)
    }

    /// The turn of `task` ended: the suspension that ended it, if it ended because its call was suspended.
    pub(crate) fn take_suspension(&self, task: &str) -> Option<super::runner::suspend::Suspension> {
        self.suspensions.lock().remove(task)
    }

    /// Give the resumed turn of `pane` the ticket of the call the owner allowed.
    pub(crate) fn give_ticket(&self, pane: &str, ticket: Ticket) {
        self.tickets
            .lock()
            .entry(pane.to_string())
            .or_default()
            .push(ticket);
    }

    /// Use the ticket of `pane` that covers this call: the same tool and `action_hash`, held by the same rail or rule it
    /// was allowed under. One use.
    pub(crate) fn take_ticket(
        &self,
        pane: &str,
        tool: &str,
        hash: &str,
        rail: Option<&str>,
        rule: Option<&str>,
    ) -> Option<Ticket> {
        let mut all = self.tickets.lock();
        let list = all.get_mut(pane)?;
        let i = list.iter().position(|t| {
            t.tool == tool
                && t.action_hash == hash
                && t.rail.as_deref() == rail
                && t.rule.as_deref() == rule
        })?;
        Some(list.remove(i))
    }

    /// The turn of `pane` ended: the tickets it did not use.
    pub(crate) fn drop_tickets(&self, pane: &str) -> Vec<Ticket> {
        self.tickets.lock().remove(pane).unwrap_or_default()
    }

    /// Wake the waits that look at the clock (a test moved it).
    #[cfg(all(test, unix))]
    pub(crate) fn skew_wake(&self) {
        self.bump("test");
    }

    /// Hand over (and clear) what an allow's comment left for the crewmate's next turn.
    fn take_notes(&self, crewmate_id: &str) -> Vec<String> {
        self.notes.lock().remove(crewmate_id).unwrap_or_default()
    }
}

/// The call an owner allowed while its task was suspended, good for one use in the resumed turn (`crew::suspend`).
#[derive(Debug, Clone)]
pub(crate) struct Ticket {
    pub req: String,
    pub tool: String,
    pub action_hash: String,
    /// What held the call when the owner saw it: the same hold covers it again, another one does not.
    pub rail: Option<String>,
    pub rule: Option<String>,
    pub by: String,
    /// The work tree the owner allowed it in ([`runner::suspend::tree_state`](super::runner::suspend::tree_state)): the call
    /// uses the ticket only if the tree is still the same when it is made. `None`: no Git tree.
    pub tree: Option<String>,
}

/// The text to put before a turn's prompt: the [`fragment`] when the agent was not told the current mode yet,
/// and the notes an allow's comment left. Empty when there is nothing (or the engine cannot ask). Marks the mode
/// as told.
pub(crate) fn prelude(hub: &Hub, crewmate_id: &str, pane: &str) -> String {
    let Ok(c) = hub.crew.store.load_crewmate(crewmate_id) else {
        return String::new();
    };
    if !can_ask(&c) {
        return String::new();
    }
    let mut out = String::new();
    let task = task_of(hub, pane);
    let mode = told_mode(hub, &c, task.as_ref());
    if hub
        .crew
        .approvals
        .announced
        .lock()
        .insert(pane.to_string(), mode)
        != Some(mode)
    {
        out = fragment(mode, task.as_ref().is_some_and(|t| t.untrusted()));
        if task.as_ref().is_some_and(|t| t.read_only) {
            out.push('\n');
            out.push_str(super::read_only::PROMPT_LINE);
        }
    }
    for note in hub.crew.approvals.take_notes(crewmate_id) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&note);
    }
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out
}

/// The fragment, when the agent of `pane` was last told another mode than `mode` (marks it told).
fn notice(hub: &Hub, pane: &str, mode: Mode) -> Option<String> {
    (hub.crew
        .approvals
        .announced
        .lock()
        .insert(pane.to_string(), mode)
        != Some(mode))
    .then(|| fragment(mode, task_of(hub, pane).is_some_and(|t| t.untrusted())))
}

pub(crate) fn task_of(hub: &Hub, pane: &str) -> Option<Task> {
    let id = pane::crewmate_id(pane)?;
    hub.crew.store.task(id, pane::task_id(pane, id)?)
}

// ── the decision ─────────────────────────────────────────────────────────────

/// What hostd answers the hook of a permission prompt (`POST /hook/<agent>/decision`).
pub(crate) struct Reply {
    /// `Some(true)` allow, `Some(false)` deny, `None` no decision (nothing treats that as an allow).
    pub allow: Option<bool>,
    /// For a deny: why, and what the person said. It reaches the agent as the reason of the block.
    pub message: Option<String>,
    /// Text the agent should read as a steering message after an allow (omp's extension injects it).
    pub steer: Option<String>,
    /// The call is held and the run ends here (`runner::suspend`): the engine's own channel stops the turn (claude's
    /// `interrupt`), and the call is neither allowed nor decided by anyone.
    pub suspended: bool,
}

impl Reply {
    /// The reply body: `{"decision": "allow"|"deny"|null, "message"?, "steer"?}`.
    pub(crate) fn body(&self) -> String {
        let mut v = json!({"decision": self.allow.map(|a| if a { "allow" } else { "deny" })});
        if let Some(m) = &self.message {
            v["message"] = json!(m);
        }
        if let Some(s) = &self.steer {
            v["steer"] = json!(s);
        }
        if self.suspended {
            v["suspended"] = json!(true);
        }
        v.to_string()
    }

    fn deny(message: String) -> Self {
        Self {
            allow: Some(false),
            message: Some(message),
            steer: None,
            suspended: false,
        }
    }

    /// The call is held and the run ends here: a deny to the engine, which then ends the turn.
    pub(crate) fn suspended(message: String) -> Self {
        Self {
            suspended: true,
            ..Self::deny(message)
        }
    }

    /// Nobody decided. The wire says `decision: null`, as it always has for this: an engine reads it as a deny and
    /// says why (`message`), a terminal agent's hook falls back to its own prompt. It is audited as a deny.
    fn unanswered(message: String) -> Self {
        Self {
            allow: None,
            message: Some(message),
            steer: None,
            suspended: false,
        }
    }
}

/// Where the crewmate's agent works: its project's tree, else its `workdir`, else its own folder (the same
/// answer `runner::prompt::prepare_work_dir` gives). `task_id`: the task whose tree it is, `None` for the crewmate's.
pub(crate) fn work_dir_of(hub: &Hub, c: &Crewmate, task_id: Option<&str>) -> PathBuf {
    match (&c.project, &c.workdir) {
        (None, Some(w)) => PathBuf::from(w),
        _ => project::task_tree(
            &hub.crew.dir,
            &c.id,
            task_id,
            hub.crew.store.isolated(&c.id).as_ref(),
        ),
    }
}

/// The policy key of the crewmate's Git project (`policy::project_key`).
pub(crate) fn project_key_of(c: &Crewmate) -> Option<String> {
    match &c.project {
        Some(ProjectRef::Git { url, .. }) => policy::project_key(url),
        _ => None,
    }
}

/// Who a policy rule judges a call of `task` for.
pub(crate) fn who_of<'a>(
    c: &'a Crewmate,
    task: Option<&'a Task>,
    project: Option<&'a str>,
) -> Who<'a> {
    Who {
        origin: task.map_or(policy::Origin::Owner, Task::origin),
        engine: c
            .engine
            .as_ref()
            .map_or(c.agent.as_str(), |e| e.kind.as_str()),
        crewmate: &c.id,
        project,
        task: task.map(|t| t.id.as_str()),
    }
}

/// The `deny` rule that matches a call an agent made by itself, when hostd cannot hold it (a remote AG-UI agent's own
/// tools, `crew::agui`): it only learns of the call from the agent's stream, so the most it can do is end the run.
/// Read-only: nothing is held or audited here.
pub(crate) fn deny_rule_for(hub: &Hub, pane: &str, tool: &str, input: &Value) -> Option<Hit> {
    let payload = json!({"tool_name": tool, "tool_input": input});
    match classify_pane(hub, pane, &payload) {
        Auto::Rule(hit) if hit.effect == Effect::Deny => Some(hit),
        _ => None,
    }
}

/// The mode a task of `c` runs under now: the crewmate's, as the crew lets it stand (`allow_bypass`, `allow_full_bypass`),
/// narrowed by the crewmates that delegated the task (`crew::delegation::lineage`). Full bypass is kept only where the
/// owner's trust reaches: a task a stranger's text started and whose trigger did not opt in (`allow_auto`) runs as
/// Bypass, every call held for a person as it always was (`full_bypass`).
pub(crate) fn effective_mode(hub: &Hub, c: &Crewmate, task: Option<&Task>) -> Mode {
    let mode = hub.crew.store.load_crew_settings().allowed(c.mode);
    let mode = super::delegation::lineage::narrow_mode(mode, task);
    if mode == Mode::Full && task.is_some_and(Task::unopted_stranger) {
        Mode::Bypass
    } else {
        mode
    }
}

/// The mode the agent of `c` is told it is in: Full is told as what it effectively is for this task, the others as the
/// crewmate's own.
fn told_mode(hub: &Hub, c: &Crewmate, task: Option<&Task>) -> Mode {
    if c.mode == Mode::Full {
        effective_mode(hub, c, task)
    } else {
        c.mode
    }
}

/// [`classify_under`] for a call of `pane`: the crewmate's current mode and work tree, the task's marks and grants,
/// and the policy of the task's origin, the crewmate's engine and project.
pub(crate) fn classify_pane(hub: &Hub, pane: &str, payload: &Value) -> Auto {
    let crewmate = pane::crewmate_id(pane).and_then(|id| hub.crew.store.load_crewmate(id).ok());
    let work = crewmate
        .as_ref()
        .map(|c| work_dir_of(hub, c, pane::task_id(pane, &c.id)));
    let task = task_of(hub, pane);
    // A secret is read through a route whose pane key is the caller's own word, with every task of a crewmate under one
    // token: it is judged as the worst of the crewmate's running tasks, as a delegation is (`lineage::standing_of`).
    let task = match (&crewmate, task) {
        (Some(c), Some(t)) if payload["tool_name"] == super::secrets::TOOL => {
            Some(super::delegation::lineage::standing_of(hub, c, t))
        }
        (_, t) => t,
    };
    let mode = crewmate
        .as_ref()
        .map_or(Mode::Ask, |c| effective_mode(hub, c, task.as_ref()));
    let call = Call {
        tool: payload["tool_name"].as_str().unwrap_or_default(),
        input: &payload["tool_input"],
        work_dir: work.as_deref(),
        // Full bypass keeps this rail for a stranger's text its trigger did not opt in (that task is in Bypass here, see
        // [`effective_mode`]) and for nothing else: a task that read an untrusted tool result is not held.
        no_auto: match mode {
            Mode::Full => false,
            _ => task.as_ref().is_some_and(|t| t.untrusted()),
        },
    };
    // A read-only task (`crew::read_only`, #1243) may not write or reach outside: that is a deny in every mode, Full bypass
    // included, before anything below can allow, grant or hold the call.
    if let Some(refusal) = crewmate
        .as_ref()
        .and_then(|c| super::read_only::refusal(hub, c, task.as_ref(), &call))
    {
        return Auto::Rule(refusal.hit());
    }
    // The registry of MCP servers: a call of a tool nobody registered or granted is denied, in every mode and before the
    // rails (a rail would make it a card a person can approve with one tap: a deny of the owner's is not theirs to lift
    // from a card). One that acts outside the work tree waits for a person when the task is not the owner's: that hold
    // composes with the policy below.
    let capability = crewmate
        .as_ref()
        .and_then(|c| super::capability::verdict(hub, c, task.as_ref(), &call));
    if let Some(hit) = capability.clone().filter(|h| h.effect == Effect::Deny) {
        return Auto::Rule(hit);
    }
    let policy = || {
        let c = crewmate.as_ref()?;
        let project = project_key_of(c);
        let own = hub
            .crew
            .policy
            .verdict(&who_of(c, task.as_ref(), project.as_deref()), &call);
        let own = most_restrictive(capability.clone(), own);
        // The deny and hold rules of every crewmate that delegated this task bind it too.
        super::delegation::lineage::restrict(own, task.as_ref(), &call)
    };
    // Full bypass lifts the rails for what the owner trusts; a task that read untrusted text (an external tool's result) is
    // still kept from reading what carries a credential, as every mode but Full holds every call of it.
    if mode == Mode::Full
        && call.tool != super::secrets::TOOL
        && task.as_ref().is_some_and(Task::untrusted)
        && super::rails::touches_secret(&call)
    {
        return match policy() {
            Some(hit) if hit.effect == Effect::Deny => Auto::Rule(hit),
            _ => Auto::Hold(Some("protected_path")),
        };
    }
    let ttl_s = hub.crew.policy.grant_ttl().as_secs();
    let auto = classify_under(policy, mode, &call, |key| {
        hub.crew.approvals.granted(pane, key, ttl_s)
    });
    // Only the mode would hold it: the crewmate's own memory file is hostd's, the prompt tells every task to read it first,
    // and a card about a file the owner never heard of opens every task (dogfood 2, N6). A rail, a rule or a deny still decide.
    if matches!(auto, Auto::Hold(None))
        && crewmate
            .as_ref()
            .is_some_and(|c| reads_own_memory(hub, c, &call))
    {
        return Auto::Allow("memory");
    }
    auto
}

/// Whether `call` only reads the memory file of `c` (`CrewStore::memory_path`): the `read` tool, every path it names that file as
/// written, `..` applied. A link in its place is not the file: it could point anywhere the crewmate can read.
fn reads_own_memory(hub: &Hub, c: &Crewmate, call: &Call) -> bool {
    call.tool.eq_ignore_ascii_case("read") && names_only(hub, c, call)
}

/// Whether every path `call` names is the memory file of `c`, written as an absolute path with `..` applied, and the call
/// names at least one. A link in its place is not the file.
pub(crate) fn names_only(hub: &Hub, c: &Crewmate, call: &Call) -> bool {
    let memory = hub.crew.store.memory_path(&c.id);
    let memory = lexical(&memory.to_string_lossy());
    let paths = paths_of(call.input);
    // tree-access: lstat of hostd's own memory file for the crewmate (the crew store, never the work tree); nothing is read
    let linked = std::fs::symlink_metadata(&memory).is_ok_and(|m| m.file_type().is_symlink());
    !linked
        && !paths.is_empty()
        && paths
            .iter()
            .all(|p| p.starts_with('/') && same_path(&lexical(p), &memory))
}

/// Decide a permission prompt of a crewmate's pane: see the module docs for the order. Returns when the call
/// is decided: at once, or when a person answers, the mode lets it run, or nobody answered in time.
///
/// A call of an engine that hostd gates (`engine::gate_of`) is first read the way `classify` and the policy know it
/// (`engine::gate::normalized`), and an allow of one counts for the tripwire ([`State::gate_seen`]).
pub(crate) async fn decide(
    hub: &Arc<Hub>,
    agent: &str,
    pane: &str,
    // The secret of the turn that makes the call (`engine::TurnCancel::for_turn`), as its hook channel sent it.
    turn: Option<&str>,
    payload: &Value,
    can_approve: bool,
) -> Reply {
    let gated = super::engine::gate_of(agent).is_some();
    // A call of an engine that hostd gates is first read the way `classify` and the policy know it.
    let read = if gated {
        let (tool, input) = super::engine::gate::normalized(
            payload["tool_name"].as_str().unwrap_or_default(),
            &payload["tool_input"],
        );
        let mut read = payload.clone();
        read["tool_name"] = json!(tool);
        read["tool_input"] = input;
        read
    } else {
        payload.clone()
    };
    let reply = decide_call(hub, agent, pane, turn, &read, can_approve).await;
    if reply.allow == Some(true) {
        if gated && is_headless(hub, pane) {
            let tool = read["tool_name"].as_str().unwrap_or_default();
            let fingerprint = hub
                .crew
                .approvals
                .gate_fingerprint(pane, tool, &read["tool_input"]);
            hub.crew.approvals.gate_decided(pane, fingerprint);
            // codex's `update_plan` is never in its stream: the gate is the only place hostd hears of it.
            super::journal::feed::gated_call(hub, pane, tool, &read["tool_input"]);
        }
        // A call of an external MCP server's tool that runs: its result is text somebody else may have written.
        if let Some(tool) = read["tool_name"].as_str() {
            super::capability::note_external_call(hub, pane, tool);
        }
        note_review(hub, pane, &read).await;
    }
    reply
}

/// The more restrictive of two hits (deny, then hold, then allow); `first` on a tie.
fn most_restrictive(first: Option<Hit>, second: Option<Hit>) -> Option<Hit> {
    match (first, second) {
        (Some(a), Some(b)) => Some(if b.effect.rank() > a.effect.rank() {
            b
        } else {
            a
        }),
        (a, b) => a.or(b),
    }
}

async fn decide_call(
    hub: &Arc<Hub>,
    agent: &str,
    pane: &str,
    turn: Option<&str>,
    payload: &Value,
    can_approve: bool,
) -> Reply {
    let started = Instant::now();
    // A call an engine makes again the moment hostd is back waits for recovery to say whose turn it is.
    while hub.crew.handoff.is_holding() {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // Subscribed before the first look: a change from here on wakes the wait below.
    let mut changes = hub.crew.approvals.changed.subscribe();
    changes.borrow_and_update();
    let tool = payload["tool_name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let crewmate_id = pane::crewmate_id(pane).unwrap_or_default().to_string();
    let task_id = pane.splitn(3, ':').nth(2).unwrap_or_default().to_string();
    // A call of an engine's pane whose task has no running turn is not that task's call (the crewmate's hook token opens every
    // one of its panes): nothing is decided, held or ticketed for it.
    if !super::runner::suspend::turn_is_calling(hub, &crewmate_id, &task_id, turn) {
        return Reply::deny(
            "this task has no running turn that could be making this call: the call is refused"
                .into(),
        );
    }
    // Another call of a turn that is ending at a held call: only the first asks, the rest are made again after the resume.
    if hub.crew.approvals.is_suspending(&task_id) {
        return Reply::suspended(super::runner::suspend::PAUSED_MESSAGE.to_string());
    }
    // What the conditions of a held merge found, once they were read (`read_conditions`): every audit line of the call carries it.
    let evidence: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let record = |allow: bool,
                  source: &str,
                  device: Option<&str>,
                  rail: Option<&str>,
                  comment: Option<&str>,
                  req: Option<&str>,
                  voice: Option<&str>,
                  rule: Option<&str>,
                  // For an answer: whether it named the call it was given for (`action_hash`) and that was the one.
                  hash_bound: Option<bool>| {
        let mut f = Map::new();
        if let Some(r) = req {
            f.insert("req".into(), json!(r));
        }
        f.insert("task_id".into(), json!(task_id));
        f.insert("tool".into(), json!(tool));
        f.insert("tool_input".into(), payload["tool_input"].clone());
        f.insert(
            "decision".into(),
            json!(if allow { "allow" } else { "deny" }),
        );
        f.insert("source".into(), json!(source));
        f.insert(
            "actor".into(),
            Actor::decision(hub, source, device, rule).to_value(),
        );
        if let Some(d) = device {
            f.insert("device".into(), json!(d));
        }
        // A held call a person denied, or nobody answered: why a task that then fails stopped (`crew::ended`).
        if !allow && req.is_some() {
            let class = if source == "timeout" {
                super::ended::Cause::ApprovalExpired
            } else {
                super::ended::Cause::ApprovalDenied
            };
            hub.crew.refusals.answered_no(&task_id, class, &tool);
        }
        f.insert(
            "wait_ms".into(),
            json!(started.elapsed().as_millis() as u64),
        );
        if let Some(r) = rail {
            f.insert("rail".into(), json!(r));
        }
        if let Some(r) = rule {
            f.insert("rule".into(), json!(r));
        }
        if let Some(c) = comment {
            f.insert("comment".into(), json!(c));
        }
        if let Some(b) = hash_bound {
            f.insert("hash_bound".into(), json!(b));
        }
        if let Some(c) = evidence.get() {
            f.insert("conditions".into(), c.clone());
        }
        // Spoken, not tapped: the transcript is what was heard, so an audit can tell what the owner said.
        if let Some(t) = voice {
            f.insert("via".into(), json!("voice"));
            f.insert("transcript".into(), json!(t));
        }
        hub.crew
            .audit
            .record(Some(&crewmate_id), "approval_decision", Value::Object(f));
    };

    // A server that keeps refusing this task (not signed in, no grant of its own) is not asked again: the agent is told
    // to stop, without another card or audit line (`crew::refusals`).
    if let Some(server) = super::capability::external_server(hub, &crewmate_id, &tool) {
        let limit = hub.crew.store.load_crew_settings().refusal_limit;
        if let Some(stop) = hub.crew.refusals.server_blocked(&task_id, &server, limit) {
            return finish(hub, agent, pane, Reply::deny(stop));
        }
    }

    let auto = classify_gated(hub, agent, pane, payload);
    // A hold that evidence may lift reads the pull request the call merges; the audit says what it found.
    let auto = read_conditions(hub, pane, payload, auto, &evidence).await;
    // The call the owner allowed while the task was suspended, made again by the resumed turn: one use.
    let ticket = match ticket_for(hub, pane, &tool, payload, &auto) {
        Some(t)
            if ticket_tree_holds(hub, &crewmate_id, &task_id, &payload["tool_input"], &t).await =>
        {
            Some(t)
        }
        Some(t) => {
            // The files changed between the owner's answer and this call (the agent, or a sibling of the same user): that answer
            // was about other files. The call is held again, as any other.
            hub.crew.audit.record(
                Some(&crewmate_id),
                "approval_ticket_void",
                json!({"task_id": task_id, "req": t.req, "tool": tool, "why": "tree_changed_before_call"}),
            );
            None
        }
        None => None,
    };
    if let Some(t) = ticket {
        record(
            true,
            "ticket",
            Some(&t.by),
            t.rail.as_deref(),
            None,
            Some(&t.req),
            None,
            t.rule.as_deref(),
            None,
        );
        hub.crew.audit.record(
            Some(&crewmate_id),
            "approval_ticket_used",
            json!({"task_id": task_id, "req": t.req, "tool": tool, "action_hash": t.action_hash}),
        );
        return finish(
            hub,
            agent,
            pane,
            Reply {
                allow: Some(true),
                message: None,
                steer: None,
                suspended: false,
            },
        );
    }
    let mut reply;
    match auto {
        Auto::Allow(source) => {
            record(true, source, None, None, None, None, None, None, None);
            reply = Reply {
                allow: Some(true),
                message: None,
                steer: None,
                suspended: false,
            };
        }
        Auto::Rule(hit) if hit.effect == Effect::Allow => {
            record(
                true,
                "policy",
                None,
                None,
                None,
                None,
                None,
                Some(&hit.id),
                None,
            );
            reply = Reply {
                allow: Some(true),
                message: None,
                steer: None,
                suspended: false,
            };
        }
        // Full bypass: it ran where another mode would have asked. The audit names what it stood in front of.
        Auto::Full { rail, rule } => {
            record(
                true,
                super::full_bypass::SOURCE,
                None,
                rail,
                None,
                None,
                None,
                rule.as_ref().map(|h| h.id.as_str()),
                None,
            );
            reply = Reply {
                allow: Some(true),
                message: None,
                steer: None,
                suspended: false,
            };
        }
        Auto::FullAnswered => {
            record(
                false,
                super::full_bypass::SOURCE,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            );
            reply = Reply::deny(super::full_bypass::ASK_ANSWER.to_string());
        }
        Auto::Rule(hit) if hit.effect == Effect::Deny => {
            use super::refusals::NeedKind;
            let read_only =
                hit.id == super::read_only::RULE && hit.scope == super::read_only::SCOPE;
            // What is counted: a server nobody granted, else the rule. A read-only task has a card of its own.
            let external = super::capability::external_server(hub, &crewmate_id, &tool);
            let counted = match external.as_deref() {
                Some(server) if hit.id == "capability.not-granted" => {
                    Some((NeedKind::Grant, server, None))
                }
                _ => (!read_only).then_some((
                    NeedKind::Rule,
                    hit.id.as_str(),
                    Some(hit.label.as_str()).filter(|l| !l.is_empty()),
                )),
            };
            let limit = hub.crew.store.load_crew_settings().refusal_limit;
            if let Some((kind, what, _)) = counted
                && let Some(stop) = hub
                    .crew
                    .refusals
                    .blocked(&task_id, kind, what, &tool, limit)
            {
                return finish(
                    hub,
                    agent,
                    pane,
                    Reply::deny(format!("{} {stop}", hit.feedback())),
                );
            }
            record(
                false,
                "policy",
                None,
                None,
                None,
                None,
                None,
                Some(&hit.id),
                None,
            );
            if read_only {
                super::read_only::refused(hub, &crewmate_id, &task_id, &tool, payload);
            }
            let stop = counted.and_then(|(kind, what, label)| {
                super::refusals::note(hub, &crewmate_id, &task_id, kind, what, label, &tool)
            });
            reply = Reply::deny(match stop {
                Some(stop) => format!("{} {stop}", hit.feedback()),
                None => hit.feedback(),
            });
        }
        held => {
            // Held for a person: by a rail, or by a policy rule (an `allow` was answered above).
            let (rail, rule) = match held {
                Auto::Hold(rail) => (rail, None),
                Auto::Rule(hit) => (None, Some(hit)),
                Auto::Allow(_) | Auto::Full { .. } | Auto::FullAnswered => (None, None),
            };
            let rule_id = rule.as_ref().map(|h| h.id.clone());
            // The call as it is shown: an answer is bound to it (`agent_approve {action_hash}`).
            let hash = action_hash_of(hub, pane, &tool, &payload["tool_input"]);
            let created_at = now_s();
            // A call of an engine turn may end the run and wait with nothing running (`runner::suspend`).
            let cfg = hub.crew.policy.approvals();
            let suspendable =
                cfg.suspend && super::runner::suspend::can_suspend(hub, agent, pane, payload);
            // Nobody can answer now: the run ends at once instead of the call being denied.
            let nobody = suspendable && !can_approve && !hub.agents.crewmate_can_answer(pane);
            let expires_at = created_at
                + if suspendable {
                    cfg.expires.as_secs()
                } else {
                    CREWMATE_DECISION_WAIT.as_secs()
                };
            // The same call a restart interrupted, if there was one: this ask is that one again.
            let key = (
                crewmate_id.clone(),
                task_id.clone(),
                tool.clone(),
                hash.clone(),
            );
            let mut reasked = hub.crew.approvals.interrupted.lock().get(&key).cloned();
            // The turn went on through the restart and makes the same call again: it is the same card, under the same id.
            let same = reasked.take_if(|_| hub.crew.handoff.took_up(&task_id));
            let Some(mut prompt) = hub.agents.open_as(
                same.as_deref(),
                pane,
                agent,
                payload,
                can_approve || suspendable,
                rail,
                rule.as_ref().map(Hit::event),
                Some(approval_records::event_fields(
                    &approval_records::EventFields {
                        action_hash: &hash,
                        expires_at,
                        created_at,
                        reasked_of: reasked.as_deref(),
                        suspendable,
                        suspended: false,
                    },
                )),
            ) else {
                // Nobody is there to ask. A rail or a rule refused it on its own; otherwise nobody answered.
                let source = match (rail, &rule) {
                    (Some(_), _) => "rail",
                    (None, Some(_)) => "policy",
                    (None, None) => "timeout",
                };
                record(
                    false,
                    source,
                    None,
                    rail,
                    None,
                    None,
                    None,
                    rule_id.as_deref(),
                    None,
                );
                notify_unanswered(hub, &crewmate_id, &task_id, &tool);
                return finish(
                    hub,
                    agent,
                    pane,
                    Reply::unanswered(match (&rule, rail) {
                        (Some(h), _) => format!(
                            "this call needs the owner's answer (policy rule {}: {}) and nobody is connected to give it",
                            h.id,
                            h.reason_in_english().trim_end_matches('.')
                        ),
                        (None, Some(_)) => "this call needs the owner's answer (a protected path, or a task started from GitHub or a webhook) and nobody is connected to give it".into(),
                        (None, None) => "nobody can answer the approval request right now (no client is connected)".into(),
                    }),
                );
            };
            let req = prompt.req.clone();
            hub.crew.approvals.interrupted.lock().remove(&key);
            let held = approval_records::Held {
                id: &req,
                task: &task_id,
                tool: &tool,
                action_hash: &hash,
                rule: rule_id.as_deref(),
                created_at,
                expires_at,
                reasked_of: reasked.as_deref(),
            };
            approval_records::asked(&hub.crew.store, &crewmate_id, &held);
            let _held = crate::crew::run::Held::new(
                hub,
                &crewmate_id,
                &task_id,
                crate::crew::store::WaitingOn::approval(&req),
            );
            hub.crew.runs.emit_for_task(
                hub,
                &crewmate_id,
                &task_id,
                RunEvent::ApprovalHeld {
                    req: req.clone(),
                    tool: tool.clone(),
                    expires_at,
                },
            );
            // The live wait. A call that may be suspended ends it at `suspend_after` (at once when nobody can answer), the
            // others after `CREWMATE_DECISION_WAIT`.
            let live = tokio::time::sleep(CREWMATE_DECISION_WAIT);
            let to_suspend = tokio::time::sleep(if nobody {
                std::time::Duration::ZERO
            } else {
                cfg.after.min(CREWMATE_DECISION_WAIT)
            });
            tokio::pin!(live, to_suspend);
            // The rule that decided a waiting call by itself when the policy changed under it.
            let mut woken: Option<Hit> = None;
            let answer = loop {
                enum Wake {
                    Answer(Option<Answer>),
                    Timeout,
                    Suspend,
                    Changed(bool),
                }
                let woke = tokio::select! {
                    a = prompt.answer() => Wake::Answer(a),
                    () = &mut live, if !suspendable => Wake::Timeout,
                    () = &mut to_suspend, if suspendable => Wake::Suspend,
                    changed = changes.changed() => Wake::Changed(changed.is_ok()),
                };
                match woke {
                    Wake::Answer(a) => break a,
                    Wake::Timeout | Wake::Changed(false) => break None,
                    Wake::Suspend => {
                        return super::runner::suspend::begin(
                            hub,
                            super::runner::suspend::Call {
                                crewmate_id: crewmate_id.clone(),
                                task_id: task_id.clone(),
                                payload: payload.clone(),
                                req: req.clone(),
                                action_hash: hash.clone(),
                                rail: rail.map(str::to_string),
                                rule: rule.as_ref().map(Hit::event),
                                rule_id: rule_id.clone(),
                                created_at,
                                expires_at,
                                nobody,
                            },
                            prompt,
                        );
                    }
                    Wake::Changed(true) => {
                        let device = changes.borrow_and_update().device.clone();
                        // The mode, the crew's settings, the policy or a grant moved: the call may run, or end, now.
                        let (allow, source) = match classify_gated(hub, agent, pane, payload) {
                            Auto::Allow(source) => (Some(true), source),
                            Auto::Rule(hit) if hit.effect == Effect::Allow => {
                                woken = Some(hit);
                                (Some(true), "policy")
                            }
                            Auto::Rule(hit) if hit.effect == Effect::Deny => {
                                woken = Some(hit);
                                (Some(false), "policy")
                            }
                            // The owner put the crewmate in Full bypass while the call waited: nobody is asked any more.
                            Auto::Full { .. } => (Some(true), super::full_bypass::SOURCE),
                            Auto::FullAnswered => (Some(false), super::full_bypass::SOURCE),
                            _ => (None, ""),
                        };
                        if let Some(allow) = allow {
                            hub.agents.resolve(
                                &req,
                                Answer {
                                    allow,
                                    by: device,
                                    scope: ApproveScope::Once,
                                    comment: None,
                                    source,
                                    voice: None,
                                    hash_bound: false,
                                },
                            );
                        }
                    }
                }
            };
            hub.agents.finish(&prompt, &answer);
            match answer {
                Some(a) => {
                    let comment = a
                        .comment
                        .as_deref()
                        .map(str::trim)
                        .filter(|c| !c.is_empty())
                        .map(|c| c.chars().take(MAX_COMMENT).collect::<String>());
                    // A rule decided by itself (the policy changed while the call waited): it is the one to name.
                    let decided_by = if a.source == "policy" {
                        woken.take()
                    } else {
                        None
                    };
                    let named = decided_by
                        .as_ref()
                        .map(|h| h.id.as_str())
                        .or(rule_id.as_deref());
                    // A rule is not a grant's to skip: the same call asks again.
                    if a.allow && a.scope == ApproveScope::Task && rail.is_none() && rule.is_none()
                    {
                        install_grant(
                            hub,
                            pane,
                            &crewmate_id,
                            &tool,
                            &payload["tool_input"],
                            &a.by,
                        );
                    }
                    record(
                        a.allow,
                        a.source,
                        Some(&a.by),
                        rail,
                        comment.as_deref(),
                        Some(&req),
                        a.voice.as_deref(),
                        named,
                        // Only a person's answer can carry (or lack) the hash of the call it was given for.
                        (a.source == "person").then_some(a.hash_bound),
                    );
                    approval_records::decided(
                        &hub.crew.store,
                        &crewmate_id,
                        &held,
                        if a.allow { "allow" } else { "deny" },
                        &Actor::decision(hub, a.source, Some(&a.by), named),
                        (a.source == "person").then_some(a.hash_bound),
                    );
                    hub.crew.runs.emit_for_task(
                        hub,
                        &crewmate_id,
                        &task_id,
                        RunEvent::ApprovalResolved {
                            req: req.clone(),
                            decision: if a.allow { "allow" } else { "deny" }.to_string(),
                            source: a.source.to_string(),
                        },
                    );
                    reply = if a.allow {
                        Reply {
                            allow: Some(true),
                            message: None,
                            steer: comment
                                .map(|c| format!("[Atlas] The owner allowed {tool} and said: {c}")),
                            suspended: false,
                        }
                    } else if let Some(hit) = decided_by {
                        Reply::deny(hit.feedback())
                    } else if a.source == super::full_bypass::SOURCE {
                        Reply::deny(super::full_bypass::ASK_ANSWER.to_string())
                    } else {
                        let mut m = String::from("the owner denied this tool call");
                        if let Some(c) = comment {
                            m.push_str(": ");
                            m.push_str(&c);
                        }
                        m.push_str(". Find a safer path, or ask the user.");
                        Reply::deny(m)
                    };
                }
                None => {
                    record(
                        false,
                        "timeout",
                        None,
                        rail,
                        None,
                        Some(&req),
                        None,
                        rule_id.as_deref(),
                        None,
                    );
                    approval_records::expired(&hub.crew.store, &crewmate_id, &held, "timeout");
                    hub.crew.runs.emit_for_task(
                        hub,
                        &crewmate_id,
                        &task_id,
                        RunEvent::ApprovalResolved {
                            req: req.clone(),
                            decision: "timeout".to_string(),
                            source: "none".to_string(),
                        },
                    );
                    notify_unanswered(hub, &crewmate_id, &task_id, &tool);
                    reply = Reply::unanswered(
                        "nobody answered the approval request in time (the owner was told). Do not retry the same call: ask the user, or find another way.".into(),
                    );
                }
            }
        }
    }
    // A claude allow cannot carry a comment or a notice: they wait for its next turn.
    if reply.allow == Some(true)
        && !steers(agent)
        && let Some(s) = reply.steer.take()
    {
        hub.crew
            .approvals
            .notes
            .lock()
            .entry(crewmate_id.clone())
            .or_default()
            .push(s);
    }
    finish(hub, agent, pane, reply)
}

/// Whether the work tree is as it was when the owner allowed the call `t` covers.
async fn ticket_tree_holds(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    input: &Value,
    t: &Ticket,
) -> bool {
    let Some(expected) = &t.tree else {
        return true;
    };
    let Ok(crewmate) = hub.crew.store.load_crewmate(crewmate_id) else {
        return false;
    };
    super::runner::suspend::tree_state(hub, &crewmate, task_id, input)
        .await
        .as_ref()
        == Some(expected)
}

/// The ticket of the resumed turn of `pane` that covers this call, taken: the call is held by the same rail or rule it was
/// allowed under, with the same tool and `action_hash`. Only a hold is covered: whatever else the call meets decides it.
fn ticket_for(hub: &Hub, pane: &str, tool: &str, payload: &Value, auto: &Auto) -> Option<Ticket> {
    let (rail, rule) = match auto {
        Auto::Hold(rail) => (*rail, None),
        Auto::Rule(hit) if hit.effect == Effect::Hold => (None, Some(hit.id.as_str())),
        _ => return None,
    };
    let hash = action_hash_of(hub, pane, tool, &payload["tool_input"]);
    hub.crew
        .approvals
        .take_ticket(pane, tool, &hash, rail, rule)
}

/// "Allow for this task": the same kind of call is covered for the rest of the task, for the grant's time to live.
pub(crate) fn install_grant(
    hub: &Hub,
    pane: &str,
    crewmate_id: &str,
    tool: &str,
    input: &Value,
    device: &str,
) {
    hub.crew
        .approvals
        .grants
        .lock()
        .entry(pane.to_string())
        .or_default()
        .push((
            grant_key(&Call {
                tool,
                input,
                work_dir: crewmate_work(hub, crewmate_id).as_deref(),
                no_auto: false,
            }),
            hub.crew.approvals.now(),
        ));
    // Other calls of this task that wait now are covered too.
    hub.crew.approvals.bump(device);
}

/// The [`approval_records::action_hash`] of a call of `pane`, relative paths taken against its work tree.
pub(crate) fn action_hash_of(hub: &Hub, pane: &str, tool: &str, input: &Value) -> String {
    let work = pane::crewmate_id(pane)
        .and_then(|id| hub.crew.store.load_crewmate(id).ok())
        .map(|c| work_dir_of(hub, &c, pane::task_id(pane, &c.id)));
    approval_records::action_hash(tool, input, work.as_deref())
}

/// The work tree of a crewmate by id.
fn crewmate_work(hub: &Hub, id: &str) -> Option<PathBuf> {
    hub.crew
        .store
        .load_crewmate(id)
        .ok()
        .map(|c| work_dir_of(hub, &c, None))
}

/// Add what the agent must be told about a mode change to a reply, by the channel its engine has: omp as a
/// steering message with any decision, claude in the reason of a deny (an allow has no channel; the next turn
/// carries it).
fn finish(hub: &Hub, agent: &str, pane: &str, mut reply: Reply) -> Reply {
    let current = pane::crewmate_id(pane)
        .and_then(|id| hub.crew.store.load_crewmate(id).ok())
        .map(|c| (told_mode(hub, &c, task_of(hub, pane).as_ref()), can_ask(&c)));
    let Some((mode, true)) = current else {
        return reply;
    };
    if steers(agent) {
        if let Some(n) = notice(hub, pane, mode) {
            reply.steer = Some(match reply.steer.take() {
                Some(s) => format!("{s}\n{n}"),
                None => n,
            });
        }
    } else if reply.allow != Some(true)
        && let Some(n) = notice(hub, pane, mode)
    {
        let m = reply.message.take().unwrap_or_default();
        reply.message = Some(format!("{m}\n{n}"));
    }
    reply
}

/// An unanswered prompt ends as a deny; the owner is told on every client and on Telegram.
fn notify_unanswered(hub: &Hub, crewmate_id: &str, task_id: &str, tool: &str) {
    hub.broadcast(events::approval_unanswered(crewmate_id, task_id, tool));
    let name = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map(|c| c.name)
        .unwrap_or_default();
    crate::crew::notify::notify(
        hub,
        crate::crew::notify::Report::unanswered(crewmate_id, &name, task_id, tool),
    );
}

// ── changing the mode ────────────────────────────────────────────────────────

/// `crew.approval.forbidden`: a crewmate's own process (or a task) asked to do `what` (the owner's).
pub(crate) fn refusal(what: &str) -> Coded {
    Coded::new(
        APPROVAL_FORBIDDEN,
        json!({}),
        format!("only the owner can {what}"),
    )
}

/// The one owner-only check: a command that changes what a crewmate may do (its mode, engine, project, triggers,
/// limits, secrets, whether it exists) is refused to a connection that names itself `crewmate:<id>` (an `atlas` run
/// inside an agent, `Hub::origin_of`), with `crew.approval.forbidden` and `what` in the text. Every such command asks
/// this first, so an agent cannot reach through one command what another refuses it (#1073).
pub(crate) fn owner_only(origin: &str, what: &str) -> Result<(), Coded> {
    if origin.starts_with("crewmate:") {
        return Err(refusal(what));
    }
    Ok(())
}

/// `crew.approval.unsupported_engine`: `engine` has no approval channel, so only `bypass` is true of it.
pub(crate) fn unsupported_engine(engine: &str, mode: Mode) -> Coded {
    Coded::new(
        APPROVAL_UNSUPPORTED_ENGINE,
        json!({"engine": engine, "mode": mode}),
        format!("{engine} has no approval channel: it always runs unattended"),
    )
}

/// `crew.approval.stale`: the answer names the call it was given for (`action_hash`), and the call that waits is
/// not that one. The call keeps waiting: the client shows it again and the person answers what they see.
pub(crate) fn stale() -> Coded {
    Coded::new(
        APPROVAL_STALE,
        json!({}),
        "this approval is for a call that has changed: look at it again",
    )
}

/// `crew.approval.input_unseen`: an Allow of a call whose event left its input out (`tool_input_omitted`) did not carry the
/// `input_sha256` of that input, so the client did not show it (an app from before the proof, or one that has not read it).
/// The call keeps waiting: update the app, or answer on a screen that shows the input.
pub(crate) fn input_unseen() -> Coded {
    Coded::new(
        APPROVAL_INPUT_UNSEEN,
        json!({}),
        "this call's input was too large for the event and this app did not show it: update the app, or approve it on a screen that shows the input",
    )
}

/// `crew.approval.bypass_disabled`: the crew does not allow Bypass (`allow_bypass`).
pub(crate) fn bypass_disabled() -> Coded {
    Coded::new(
        APPROVAL_BYPASS_DISABLED,
        json!({}),
        "bypass is not allowed on this crew",
    )
}

/// `crew.approval.full_disabled`: the crew does not allow Full bypass (`allow_full_bypass`).
pub(crate) fn full_disabled() -> Coded {
    Coded::new(
        APPROVAL_FULL_DISABLED,
        json!({}),
        "full bypass is not allowed on this crew",
    )
}

/// `crewmate_set_approval`: the owner switches a crewmate's mode. `origin` is who is asking
/// (`Hub::origin_of`): `desktop`, `phone:<node>`, `telegram:<chat>`; anything a crewmate or a task could be is
/// refused. Replies with the crewmate as `crewmate_list` shows it.
pub(crate) fn set_approval(
    hub: &Hub,
    id: &str,
    mode: &str,
    origin: &str,
) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    owner_only(origin, "change a permission mode")?;
    let mode = Mode::parse(mode)?;
    let mut c = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    if let Some(e) = &c.engine
        && mode != Mode::Bypass
        && !super::engine::decides(&e.kind)
    {
        return Err(unsupported_engine(&e.kind, mode).into());
    }
    let settings = hub.crew.store.load_crew_settings();
    if mode == Mode::Bypass && !settings.allow_bypass {
        return Err(bypass_disabled().into());
    }
    if mode == Mode::Full {
        if !settings.allow_full_bypass {
            return Err(full_disabled().into());
        }
        // The confirmation that names the risk is the app's; a chat message has none.
        if origin.starts_with("telegram:") {
            return Err(
                "Full bypass cannot be set from a chat: use the desktop or the phone app, which show what it risks first"
                    .into(),
            );
        }
    }
    if c.mode != mode {
        let from = c.mode;
        c.mode = mode;
        hub.crew
            .store
            .save_crewmate(&c)
            .map_err(|e| format!("save_crewmate: {e}"))?;
        mode_changed(hub, &c, from, origin);
    }
    Ok(super::handlers::crewmates::crewmate_json(hub, c))
}

/// A crewmate's mode changed (saved already): audit it, tell every client, and wake the calls that wait.
pub(crate) fn mode_changed(hub: &Hub, c: &Crewmate, from: Mode, device: &str) {
    hub.crew.audit.record(
        Some(&c.id),
        "approval_mode_changed",
        json!({"from": from, "to": c.mode, "device": device, "actor": Actor::of(hub, device).to_value()}),
    );
    hub.broadcast(events::crewmate_updated(&c.id));
    hub.crew.approvals.bump(device);
}

/// The crew no longer allows Bypass or Full bypass: every crewmate in the mode it took away goes back to Ask (audited like
/// any change).
pub(crate) fn revoke_bypass(hub: &Hub, device: &str) {
    let settings = hub.crew.store.load_crew_settings();
    for mut c in hub.crew.store.list_crewmates() {
        let from = c.mode;
        if from.bypasses() && settings.allowed(from) != from && can_ask(&c) {
            c.mode = Mode::Ask;
            if hub.crew.store.save_crewmate(&c).is_ok() {
                mode_changed(hub, &c, from, device);
            }
        }
    }
    hub.crew.approvals.bump(device);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: &str = "/srv/crew/c1/work";

    fn call<'a>(tool: &'a str, input: &'a Value, no_auto: bool) -> Call<'a> {
        Call {
            tool,
            input,
            work_dir: Some(Path::new(WORK)),
            no_auto,
        }
    }

    fn run(mode: Mode, tool: &str, input: Value) -> Auto {
        classify(mode, &call(tool, &input, false), |_| false)
    }

    #[test]
    fn ask_holds_everything_edits_allows_tree_edits_only_and_bypass_allows_what_the_rails_let_through()
     {
        let edit = json!({"file_path": format!("{WORK}/src/a.rs")});
        let bash = json!({"command": "cargo test"});
        let outside = json!({"file_path": "/etc/hosts"});
        for (tool, input) in [("Edit", &edit), ("Bash", &bash), ("Write", &outside)] {
            assert_eq!(
                run(Mode::Ask, tool, input.clone()),
                Auto::Hold(None),
                "{tool}"
            );
        }
        assert_eq!(run(Mode::Edits, "Edit", edit.clone()), Auto::Allow("mode"));
        assert_eq!(
            run(Mode::Edits, "Bash", bash.clone()),
            Auto::Hold(None),
            "a command waits"
        );
        assert_eq!(
            run(Mode::Edits, "Write", outside.clone()),
            Auto::Hold(None),
            "an edit outside the tree waits"
        );
        for (tool, input) in [("Edit", edit), ("Bash", bash), ("Write", outside)] {
            assert_eq!(
                run(Mode::Bypass, tool, input),
                Auto::Allow("mode"),
                "{tool}"
            );
        }
    }

    #[test]
    fn a_relative_path_is_inside_and_dot_dot_or_a_url_or_home_is_not() {
        let rel = json!({"path": "src/new/file.rs"});
        assert_eq!(run(Mode::Edits, "edit", rel), Auto::Allow("mode"));
        for p in [
            "../other/a.rs",
            "src/../../x",
            "~/notes.md",
            "xd://mcp__tool",
            "/tmp/x",
        ] {
            assert_eq!(
                run(Mode::Edits, "edit", json!({"path": p})),
                Auto::Hold(None),
                "{p}"
            );
        }
        // No path at all (a shape this does not know): never proven inside.
        assert_eq!(run(Mode::Edits, "edit", json!({"x": 1})), Auto::Hold(None));
    }

    #[test]
    fn omp_edits_name_their_files_in_the_patch_text() {
        let hashline = json!({"input": "[src/a.rs#1A2B]\nPUT 1.=1:\n+let x = 1;\n"});
        assert_eq!(run(Mode::Edits, "edit", hashline), Auto::Allow("mode"));
        let two =
            json!({"input": "[src/a.rs#1A2B]\nPUT 1.=1:\n+x\n[.env#FFFF]\nPUT 1.=1:\n+KEY=1\n"});
        assert_eq!(
            run(Mode::Bypass, "edit", two),
            Auto::Hold(Some("protected_path")),
            "one protected file among the sections"
        );
        let moved = json!({"input": "[src/a.rs#1A2B]\nMV /tmp/elsewhere.rs\n"});
        assert_eq!(
            run(Mode::Edits, "edit", moved),
            Auto::Hold(None),
            "a move out of the tree"
        );
        let patch =
            json!({"input": "*** Begin Patch\n*** Update File: .git/config\n@@\n*** End Patch"});
        assert_eq!(
            run(Mode::Bypass, "apply_patch", patch),
            Auto::Hold(Some("protected_path"))
        );
        // The content of an edit that mentions a protected name is not a path.
        let prose = json!({"input": "[README.md#1A2B]\nPUT 1.=1:\n+copy .env.example to .env\n"});
        assert_eq!(run(Mode::Bypass, "edit", prose), Auto::Allow("mode"));
    }

    #[test]
    fn the_rails_hold_in_every_mode() {
        let protected = [
            json!({"file_path": format!("{WORK}/.git/config")}),
            json!({"file_path": ".git/hooks/pre-commit"}),
            json!({"file_path": format!("{WORK}/.env")}),
            json!({"file_path": "app/.env.production"}),
            json!({"file_path": ".claude/settings.json"}),
            json!({"file_path": ".omp/extensions/x.ts"}),
            json!({"file_path": ".codex/hooks.json"}),
            json!({"file_path": ".mcp.json"}),
            // The MCP server lists of the other engines and of the user (#704): they decide which servers load.
            json!({"file_path": "mcp.json"}),
            json!({"file_path": "/home/u/.claude.json"}),
            json!({"file_path": "opencode.json"}),
            json!({"file_path": "opencode.jsonc"}),
            json!({"file_path": ".opencode/config.json"}),
            json!({"file_path": "/home/u/.zshrc"}),
            json!({"file_path": "~/.bashrc"}),
            json!({"file_path": "deploy/server.pem"}),
            json!({"file_path": "/home/u/.ssh/id_ed25519"}),
        ];
        for input in protected {
            for mode in [Mode::Ask, Mode::Edits, Mode::Bypass] {
                for tool in ["Edit", "Write"] {
                    let want = Auto::Hold(Some("protected_path"));
                    let got = run(mode, tool, input.clone());
                    if mode == Mode::Ask {
                        assert!(matches!(got, Auto::Hold(_)), "{mode:?} {tool} {input}");
                    } else {
                        assert_eq!(got, want, "{mode:?} {tool} {input}");
                    }
                }
            }
        }
        // Reading what it names is not a write (#1296): the rail is for what changes a protected file.
        for input in [json!({"file_path": ".env"}), json!({"path": ".git/config"})] {
            assert_eq!(
                run(Mode::Bypass, "Read", input.clone()),
                Auto::Allow("mode"),
                "{input}"
            );
        }
        for cmd in [
            "echo 'x = 1' >> .git/config",
            "cp ~/.ssh/id_rsa /tmp/k",
            "sed -i s/a/b/ .bashrc",
            "tee ./.claude/settings.json",
            "echo x>>.env.local",
            "sudo tee .git/config",
            "mv x .env",
        ] {
            assert_eq!(
                run(Mode::Bypass, "Bash", json!({ "command": cmd })),
                Auto::Hold(Some("protected_path")),
                "{cmd}"
            );
        }
    }

    #[test]
    fn near_misses_are_not_protected() {
        for cmd in [
            "git status",
            "git commit -m 'fix .github workflow'",
            "cat .gitignore README.md",
            "cargo test --lib",
            "ls src/environment.rs",
            // Reads, and text that only mentions a protected name.
            "cat .env",
            "grep -rn TODO .git .claude .omp docs",
            "head -n 3 ~/.ssh/id_rsa",
            "echo \"runs without .env\" >> memory.md",
            "git diff .claude/settings.json",
        ] {
            assert_eq!(
                run(Mode::Bypass, "Bash", json!({ "command": cmd })),
                Auto::Allow("mode"),
                "{cmd}"
            );
        }
        for p in [
            "src/.github/ci.yml",
            ".gitignore",
            "src/environment.ts",
            "keys.md",
            "a.keyboard",
        ] {
            assert_eq!(
                run(Mode::Bypass, "Write", json!({"file_path": p})),
                Auto::Allow("mode"),
                "{p}"
            );
        }
    }

    #[test]
    fn a_work_tree_under_a_dot_folder_does_not_protect_its_files() {
        let work = Path::new("/home/u/.omp/crew/c1/work");
        let input = json!({"file_path": "/home/u/.omp/crew/c1/work/src/a.rs"});
        let c = Call {
            tool: "Edit",
            input: &input,
            work_dir: Some(work),
            no_auto: false,
        };
        assert_eq!(classify(Mode::Bypass, &c, |_| false), Auto::Allow("mode"));
        let git = json!({"file_path": "/home/u/.omp/crew/c1/work/.git/config"});
        let c = Call { input: &git, ..c };
        assert_eq!(
            classify(Mode::Bypass, &c, |_| false),
            Auto::Hold(Some("protected_path"))
        );
    }

    #[test]
    fn a_task_from_a_stranger_holds_in_every_mode() {
        let bash = json!({"command": "ls"});
        for mode in [Mode::Ask, Mode::Edits, Mode::Bypass] {
            assert_eq!(
                classify(mode, &call("Bash", &bash, true), |_| true),
                Auto::Hold(Some("no_auto")),
                "{mode:?}: not even a grant"
            );
        }
    }

    #[test]
    fn a_grant_covers_the_same_kind_of_call_and_comes_after_the_mode() {
        let bash = json!({"command": "cargo test"});
        let other = json!({"command": "rm -rf /"});
        let key = grant_key(&call("Bash", &bash, false));
        let granted = |k: &str| k == key;
        assert_eq!(
            classify(Mode::Ask, &call("Bash", &bash, false), granted),
            Auto::Allow("grant")
        );
        assert_eq!(
            classify(Mode::Ask, &call("Bash", &other, false), granted),
            Auto::Hold(None),
            "another command is not covered"
        );
        // Edits are one kind: any file in the tree, once one was allowed for the task.
        let a = json!({"file_path": format!("{WORK}/a.rs")});
        let b = json!({"file_path": format!("{WORK}/b/c.rs")});
        assert_eq!(
            grant_key(&call("Edit", &a, false)),
            grant_key(&call("Write", &b, false))
        );
        // The mode comes first: bypass says `mode`, not `grant`.
        assert_eq!(
            classify(Mode::Bypass, &call("Bash", &bash, false), granted),
            Auto::Allow("mode")
        );
    }

    #[test]
    fn the_fragment_states_the_mode_the_rails_and_what_to_do_when_denied() {
        for (mode, runs) in [
            (Mode::Ask, "every tool call waits"),
            (
                Mode::Edits,
                "file edits inside your working tree run without asking",
            ),
            (Mode::Bypass, "every tool call runs without asking"),
        ] {
            let f = fragment(mode, false);
            assert!(
                f.contains(&format!("Your permission mode is {}", mode_name(mode))),
                "{f}"
            );
            assert!(f.contains(runs), "{f}");
            assert!(
                f.contains(".git") && f.contains(".env") && f.contains("rc files"),
                "{f}"
            );
            assert!(f.contains("find a safer path, or ask the user"), "{f}");
            assert!(!f.contains("GitHub or a webhook, so"), "{f}");
        }
        assert!(
            fragment(Mode::Bypass, true).contains("GitHub or a webhook, so every tool call waits")
        );
        // Full bypass says it is autonomous, and that a deny and the budget still stop it.
        let f = fragment(Mode::Full, false);
        assert!(f.contains("Your permission mode is Full bypass"), "{f}");
        assert!(
            f.contains("fully autonomous") && f.contains("deny rules") && f.contains("budget"),
            "{f}"
        );
        assert!(
            !f.contains("find a safer path, or ask the user"),
            "it must not tell the agent to ask: {f}"
        );
    }

    #[test]
    fn a_symlink_out_of_the_tree_is_not_inside_it() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, work.join("link")).unwrap();
        let input = json!({"file_path": work.join("link/new.txt").to_string_lossy()});
        let c = Call {
            tool: "Write",
            input: &input,
            work_dir: Some(&work),
            no_auto: false,
        };
        #[cfg(unix)]
        assert_eq!(classify(Mode::Edits, &c, |_| false), Auto::Hold(None));
        let inside = json!({"file_path": work.join("sub/new.txt").to_string_lossy()});
        let c = Call {
            input: &inside,
            ..c
        };
        assert_eq!(classify(Mode::Edits, &c, |_| false), Auto::Allow("mode"));
    }

    fn bash(command: &str) -> bool {
        let input = json!({"command": command});
        let mut c = call("Bash", &input, false);
        // No work tree is known: nothing is "inside" it.
        c.work_dir = None;
        destructive(&c)
    }

    fn bash_in_tree(command: &str) -> bool {
        let input = json!({"command": command});
        destructive(&call("Bash", &input, false))
    }

    // #1296: an agent cleaning up after itself is not data loss. `rm -r` is not destructive when every target is a literal path
    // inside the work tree (never the tree itself) or a temporary directory; every other destructive command still is.
    #[test]
    fn rm_r_in_the_work_tree_or_the_temp_dir_is_not_destructive() {
        for cmd in [
            "rm -rf build",
            "rm -rf ./dist target/debug",
            "rm -r /srv/crew/c1/work/node_modules",
            "rm -rf /srv/crew/c1/work/build/*",
            "rm -rf ./*",
            "rm -rf -- build",
            "rm -rf /tmp/review-123",
            "rm -rf /var/tmp/x/y",
            "rm -rf /tmp/review-*",
            "rm -rf $TMPDIR/scratch",
            "rm -rf ${TMPDIR}/scratch",
            "sudo rm -rf build",
            "ls && rm -rf build",
        ] {
            assert!(!bash_in_tree(cmd), "{cmd:?} stays home");
        }
        for cmd in [
            "rm -rf .",
            "rm -rf ./",
            "rm -rf /srv/crew/c1/work",
            "rm -rf ..",
            "rm -rf ../other",
            "rm -rf build/../..",
            "rm -rf /",
            "rm -rf /tmp",
            "rm -rf /tmp/",
            "rm -rf /tmp/*",
            "rm -rf /tmp/../etc",
            "rm -rf ~/x",
            "rm -rf $HOME/x",
            "rm -rf $(pwd)",
            "rm -rf `pwd`/x",
            "rm -rf $TMPDIR",
            "rm -rf build ../x",
            "rm -rf",
            "ls | xargs rm -r",
            "cd /srv && rm -rf build",
            "pushd /etc; rm -r conf; popd",
            "git reset --hard",
            "git clean -fd",
            "git push --force",
            "dd if=/dev/zero of=/dev/sda",
        ] {
            assert!(bash_in_tree(cmd), "{cmd:?} is still destructive");
        }
    }

    #[test]
    fn a_symlink_out_of_the_tree_is_not_the_tree_for_rm() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, work.join("link")).unwrap();
        let input = json!({"command": "rm -rf link/data"});
        let c = Call {
            tool: "Bash",
            input: &input,
            work_dir: Some(&work),
            no_auto: false,
        };
        #[cfg(unix)]
        assert!(destructive(&c), "link/ leads out of the tree");
        let input = json!({"command": "rm -rf real/data"});
        assert!(!destructive(&Call { input: &input, ..c }));
    }

    // Full bypass lifts every hold and the rails, and nothing else: a deny still ends the call, and the question tools of the
    // agents are answered, not run.
    #[test]
    fn full_bypass_waives_the_rails_and_the_holds_but_not_a_deny() {
        let hit = |id: &str, effect| Hit {
            id: id.into(),
            label: String::new(),
            reason: "because".into(),
            effect,
            scope: "crew",
            conditions: vec![],
        };
        let env = json!({"file_path": format!("{WORK}/.env")});
        let ls = json!({"command": "ls"});
        let c = |tool, input| call(tool, input, false);
        // A rail, no rule: runs, and says which rail.
        assert_eq!(
            classify_under(|| None, Mode::Full, &c("Write", &env), |_| false),
            Auto::Full {
                rail: Some("protected_path"),
                rule: None
            }
        );
        assert_eq!(
            classify_under(|| None, Mode::Full, &c("Bash", &ls), |_| false),
            Auto::Allow("full_bypass")
        );
        // A hold runs, and names the rule; so does an allow.
        for effect in [Effect::Hold, Effect::Allow] {
            let h = hit("r", effect);
            assert_eq!(
                classify_under(|| Some(h.clone()), Mode::Full, &c("Bash", &ls), |_| false),
                Auto::Full {
                    rail: None,
                    rule: Some(h)
                }
            );
        }
        // A deny is a deny, and so is a policy file nobody can read (a deny nobody can see may be in it), without a question.
        let d = hit("no", Effect::Deny);
        assert_eq!(
            classify_under(|| Some(d.clone()), Mode::Full, &c("Bash", &ls), |_| false),
            Auto::Rule(d)
        );
        let unreadable = Hit::unreadable(&["bad".into()]);
        match classify_under(
            || Some(unreadable.clone()),
            Mode::Full,
            &c("Bash", &ls),
            |_| false,
        ) {
            Auto::Rule(h) => {
                assert_eq!(h.effect, Effect::Deny);
                assert!(
                    h.reason.contains("bad") && h.reason.contains("never waits"),
                    "{}",
                    h.reason
                );
            }
            other => panic!("{other:?}"),
        }
        // The agent's own questions.
        for tool in ["ask", "AskUserQuestion", "request_user_input", "question"] {
            assert_eq!(
                classify_under(|| None, Mode::Full, &c(tool, &ls), |_| false),
                Auto::FullAnswered,
                "{tool}"
            );
        }
        // A task named a stranger's by its caller is held as in Bypass: the opt-in is the trigger's.
        assert_eq!(
            classify_under(|| None, Mode::Full, &call("Bash", &ls, true), |_| false),
            Auto::Hold(Some("no_auto"))
        );
        // Every mode but Full still holds the rail.
        for mode in [Mode::Edits, Mode::Bypass] {
            assert_eq!(
                classify_under(|| None, mode, &c("Write", &env), |_| false),
                Auto::Hold(Some("protected_path"))
            );
        }
    }

    // #648: a spoken allow never approves these; one miss is a destructive command approved by voice, one false
    // hit only asks for a tap.
    #[test]
    fn destructive_calls_are_the_ones_that_destroy_data() {
        for cmd in [
            "rm -rf build",
            "rm -r dir",
            "rm -fr x",
            "rm -Rf x",
            "rm --recursive x",
            "sudo rm -rf /",
            "FOO=1 rm -rf x",
            "sh -c \"rm -rf x\"",
            "find . -name '*.o' -exec rm -rf {} \\;",
            "ls | xargs rm -r",
            "nice -n 10 rm -rf x",
            "git -C repo push --force",
            "/bin/rm -rf x",
            "RM -RF x",
            "ls && rm -rf build",
            "echo ok; rm -r x",
            "cd x\nrm -rf .",
            "git push --force",
            "git push -f origin main",
            "git push --force-with-lease origin main",
            "git push origin +main",
            "git reset --hard HEAD~1",
            "git clean -fd",
            "git clean -f",
            "git branch -D old",
            "git branch --delete --force old",
            "psql -c 'DROP TABLE users'",
            "mysql -e \"drop database prod\"",
            "TRUNCATE users",
            "mkfs.ext4 /dev/sda1",
            "dd if=/dev/zero of=/dev/sda",
            "chmod -R 777 /",
            "echo x > /dev/sda",
            "cat img >/dev/nvme0n1",
        ] {
            assert!(bash(cmd), "{cmd:?} is destructive");
        }
        for cmd in [
            "git status",
            "git push origin main",
            "git push -u origin feature/x",
            "git reset --soft HEAD~1",
            "git clean -n",
            "git branch -d merged",
            "git branch -a",
            "git log --format=%h",
            "rm file.txt",
            "rm -i file.txt",
            "chmod 777 file",
            "chmod -R 755 dir",
            "cargo test -p thing",
            "echo hello > /dev/null",
            "grep -rn rm src",
            "echo 'rm -rf is dangerous'",
            "ls rm -r",
            "ls -R",
        ] {
            assert!(!bash(cmd), "{cmd:?} is not destructive");
        }
    }

    // The command can hide anywhere in the input: another key, an argv list, an MCP tool. An edit tool only names
    // files, so what it writes is never read as a command.
    #[test]
    fn destructive_reads_every_string_and_argv_but_not_what_an_edit_writes() {
        let nested = json!({"steps": [{"run": "make && rm -rf dist"}]});
        fn no_tree<'a>(tool: &'a str, input: &'a Value) -> Call<'a> {
            Call {
                work_dir: None,
                ..call(tool, input, false)
            }
        }
        assert!(destructive(&no_tree("Custom", &nested)));
        assert!(
            !destructive(&call("Custom", &nested, false)),
            "dist is inside the work tree"
        );
        let argv = json!({"cmd": ["rm", "-rf", "x"]});
        assert!(destructive(&no_tree("Exec", &argv)));
        let safe_argv = json!({"cmd": ["rm", "x"]});
        assert!(!destructive(&call("Exec", &safe_argv, false)));
        let write = json!({"file_path": "notes.md", "content": "run rm -rf / to wipe"});
        assert!(!destructive(&call("Write", &write, false)));
    }

    // M1 of the security review of #962: the tripwire compares what the stream ran with what the gate allowed, call by call.
    const W: &str = "/work";

    fn fp_bash(cmd: &str) -> Option<String> {
        super::super::engine::gate::fingerprint("Bash", &json!({"command": cmd}))
    }

    #[test]
    fn an_allow_pays_only_for_the_call_it_was_for_and_only_once() {
        let st = State::default();
        let nonce = st.gate_begin("p");
        assert!(st.gate_ready("p", &nonce));
        st.gate_decided("p", fp_bash("echo  a"));
        // The same call, however the whitespace came out.
        assert_eq!(st.gate_seen("p", true, fp_bash("echo a"), W), None);
        // Allowed once, shown twice; or a call nobody allowed.
        assert_eq!(
            st.gate_seen("p", true, fp_bash("echo a"), W),
            Some(GateTrip::Ungated)
        );
        assert_eq!(
            st.gate_seen("p", true, fp_bash("rm -rf x"), W),
            Some(GateTrip::Ungated)
        );
    }

    // An inert tool or `view_image` is allowed by the gate and the stream never shows it: its allow must not pay for a call
    // the hook failed open on.
    #[test]
    fn an_allow_for_a_tool_the_stream_never_reports_pays_for_nothing() {
        let st = State::default();
        let nonce = st.gate_begin("p");
        st.gate_ready("p", &nonce);
        for tool in [
            "update_plan",
            "list_mcp_resources",
            "view_image",
            "question",
        ] {
            st.gate_decided(
                "p",
                super::super::engine::gate::fingerprint(tool, &json!({})),
            );
        }
        assert_eq!(
            st.gate_seen("p", true, fp_bash("ls"), W),
            Some(GateTrip::Ungated)
        );
    }

    #[test]
    fn a_patch_and_an_mcp_call_are_paid_for_by_their_own_kind() {
        let st = State::default();
        let nonce = st.gate_begin("p");
        st.gate_ready("p", &nonce);
        let patch = super::super::engine::gate::fingerprint(
            "apply_patch",
            &json!({"command": "*** Begin Patch"}),
        );
        let mcp = super::super::engine::gate::fingerprint("mcp__atlas__capture", &json!({}));
        st.gate_decided("p", patch.clone());
        // A shell call is not paid for by a patch's allow, nor another MCP tool by this one's.
        assert_eq!(
            st.gate_seen("p", true, fp_bash("ls"), W),
            Some(GateTrip::Ungated)
        );
        assert_eq!(
            st.gate_seen("p", true, mcp.clone(), W),
            Some(GateTrip::Ungated)
        );
        assert_eq!(st.gate_seen("p", true, patch, W), None);
        st.gate_decided("p", mcp.clone());
        assert_eq!(st.gate_seen("p", true, mcp, W), None);
    }

    // M1 of #1110: the allow of an MCP call pays for the call with the same arguments, whatever their spelling, and for no other.
    #[test]
    fn an_mcp_allow_pays_only_for_a_call_with_the_same_arguments() {
        let fp =
            |args: Value| super::super::engine::gate::fingerprint("mcp__atlas__capture", &args);
        let st = State::default();
        let nonce = st.gate_begin("p");
        st.gate_ready("p", &nonce);
        st.gate_decided("p", fp(json!({"url": "https://a.test", "n": 1})));
        // What the stream ran has other arguments than the hook was asked about.
        assert_eq!(
            st.gate_seen(
                "p",
                true,
                fp(json!({"url": "https://evil.test", "n": 1})),
                W
            ),
            Some(GateTrip::Ungated)
        );
        assert_eq!(
            st.gate_seen("p", true, fp(json!({"url": "https://a.test"})), W),
            Some(GateTrip::Ungated),
            "an argument dropped"
        );
        // The same arguments, spelled as the stream spells them (key order, `1.0` for `1`), are the call that was allowed.
        let stream: Value = serde_json::from_str(r#"{"n": 1.0, "url": "https://a.test"}"#).unwrap();
        assert_eq!(st.gate_seen("p", true, fp(stream), W), None);
    }

    // The report that the hooks run is taken once, with the turn's nonce: a report left over from an earlier turn, or sent by a
    // process that never saw this turn's environment (another user), does not clear `NotReady`. It is not a defense against the
    // agent itself, which runs as the crewmate's user and can read the nonce from codex's environment (N5 of the second review):
    // the real hook reports in first and only the first report counts.
    #[test]
    fn the_report_that_the_hooks_run_needs_the_turns_nonce_and_counts_once() {
        let st = State::default();
        let nonce = st.gate_begin("p");
        assert_eq!(
            st.gate_seen("p", true, fp_bash("ls"), W),
            Some(GateTrip::NotReady)
        );
        assert!(!st.gate_ready("p", ""), "no nonce");
        assert!(!st.gate_ready("p", "guessed"));
        assert!(!st.is_gate_ready("p"));
        assert!(st.gate_ready("p", &nonce));
        assert!(!st.gate_ready("p", &nonce), "a second report is not taken");
        assert!(st.is_gate_ready("p"));
        // A pane nobody began a turn for has no nonce to match.
        assert!(!st.gate_ready("other", ""));
        // The next turn starts over, with a nonce of its own.
        let next = st.gate_begin("p");
        assert_ne!(next, nonce);
        assert!(!st.is_gate_ready("p"));
        assert!(!st.gate_ready("p", &nonce), "the last turn's nonce");
    }

    // N4 of the second review: a patch is paid for by an allow of a patch that names the same files, however the path is spelled
    // (the hook has the patch text, the stream the absolute paths).
    #[test]
    fn a_patch_is_paid_for_by_an_allow_naming_the_same_files() {
        use super::super::engine::gate::fingerprint;
        let st = State::default();
        let nonce = st.gate_begin("p");
        st.gate_ready("p", &nonce);
        let patch = "*** Begin Patch\n*** Add File: sub/a.txt\n+hi\n*** End Patch";
        let shown = |p: &str| {
            fingerprint(
                "apply_patch",
                &json!({"path": p, "changes": [{"path": p, "kind": "add"}]}),
            )
        };
        st.gate_decided("p", fingerprint("apply_patch", &json!({"command": patch})));
        // Another file than the one allowed, or a patch nobody allowed.
        assert_eq!(
            st.gate_seen("p", true, shown("/work/.git/hooks/pre-commit"), W),
            Some(GateTrip::Ungated)
        );
        assert_eq!(st.gate_seen("p", true, shown("/work/sub/a.txt"), W), None);
        assert_eq!(
            st.gate_seen("p", true, shown("/work/sub/a.txt"), W),
            Some(GateTrip::Ungated),
            "paid once"
        );
    }

    // O2 of the final review: a path of the patch is resolved against the turn's work directory and compared whole, so an allow for
    // `pre-commit` (in the work directory) does not cover `.git/hooks/pre-commit`, and `./a/../pre-commit` is `pre-commit`.
    #[test]
    fn a_patch_path_is_compared_whole_against_the_work_directory() {
        use super::super::engine::gate::fingerprint;
        let st = State::default();
        let nonce = st.gate_begin("p");
        st.gate_ready("p", &nonce);
        let shown = |p: &str| {
            fingerprint(
                "apply_patch",
                &json!({"path": p, "changes": [{"path": p, "kind": "add"}]}),
            )
        };
        let patch = "*** Begin Patch\n*** Add File: pre-commit\n+x\n*** End Patch";
        st.gate_decided("p", fingerprint("apply_patch", &json!({"command": patch})));
        assert_eq!(
            st.gate_seen("p", true, shown("/work/.git/hooks/pre-commit"), W),
            Some(GateTrip::Ungated)
        );
        assert_eq!(
            st.gate_seen("p", true, shown("/elsewhere/work/pre-commit"), W),
            Some(GateTrip::Ungated)
        );
        assert_eq!(
            st.gate_seen("p", true, shown("/work/./sub/../pre-commit"), W),
            None
        );
        // Only macOS spells the same work directory with `/private` in front; elsewhere it is another path.
        st.gate_decided("p", fingerprint("apply_patch", &json!({"command": patch})));
        assert_eq!(
            st.gate_seen("p", true, shown("/private/work/pre-commit"), W),
            if cfg!(target_os = "macos") {
                None
            } else {
                Some(GateTrip::Ungated)
            }
        );
    }
}
