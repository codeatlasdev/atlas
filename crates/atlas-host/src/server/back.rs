//! Terminals that come back (#1569): keeping their records, and what a person asks of one that was lost.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Hub, hook_env, idle_agent_on_exit};
use crate::protocol::{Mode, PtyCreate};
use crate::pty::Session;
use crate::pty::back::{COMMAND_MAX, line, typable};

/// How often the terminals something happened in are looked at.
pub(super) const EVERY: Duration = Duration::from_secs(1);
/// A new shell is typed into once it has printed and been quiet for this long, and no later than [`SHELL_WAIT`].
const SHELL_QUIET: Duration = Duration::from_millis(300);
const SHELL_WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Returns {
    /// The process behind each connection: `pty_resume_with` is taken only from inside its terminal.
    pub(super) peers: parking_lot::Mutex<std::collections::HashMap<u64, u32>>,
    /// One terminal is brought back at a time.
    restoring: tokio::sync::Mutex<()>,
}

impl Returns {
    /// Connection `id` comes from the process `peer`.
    pub(super) fn connected(&self, id: u64, peer: Option<u32>) {
        if let Some(peer) = peer {
            self.peers.lock().insert(id, peer);
        }
    }
}

/// Write the record of every terminal something happened in. A quiet one costs one atomic swap.
pub(super) fn record(hub: &Hub, now: std::time::Instant) {
    let touched: Vec<_> = hub
        .sessions
        .lock()
        .values()
        .filter(|s| s.take_touched())
        .cloned()
        .collect();
    if !touched.is_empty() {
        tokio::task::spawn_blocking(move || touched.iter().for_each(|s| s.record(now)));
    }
}

/// `pty_resume_with`: only the programs of the terminal itself may say how it continues.
pub(super) fn resume_with(
    hub: &Hub,
    conn_id: u64,
    pty: &str,
    argv: Vec<String>,
) -> Result<Value, String> {
    let s = hub.get(pty)?;
    let asker = hub.returns.peers.lock().get(&conn_id).copied();
    let (Some(asker), Some(shell), None) = (asker, s.pid, s.exited()) else {
        return Err("term.not_inside: the terminal is not running".into());
    };
    if !atlas_core::procs::subtree(&[shell])
        .iter()
        .any(|p| p.pid == asker)
    {
        return Err(format!(
            "term.not_inside: only a program running inside terminal {pty} can say how it continues"
        ));
    }
    if !argv.is_empty() && !typable(&argv) {
        return Err("term.bad_command: a command cannot hold control characters".into());
    }
    if argv.iter().map(String::len).sum::<usize>() > COMMAND_MAX {
        return Err(format!("term.bad_command: over {COMMAND_MAX} bytes"));
    }
    if !s.resume_with(argv, asker) {
        return Err("term.not_kept: this terminal does not come back after a restart".into());
    }
    Ok(json!({}))
}

/// `pty_return`: a new shell where a lost terminal was. A command that was in front without saying how it
/// continues is typed at the prompt, never run.
pub(super) async fn bring_back(hub: &Arc<Hub>, pty: &str) -> Result<Value, String> {
    let _one = hub.returns.restoring.lock().await;
    let lost = hub.get(pty)?;
    let Some(back) = lost.back() else {
        return Err(format!("term.not_lost: terminal {pty} was not lost"));
    };
    if lost.exited().is_none() {
        return Ok(json!({"pty": pty, "command": back.command()}));
    }
    let scope = lost.meta.scope.clone();
    let mut env = std::collections::BTreeMap::new();
    if let Some(v) = &scope.tab_id {
        env.insert("ATLAS_TAB_ID".into(), v.clone());
    }
    if let Some(v) = &scope.worktree_id {
        env.insert("ATLAS_WORKTREE_ID".into(), v.clone());
    }
    let (cols, rows) = lost.size();
    let cwd = if std::path::Path::new(&back.cwd).is_dir() {
        back.cwd.clone()
    } else {
        atlas_core::paths::home_dir().to_string_lossy().into_owned()
    };
    let title = lost.title();
    let mut req = PtyCreate {
        cwd,
        // The shell it had, while that is still there.
        argv: Some(back.shell.clone())
            .filter(|a| a.first().is_some_and(|p| std::path::Path::new(p).is_file()))
            .unwrap_or_default(),
        env,
        cols,
        rows,
        scope,
        title: Some(title),
        mode: Mode::default(),
    };
    hook_env(hub, &mut req);
    let (dir, old) = (hub.scroll_dir.clone(), lost.clone());
    let s = tokio::task::spawn_blocking(move || {
        old.unhold(false);
        Session::spawn_back(req, &dir, &old)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))?;
    idle_agent_on_exit(hub, &s);
    hub.register_session(pty.to_string(), s.clone());
    let done = json!({"pty": pty, "command": back.command()});
    if let Some(argv) = back.typed {
        // Not waited for: the other terminals come back meanwhile.
        let s = s.clone();
        tokio::spawn(async move {
            prompt(&s).await;
            let _ = s.write(line(&argv).as_bytes());
        });
    }
    let ev = json!({"ev": "pty_returned", "pty": pty}).to_string();
    for out in hub.subscribers.lock().values() {
        let _ = out.send(ev.clone());
    }
    Ok(done)
}

/// A new shell in place of `old`, which is at rest and was left in a login that is over: same id, folder and screen.
/// Its reader stops first, so nobody is shown a terminal that ends.
#[cfg(unix)]
pub(crate) async fn reopen(hub: &Arc<Hub>, old: Arc<Session>) -> Result<(), String> {
    let id = old.id.clone();
    // i18n-ignore: log
    let pid = old.pid.ok_or("it has no program")?;
    let start = atlas_core::procs::start_time(pid);
    old.freeze().await;
    // A shell writes its history when its terminal closes, and ignores TERM.
    for sig in ["HUP", "KILL"] {
        let _ = old.signal(sig);
        for _ in 0..20 {
            if atlas_core::procs::start_time(pid) != start {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let (dir, name) = (hub.scroll_dir.clone(), id.clone());
    let cold = tokio::task::spawn_blocking(move || Session::cold(&name, &dir))
        .await
        .map_err(|e| e.to_string())?;
    let Some(cold) = cold.filter(|s| s.back().is_some()) else {
        old.thaw();
        // i18n-ignore: log
        return Err("it did not end".into());
    };
    hub.sessions.lock().insert(id.clone(), cold);
    bring_back(hub, &id).await?;
    hub.get(&id)?.back_done();
    Ok(())
}

/// Wait for a new shell to be at its prompt and quiet, within [`SHELL_WAIT`].
async fn prompt(s: &Arc<Session>) {
    let until = tokio::time::Instant::now() + SHELL_WAIT;
    let (mut len, mut since) = (s.output_len(), tokio::time::Instant::now());
    let start = len;
    while tokio::time::Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let now = s.output_len();
        if now != len {
            (len, since) = (now, tokio::time::Instant::now());
        } else if len > start && since.elapsed() >= SHELL_QUIET {
            return;
        }
    }
}

/// `pty_resume`: run the registered command of a terminal that came back, or with `dismiss` put the offer away.
pub(super) async fn resume(hub: &Arc<Hub>, pty: &str, dismiss: bool) -> Result<Value, String> {
    let s = hub.get(pty)?;
    let Some(back) = s.back() else {
        return Err(format!(
            "term.not_lost: nothing is offered for terminal {pty}"
        ));
    };
    if dismiss {
        s.back_done();
        return Ok(json!({"pty": pty}));
    }
    let Some(argv) = back.resume.filter(|a| typable(a)) else {
        return Err(format!(
            "term.no_command: nothing was registered for terminal {pty}"
        ));
    };
    if s.exited().is_some() {
        bring_back(hub, pty).await?;
    }
    let s = hub.get(pty)?;
    prompt(&s).await;
    // A program in front would read the command as its input.
    let check = s.clone();
    if !tokio::task::spawn_blocking(move || check.at_prompt())
        .await
        .map_err(|e| e.to_string())?
    {
        return Err(format!(
            "term.busy: a program is running in terminal {pty}; end it and resume again"
        ));
    }
    // Ctrl-U: whatever was typed there and not run is not part of the command.
    let clear = if cfg!(windows) { "" } else { "\x15" };
    let line = line(&argv);
    s.write(format!("{clear}{line}\r").as_bytes())
        .map_err(|e| format!("{e:#}"))?;
    s.back_done();
    Ok(json!({"pty": pty, "line": line}))
}
