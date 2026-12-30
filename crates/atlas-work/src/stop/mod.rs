//! The stop gate: when a turn that edited files ends, the tree is checked, and the agent is sent back only for a light
//! check that failed or, once per tree, to say which checks nobody has run. It asks [`crate::check`]; a heavy check is
//! named and never started. Anything that keeps it from answering lets the agent stop.

mod services;
#[cfg(all(test, unix))]
mod tests;

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::check::{self, Queue, Repo, Request, Status};

pub use services::service_notice;

/// Times one turn may be sent back.
const ROUNDS: u8 = 2;
/// Lines of a failed check's output the agent is given.
const TAIL_LINES: usize = 20;
/// The end of a transcript that is searched: the round before this one is a few messages back.
const TRANSCRIPT_BYTES: u64 = 4 * 1024 * 1024;
const MARK: &str = "atlas stop gate, round ";

/// What the harness tells about the turn that ends.
pub struct Turn<'a> {
    pub cwd: &'a Path,
    pub session: &'a str,
    /// `stop_hook_active`: this turn is already a continuation a stop hook asked for.
    pub continued: bool,
    /// The session's transcript, where the earlier round's words are.
    pub transcript: Option<&'a Path>,
    /// When the light checks are cut.
    pub until: Instant,
    pub queue: Queue,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Silent,
    /// The agent continues, with these words.
    SendBack(String),
    /// Said once; the agent stops.
    Notice(String),
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// The tree at the last stop, or at the start of the session.
    tree: Option<String>,
    /// Trees whose unrun checks were already named.
    #[serde(default)]
    named: Vec<String>,
}

struct Project {
    root: PathBuf,
    repo: Repo,
    state: PathBuf,
}

pub(crate) fn file_name(session: &str) -> String {
    let safe: String = session
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect();
    format!("{safe}.json")
}

/// The project `cwd` is in, when it declares checks and has not turned the gate off.
fn project(cwd: &Path, session: &str) -> Option<Project> {
    let root = atlas_config::find_root(cwd)?;
    let text = std::fs::read_to_string(root.join("atlas.yaml")).ok()?;
    let config: serde_norway::Value = serde_norway::from_str(&text).ok()?;
    if config.get("agents").and_then(|a| a.get("stop_gate"))
        == Some(&serde_norway::Value::Bool(false))
    {
        return None;
    }
    let affected = atlas_config::affected_of(&text).ok()??;
    if affected.checks.is_empty()
        && affected
            .command
            .as_deref()
            .is_none_or(|c| c.trim().is_empty())
    {
        return None;
    }
    let repo = Repo::open(&root).ok()?;
    let state = repo.git_dir.join("atlas-stop").join(file_name(session));
    Some(Project { root, repo, state })
}

fn load(path: &Path) -> State {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(path: &Path, state: &State) -> Option<()> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    let bytes = serde_json::to_vec(state).ok()?;
    atlas_core::fs::write_atomic(path, &bytes, atlas_core::fs::Mode::Default).ok()
}

/// A session starts: remember the tree, so a turn that edits nothing is not gated. A session already known (a resume,
/// a compaction in the middle of a turn) keeps what it had.
pub fn begin(cwd: &Path, session: &str) {
    let Some(p) = project(cwd, session) else {
        return;
    };
    if p.state.exists() {
        return;
    }
    let tree = p.repo.tree();
    let _ = save(
        &p.state,
        &State {
            tree,
            named: Vec::new(),
        },
    );
}

/// The rounds this turn has had, from the transcript. `None`: it cannot be told, so the agent stops.
fn rounds_before(turn: &Turn) -> Option<u8> {
    if !turn.continued {
        return Some(0);
    }
    let mut file = std::fs::File::open(turn.transcript?).ok()?;
    let from = file.metadata().ok()?.len().saturating_sub(TRANSCRIPT_BYTES);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    // Only the words with a tree behind them are the gate's: a session may read or quote this very file.
    let last = text.rmatch_indices(MARK).find_map(|(at, _)| {
        let rest = &text[at + MARK.len()..];
        let (round, rest) = rest.split_once(" of 2, tree ")?;
        let hex = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        (hex >= 12).then(|| round.parse().ok()).flatten()
    });
    Some(last.unwrap_or(0))
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
}

/// The answer for the end of a turn.
pub fn stop(turn: Turn) -> Answer {
    gate(turn).unwrap_or(Answer::Silent)
}

fn gate(turn: Turn) -> Option<Answer> {
    let p = project(turn.cwd, turn.session)?;
    let tree = p.repo.tree()?;
    let mut state = load(&p.state);
    let last = state.tree.take().or_else(|| p.repo.head_tree());
    state.tree = Some(tree.clone());
    save(&p.state, &state)?;
    if last.as_ref() == Some(&tree) || check::proven_in(&p.repo, &tree) {
        return None;
    }
    let round = rounds_before(&turn)? + 1;
    if round > ROUNDS {
        return None;
    }
    let report = check::check(&Request {
        root: &p.root,
        base: None,
        all: false,
        only: &[],
        resume: true,
        dry_run: false,
        ci: false,
        light_until: Some(turn.until),
        queue: turn.queue,
        on_start: &|_| {},
        on_done: &|_| {},
    });
    let of = |status: Status| report.checks.iter().filter(move |c| c.status == status);
    let unrun: Vec<&str> = of(Status::Planned).map(|c| c.id.as_str()).collect();
    let header = format!("{MARK}{round} of {ROUNDS}, tree {}", tree.get(..12)?);

    let mut said = String::new();
    for c in of(Status::Failed) {
        let exit = c.exit.unwrap_or(1);
        said.push_str(&format!("\ncheck '{}' failed with exit {exit}.", c.id));
        if let Some(t) = &c.tail {
            said.push_str(&format!(" Last lines:\n{}", tail(t)));
        }
        said.push_str(&format!("\nRepeat it: {}", c.rerun));
    }
    if !said.is_empty() {
        if !unrun.is_empty() {
            said.push_str(&format!(
                "\nAlso not proven (a hook does not start them): {}. Run: atlas work check",
                unrun.join(", ")
            ));
        }
        return Some(Answer::SendBack(header + &said));
    }
    if let Some(c) = of(Status::CannotRun).next() {
        let why = c.message.clone().unwrap_or_default();
        let setup = c
            .next
            .as_ref()
            .map_or_else(String::new, |s| format!(". Set it up: {s}"));
        return Some(Answer::Notice(format!(
            "atlas stop gate: nothing was judged, {why}{setup}"
        )));
    }
    if unrun.is_empty() || state.named.contains(&tree) {
        return None;
    }
    state.named.push(tree);
    // Not recorded, it would be said on every stop.
    save(&p.state, &state)?;
    Some(Answer::SendBack(format!(
        "{header}\nThese checks are not proven for this tree: {}. A hook does not start them; run `atlas work check` before you say the work is done.",
        unrun.join(", ")
    )))
}
