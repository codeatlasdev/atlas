//! Who is on the other end of a connection, from the calling process and never from what it says: its parents reach a
//! project chat's engine, or a terminal of this hostd with an agent's program on the way. What a client says of itself
//! (`agent:…`, from the markers agents set) only lowers what it may do: it makes an agent of a command in a terminal,
//! and refuses one that is in none.

use std::collections::HashMap;

use atlas_core::agents;
use atlas_core::procs;

use crate::server::Hub;

/// A live agent session that called.
#[derive(Clone, Debug)]
pub(crate) struct Agent {
    /// `pane:<pane>:<engine>` or `chat:<conversation>`.
    pub key: String,
    /// The terminal it runs in.
    pub pty: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum Caller {
    Person,
    Agent(Agent),
    /// It is an agent's, and hostd cannot tell which: it may not send.
    Unknown,
}

pub(crate) fn pane_key(pane: &str, engine: &str) -> String {
    format!("pane:{pane}:{engine}")
}

pub(crate) fn chat_key(conversation: &str) -> String {
    format!("chat:{conversation}")
}

/// The agent whose program `arg` names (`/usr/local/bin/claude`, `claude.cmd`).
fn engine_named(arg: &str) -> Option<&'static str> {
    let file = arg.rsplit(['/', '\\']).next().unwrap_or(arg);
    let stem = file
        .split('.')
        .next()
        .unwrap_or(file)
        .trim_start_matches('-');
    agents::all()
        .iter()
        .find(|a| a.bin == stem)
        .map(|a| a.id.as_str())
}

/// The agent a command line runs: its program, or the script an interpreter runs (`node …/claude`, `sh …/claude`).
pub(crate) fn engine_of_args(args: &[String]) -> Option<&'static str> {
    let first = args.first()?;
    engine_named(first).or_else(|| {
        let name = first.rsplit(['/', '\\']).next().unwrap_or(first);
        let stem = name
            .split('.')
            .next()
            .unwrap_or(name)
            .trim_start_matches('-');
        matches!(
            stem,
            "sh" | "bash" | "zsh" | "node" | "bun" | "deno" | "python" | "python3"
        )
        .then(|| args.get(1))
        .flatten()
        .and_then(|a| engine_named(a))
    })
}

/// The engine of the first process of `chain` that is an agent's program.
fn engine_of(chain: &[u32], names: &HashMap<u32, String>) -> Option<&'static str> {
    let mut buf = Vec::new();
    chain
        .iter()
        .find_map(|pid| match procs::args(*pid, &mut buf) {
            Some(args) => engine_of_args(&args),
            None => names.get(pid).and_then(|n| engine_named(n)),
        })
}

/// `pid` and its parents, nearest first.
fn chain(pid: u32, parents: &HashMap<u32, u32>) -> Vec<u32> {
    let mut out = vec![pid];
    let mut at = pid;
    while let Some(&up) = parents.get(&at) {
        if up <= 1 || out.contains(&up) {
            break;
        }
        out.push(up);
        at = up;
    }
    out
}

/// A client name only an agent's process gives (`atlas_host::client_name`).
pub(crate) fn claims_an_agent(client: &str) -> bool {
    client.starts_with("agent:") || client.starts_with("crewmate:")
}

/// Blocking: reads the process table.
pub(crate) fn resolve(hub: &Hub, peer: Option<u32>, client: &str) -> Caller {
    let claimed = claims_an_agent(client);
    let none = if claimed {
        Caller::Unknown
    } else {
        Caller::Person
    };
    let Some(peer) = peer else { return none };
    let table = procs::table();
    let parents: HashMap<u32, u32> = table.iter().map(|p| (p.pid, p.ppid)).collect();
    let chain = chain(peer, &parents);
    for (conversation, pid) in crate::chat::engines(hub) {
        if chain.contains(&pid) {
            return Caller::Agent(Agent {
                key: chat_key(&conversation),
                pty: None,
            });
        }
    }
    let sessions: Vec<_> = hub
        .sessions_snapshot()
        .into_iter()
        .filter(|s| s.exited().is_none())
        .collect();
    let mut found = chain.iter().enumerate().find_map(|(i, pid)| {
        let s = sessions.iter().find(|s| s.pid == Some(*pid))?;
        Some((i, s.clone()))
    });
    // Linux keeps the terminal's tag in a process that left its parents (`setsid`, double fork).
    if found.is_none()
        && let Some(pty) = procs::env_var(peer, "ATLAS_PTY_ID")
        && claimed
    {
        found = sessions
            .iter()
            .find(|s| s.id == pty)
            .map(|s| (chain.len() - 1, s.clone()));
    }
    let Some((at, session)) = found else {
        // Something this hostd started that is no terminal and no chat (a crewmate's engine, say) is not the person,
        // whatever it says of itself.
        return if chain.iter().skip(1).any(|&pid| pid == std::process::id()) {
            Caller::Unknown
        } else {
            none
        };
    };
    let Some(pane) = session.meta.scope.pane_key.clone() else {
        return none;
    };
    let names: HashMap<u32, String> = table.into_iter().map(|p| (p.pid, p.name)).collect();
    // The command itself is no agent: from its parent to the terminal's own program.
    let program = engine_of(&chain[1.min(at)..=at], &names);
    if program.is_none() && !claimed {
        return Caller::Person;
    }
    let reported = hub.agents.status_of(&pane).map(|s| s.agent);
    let Some(engine) = program.map(str::to_string).or(reported) else {
        return Caller::Unknown;
    };
    Caller::Agent(Agent {
        key: pane_key(&pane, &engine),
        pty: Some(session.id.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_program_is_known_by_its_file_name() {
        assert_eq!(engine_named("/opt/x/bin/claude"), Some("claude"));
        assert_eq!(engine_named(r"C:\npm\codex.cmd"), Some("codex"));
        assert_eq!(engine_named("-omp"), Some("omp"));
        assert_eq!(engine_named("/home/u/claude-notes/run.sh"), None);
        assert_eq!(engine_named("zsh"), None);
    }

    #[test]
    fn a_file_called_like_an_agent_is_not_one() {
        let args = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            engine_of_args(&args(&["node", "/x/bin/claude"])),
            Some("claude")
        );
        assert_eq!(engine_of_args(&args(&["vim", "claude"])), None);
    }

    #[test]
    fn the_parents_stop_at_init_and_never_loop() {
        let parents = HashMap::from([(9, 8), (8, 7), (7, 1), (3, 4), (4, 3)]);
        assert_eq!(chain(9, &parents), [9, 8, 7]);
        assert_eq!(chain(3, &parents), [3, 4]);
    }
}
