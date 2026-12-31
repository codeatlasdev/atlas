//! One writer per session: who else holds it, what a terminal runs to take it over, what the terminal added since, and
//! the end of an engine that outlived the hostd that started it.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::server::Hub;

/// The terminal that holds a session.
pub(crate) struct Holder {
    pub pty: String,
    /// The terminal was started for this session, so closing it closes nothing else. Otherwise it is the person's
    /// shell with the agent typed into it: only the agent is to be quit.
    pub only_the_session: bool,
}

/// The terminal that runs the session `session_id`: its command line names it, or the agent running in it reports it.
pub(crate) fn terminal_holding(hub: &Hub, session_id: &str) -> Option<Holder> {
    let live: Vec<_> = hub
        .sessions
        .lock()
        .values()
        .filter(|s| s.exited().is_none())
        .cloned()
        .collect();
    live.iter().find_map(|s| {
        let only_the_session = s.meta.argv.iter().any(|a| a.contains(session_id));
        let reported = s
            .meta
            .scope
            .pane_key
            .as_deref()
            .and_then(|pane| hub.agents.running_session(pane))
            .is_some_and(|id| id == session_id)
            // An agent that crashed, or has no end hook, left the terminal at its shell's prompt.
            && !s.at_prompt();
        (only_the_session || reported).then(|| Holder {
            pty: s.id.clone(),
            only_the_session,
        })
    })
}

/// The command a terminal runs to carry on the session, with the engine at `bin`.
pub(crate) fn resume_argv(agent: &str, bin: &Path, session_id: &str) -> Vec<String> {
    let Some(def) = atlas_core::agents::get(agent) else {
        return Vec::new();
    };
    let mut argv = vec![bin.to_string_lossy().into_owned()];
    argv.extend(
        def.resume
            .iter()
            .map(|a| a.replace("{session}", session_id)),
    );
    argv
}

/// The engine's own session file: the one under its sessions folder whose name holds the id.
pub(crate) fn session_file(home: &Path, agent: &str, session_id: &str) -> Option<PathBuf> {
    let root = home.join(atlas_core::agents::get(agent)?.sessions_dir.as_deref()?);
    find(&root, session_id, 4)
}

/// Whether the engine surely no longer has the session: its sessions folder is there and holds no file of it. Never
/// said when a variable may move that folder elsewhere, or for an engine that keeps no such files.
pub(crate) fn session_lost(home: &Path, agent: &str, session_id: &str) -> bool {
    lost_in(
        home,
        agent,
        session_id,
        atlas_core::login_env::vars().iter(),
    )
}

/// Whether the session began in a folder that is gone: its engine finds it from there only, so not from `cwd`.
pub(crate) fn session_moved(home: &Path, agent: &str, session_id: &str, cwd: &Path) -> bool {
    session_file(home, agent, session_id)
        .and_then(|f| super::sessions::head(&f))
        .is_some_and(|h| h.cwd != cwd && h.cwd.is_absolute() && !h.cwd.is_dir())
}

/// [`session_lost`] with the environment the engines get.
pub(super) fn lost_in<'a>(
    home: &Path,
    agent: &str,
    session_id: &str,
    mut vars: impl Iterator<Item = &'a (String, String)>,
) -> bool {
    const MOVES: [&str; 8] = [
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "PI_CODING_AGENT_DIR",
        "PI_CODING_AGENT_SESSION_DIR",
        "PI_CONFIG_DIR",
        "PI_PROFILE",
        "OMP_PROFILE",
        "XDG_DATA_HOME",
    ];
    let Some(dir) = atlas_core::agents::get(agent).and_then(|a| a.sessions_dir.as_deref()) else {
        return false;
    };
    home.join(dir).is_dir()
        && !vars.any(|(k, _)| MOVES.contains(&k.as_str()))
        && session_file(home, agent, session_id).is_none()
}

fn find(dir: &Path, id: &str, depth: u8) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if depth > 0
                && let Some(found) = find(&path, id, depth - 1)
            {
                return Some(found);
            }
        } else if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.ends_with(".jsonl") && n.contains(id))
        {
            return Some(path);
        }
    }
    None
}

/// The items (`agents::history`) of a session file, oldest first; empty when it cannot be read.
pub(crate) fn items(file: &Path) -> Vec<Value> {
    let history = crate::agents::history::read(&file.to_string_lossy(), usize::MAX);
    match history {
        Ok(Value::Object(mut h)) => match h.remove("items") {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The process of a chat's engine as `<chat>/engine.pid` keeps it: its pid and when it started, so a later hostd ends
/// it and never another that took the number.
pub(crate) fn keep_process(chat: &Path, pid: u32) {
    let started = atlas_core::procs::start_time(pid).unwrap_or_default();
    let _ = std::fs::write(chat.join("engine.pid"), format!("{pid} {started}"));
}

pub(crate) fn forget_process(chat: &Path) {
    let _ = std::fs::remove_file(chat.join("engine.pid"));
}

/// End the engine a previous hostd left behind.
pub(crate) fn end_orphan(chat: &Path) {
    let Ok(kept) = std::fs::read_to_string(chat.join("engine.pid")) else {
        return;
    };
    let mut kept = kept.split_whitespace();
    let pid = kept.next().and_then(|p| p.parse::<u32>().ok());
    let started = kept.next().and_then(|s| s.parse::<u64>().ok());
    if let Some(pid) = pid
        && started.is_some_and(|s| atlas_core::procs::start_time(pid) == Some(s))
    {
        atlas_core::sys::kill_tree(pid);
    }
    forget_process(chat);
}
