//! What ending a terminal would end, a close that can still be undone, and who ended a terminal (#1573).
//!
//! `pty_running` is the one answer to "what would be lost"; the desktop and `atlas term` both ask it. `pty_close` ends a
//! terminal after a while instead of now, so `pty_restore` can bring back the same program and screen. hostd keeps the
//! time, and writes it beside the scrollback: an app that dies meanwhile leaves nothing running for ever, and a hostd
//! that is replaced takes the close over.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use crate::pty::Session;
use crate::server::Hub;
use atlas_core::progress::Failure;

/// No close is held longer than this, whatever the client asks.
const MAX_HOLD: Duration = Duration::from_secs(600);
/// What a command is called at most, in characters.
const NAME_CHARS: usize = 40;
/// How many commands are named; the count is of all of them.
const NAMED: usize = 8;

pub const NOT_HELD: &str = "pty.not_held";

/// The closes that still wait.
#[derive(Default)]
pub struct Held(Mutex<HashMap<String, AbortHandle>>);

impl Held {
    /// Forget the wait for `pty`; `false` when there was none.
    fn take(&self, pty: &str) -> bool {
        self.0.lock().remove(pty).map(|t| t.abort()).is_some()
    }
}

/// The signal that ended a child, by pid, between its wait and `Session::finish`.
static SIGNALS: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Mutex::default);

pub(crate) fn note_signal(pid: u32, signal: &str) {
    SIGNALS.lock().insert(pid, signal.to_string());
}

/// Who ended a terminal, as its record, its `pty_exit` and hostd's log say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The person, or a program of theirs, asked for it (close, restart, `atlas term kill`).
    Closed,
    /// The program left by itself.
    Exit,
    /// Something else signalled it: a crash, the system, another program.
    Signal(String),
    /// The terminal host, or the computer, went away under it.
    HostGone,
}

impl Ended {
    pub(crate) fn of(closed: bool, pid: Option<u32>) -> Self {
        let signal = pid.and_then(|p| SIGNALS.lock().remove(&p));
        if closed {
            Ended::Closed
        } else {
            signal.map_or(Ended::Exit, Ended::Signal)
        }
    }

    pub(crate) fn by(&self) -> &'static str {
        match self {
            Ended::Closed => "closed",
            Ended::Exit => "exit",
            Ended::Signal(_) => "signal",
            Ended::HostGone => "host_gone",
        }
    }

    pub(crate) fn json(&self, code: Option<i32>) -> Value {
        let mut v = json!({"code": code, "by": self.by()});
        if let Ended::Signal(s) = self {
            v["signal"] = json!(s);
        }
        v
    }

    pub(crate) fn line(&self, code: Option<i32>) -> String {
        match self {
            Ended::Closed => "closed by request".into(),
            Ended::Exit => format!(
                "the program left (code {})",
                code.map_or("unknown".into(), |c| c.to_string())
            ),
            Ended::Signal(s) => format!("signal: {s}"),
            Ended::HostGone => "the terminal host went away".into(),
        }
    }
}

/// The record of a held close: when it ends, in milliseconds since the epoch.
fn mark(scroll_dir: &Path, pty: &str) -> PathBuf {
    scroll_dir.join(format!("{pty}.closing"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// End `pty` now and drop its record (`pty_kill`, and a held close whose time is up).
pub(crate) async fn end(hub: &Hub, pty: &str) -> Result<(), String> {
    let s = hub.get(pty)?;
    s.closing();
    s.kill().await;
    hub.sessions.lock().remove(pty);
    s.remove_files();
    let _ = std::fs::remove_file(mark(&hub.scroll_dir, pty));
    Ok(())
}

/// [`end`], forgetting a close that was waiting.
pub(crate) async fn kill(hub: &Hub, pty: &str) -> Result<(), String> {
    hub.held.take(pty);
    end(hub, pty).await
}

fn arm(hub: &Arc<Hub>, pty: String, after: Duration) {
    let weak = Arc::downgrade(hub);
    let id = pty.clone();
    // The lock is held over the spawn: a hold of no time must not end before it is on the list.
    let mut held = hub.held.0.lock();
    let task = tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let Some(hub) = weak.upgrade() else { return };
        // A successor taking over ends it in its own time (`resume`); a failed hand-over leaves it to us.
        while hub.is_upgrading() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        // Restored meanwhile: nothing to do.
        if hub.held.0.lock().remove(&id).is_none() {
            return;
        }
        if let Err(e) = end(&hub, &id).await {
            // i18n-ignore: log
            eprintln!("hostd: a held close of pty {id} failed: {e}");
        }
    });
    if let Some(old) = held.insert(pty, task.abort_handle()) {
        old.abort();
    }
}

/// `pty_close`: end `pty` in `hold_ms` unless it is restored.
pub(crate) fn hold(hub: &Arc<Hub>, pty: &str, hold_ms: u64) -> Result<Value, String> {
    hub.get(pty)?;
    let after = Duration::from_millis(hold_ms).min(MAX_HOLD);
    let until = now_ms() + after.as_millis() as u64;
    // Without the record a replaced hostd would not know of the close; the program then stays, which loses nothing.
    if let Err(e) = std::fs::write(mark(&hub.scroll_dir, pty), until.to_string()) {
        // i18n-ignore: log
        eprintln!("hostd: could not record the close of pty {pty}: {e}");
    }
    arm(hub, pty.to_string(), after);
    Ok(json!({"until_ms": until}))
}

/// `pty_restore`: the close is withdrawn; the terminal is as it was.
pub(crate) fn restore(hub: &Hub, pty: &str) -> Result<Value, Failure> {
    if !hub.held.take(pty) {
        return Err(Coded::new(
            NOT_HELD,
            json!({"pty": pty}),
            "the terminal is not waiting to close: it may have ended already",
        )
        .into());
    }
    let _ = std::fs::remove_file(mark(&hub.scroll_dir, pty));
    Ok(json!({}))
}

/// Take over the closes a previous hostd was holding, for the terminals that are here. A terminal the keeper has yet
/// to hand back keeps its record (`resume_one`); one that no longer runs was closed all the same.
pub(crate) fn resume(hub: &Arc<Hub>) {
    let Ok(entries) = std::fs::read_dir(&hub.scroll_dir) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|x| x == "closing")
            && let Some(pty) = path.file_stem().and_then(|s| s.to_str())
        {
            resume_one(hub, pty);
        }
    }
}

/// [`resume`] for one terminal: also one that was just taken back.
pub(crate) fn resume_one(hub: &Arc<Hub>, pty: &str) {
    let path = mark(&hub.scroll_dir, pty);
    let Ok(until) = std::fs::read_to_string(&path) else {
        return;
    };
    let until: u64 = until.trim().parse().unwrap_or_default();
    match hub.get(pty) {
        Ok(s) if s.exited().is_none() => arm(
            hub,
            pty.to_string(),
            Duration::from_millis(until.saturating_sub(now_ms())),
        ),
        Ok(s) => {
            hub.sessions.lock().remove(pty);
            s.remove_files();
            let _ = std::fs::remove_file(&path);
        }
        // With a scrollback it may still be on its way from the keeper.
        Err(_) if hub.scroll_dir.join(format!("{pty}.bin")).exists() => {}
        Err(_) => {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// One process of the computer.
pub(crate) struct Proc {
    pid: u32,
    ppid: u32,
    args: Vec<String>,
}

#[cfg(unix)]
pub(crate) fn processes() -> Option<Vec<Proc>> {
    let out = std::process::Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,stat=,args="])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut f = line.split_whitespace();
                let pid = f.next()?.parse().ok()?;
                let ppid = f.next()?.parse().ok()?;
                // A process that ended and waits to be reaped runs nothing.
                if f.next()?.starts_with('Z') {
                    return None;
                }
                Some(Proc {
                    pid,
                    ppid,
                    args: f.map(str::to_string).collect(),
                })
            })
            .collect(),
    )
}

#[cfg(windows)]
pub(crate) fn processes() -> Option<Vec<Proc>> {
    let rows = atlas_core::sys::process_rows();
    (!rows.is_empty()).then(|| {
        rows.into_iter()
            .map(|r| Proc {
                pid: r.pid,
                ppid: r.ppid,
                args: vec![r.exe],
            })
            .collect()
    })
}

pub(crate) fn program_of(arg: &str) -> &str {
    let name = arg.rsplit(['/', '\\']).next().unwrap_or(arg);
    let name = name.trim_start_matches('-');
    name.strip_suffix(".exe").unwrap_or(name)
}

/// A server an agent talks to over its standard streams: part of the agent, not work the person started.
fn is_plumbing(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| {
        a == "mcp"
            || a == "--stdio"
            || ["mcp-server", "mcp_server", "language-server"]
                .iter()
                .any(|n| a.contains(n))
    })
}

/// What a command is called: its program and the word after it, or what a shell was told to run.
fn command_name(args: &[String]) -> String {
    let shell = |p: &str| matches!(p, "sh" | "bash" | "zsh" | "dash" | "fish");
    let mut words = args.iter();
    let Some(first) = words.next() else {
        return String::new();
    };
    let first = program_of(first);
    let mut rest = words.peekable();
    let name = if shell(first)
        && rest
            .peek()
            .is_some_and(|a| a.starts_with('-') && a.ends_with('c'))
    {
        rest.next();
        rest.map(String::as_str).collect::<Vec<_>>().join(" ")
    } else {
        match rest.next() {
            Some(a) if !a.starts_with('-') => format!("{first} {}", program_of(a)),
            _ => first.to_string(),
        }
    };
    match name.char_indices().nth(NAME_CHARS) {
        Some((i, _)) => format!("{}…", &name[..i]),
        None => name,
    }
}

/// The commands running under `root` besides `front`: the children of the two, and of the agent's own workers
/// (processes of the same program as `front`), which are followed instead of named.
fn commands(rows: &[Proc], root: u32, front: u32) -> Vec<String> {
    let own = rows
        .iter()
        .find(|p| p.pid == front)
        .and_then(|p| p.args.first())
        .map(|a| program_of(a).to_string());
    let mut queue = vec![root];
    if front != root {
        queue.push(front);
    }
    let mut named = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while let Some(parent) = queue.pop() {
        for p in rows.iter().filter(|p| p.ppid == parent && p.pid != parent) {
            if p.pid == front || p.pid == root || !seen.insert(p.pid) {
                continue;
            }
            if own.as_deref() == p.args.first().map(|a| program_of(a)) {
                queue.push(p.pid);
            } else if !is_plumbing(&p.args) {
                named.push((p.pid, command_name(&p.args)));
            }
        }
    }
    named.sort_unstable();
    named.into_iter().map(|(_, n)| n).collect()
}

const SHELLS: [&str; 12] = [
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ksh",
    "tcsh",
    "csh",
    "nu",
    "pwsh",
    "powershell",
    "cmd",
];

pub(crate) fn is_shell(program: &str) -> bool {
    SHELLS.contains(&program)
}

/// The terminal sits at the prompt of the shell it was opened on. A program that is a shell script reads as `sh`
/// with nothing in front: only a terminal opened on a shell has a prompt.
pub(crate) fn at_shell_prompt(s: &Session) -> bool {
    s.at_prompt() && s.meta.argv.first().is_none_or(|a| is_shell(program_of(a)))
}

/// Whether the program in front (`name`, `pid`) is `agent`. It may run as its interpreter
/// (`node …/claude-code/cli.js`): its command line still names it.
pub(crate) fn agent_in_front(
    agent: &str,
    name: &str,
    pid: Option<u32>,
    rows: Option<&[Proc]>,
) -> bool {
    name == agent
        || rows
            .into_iter()
            .flatten()
            .any(|p| Some(p.pid) == pid && p.args.iter().take(2).any(|a| a.contains(agent)))
}

/// `pty_running`: what ending `pty` would end. Blocking (a `ps`, the agent's session files).
///
/// `loses` is the verdict: a program in front that is not an agent at rest, an agent working or waiting, helpers or
/// commands that still run, or anything that could not be read (`known: false`; nothing is assumed stopped).
pub(crate) fn running(hub: &Hub, s: &Session) -> Value {
    if s.exited().is_some() {
        return json!({"loses": false, "known": true, "name": null, "busy": false, "helpers": 0, "commands": []});
    }
    let fg = s.foreground();
    let rows = processes();
    let mut known = fg.is_some() && rows.is_some();
    let at_prompt = at_shell_prompt(s);
    // What the hooks of this terminal's agent said last, while that agent's session lives.
    let status = s
        .meta
        .scope
        .pane_key
        .as_deref()
        .and_then(|pane| hub.agents.live_status(pane))
        .filter(|_| !at_prompt);
    let busy = status.as_ref().is_some_and(|st| {
        use crate::agents::State as A;
        matches!(st.state, A::Working | A::Waiting | A::Blocked)
    });
    let helpers = match &status {
        Some(st) => hub.agents.helpers_running(st).unwrap_or_else(|| {
            known = false;
            0
        }),
        None => 0,
    };
    let mut ran = match (&rows, s.pid, &fg) {
        (Some(rows), Some(root), Some((front, _))) => commands(rows, root, *front as u32),
        _ => Vec::new(),
    };
    let count = ran.len();
    ran.truncate(NAMED);
    let front = fg
        .as_ref()
        .filter(|_| !at_prompt)
        .map(|(_, n)| n.trim_start_matches('-').to_string());
    // An agent at rest is not lost work by itself (it continues its session); any other program in front is,
    // also one that runs where an agent's session was left.
    let own = s.meta.argv.first().map(|a| program_of(a));
    let is_agent = status.as_ref().is_some_and(|st| {
        front.as_deref().is_none_or(|f| {
            let pid = fg.as_ref().map(|(pid, _)| *pid as u32);
            Some(f) == own || agent_in_front(&st.agent, f, pid, rows.as_deref())
        })
    });
    let program = !is_agent && front.is_some();
    let name = match &status {
        Some(st) if is_agent => Some(st.agent.clone()),
        _ => front,
    };
    json!({
        "loses": !known || busy || helpers > 0 || count > 0 || program,
        "known": known,
        "name": name,
        "busy": busy,
        "helpers": helpers,
        "commands": ran,
        "command_count": count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, line: &str) -> Proc {
        Proc {
            pid,
            ppid,
            args: line.split(' ').map(str::to_string).collect(),
        }
    }

    #[test]
    fn an_agents_servers_are_not_commands_and_what_its_workers_run_is() {
        let rows = [
            p(10, 1, "/usr/local/bin/omp --resume"),
            p(11, 10, "atlas mcp"),
            p(12, 10, "node /x/typescript-language-server --stdio"),
            p(13, 10, "/usr/local/bin/omp __omp_worker_js_eval_process"),
            p(14, 13, "cargo watch -x check"),
            p(15, 10, "bash -c bun test ./a.test.ts"),
            p(16, 15, "bun test ./a.test.ts"),
        ];
        assert_eq!(
            commands(&rows, 10, 10),
            ["cargo watch", "bun test ./a.test.ts"]
        );
    }

    #[test]
    fn a_background_job_of_the_shell_counts_beside_the_program_in_front() {
        let rows = [
            p(10, 1, "-zsh"),
            p(11, 10, "vim notes"),
            p(12, 10, "sleep 600"),
        ];
        assert_eq!(commands(&rows, 10, 11), ["sleep 600"]);
    }
}

/// Through a real hostd, with the files and hooks an omp agent leaves.
#[cfg(all(test, unix))]
mod over_hostd {
    use serde_json::{Value, json};

    use crate::client::HostClient;
    use crate::mobile::tests::{daemon, post_hook};

    async fn open(c: &HostClient, dir: &std::path::Path, argv: Value) -> String {
        let r = c
            .call(
                "pty_create",
                json!({"cwd": dir, "argv": argv, "scope": {"pane_key": "p1", "tab_id": "p1"}}),
            )
            .await
            .unwrap();
        r["pty"].as_str().unwrap().to_string()
    }

    async fn running(c: &HostClient, pty: &str) -> Value {
        c.call("pty_running", json!({"pty": pty})).await.unwrap()
    }

    /// Ask until the program has had time to start what the test expects.
    async fn until(c: &HostClient, pty: &str, ok: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        let seen = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                last = running(c, pty).await;
                if ok(&last) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(seen.is_ok(), "hostd never saw it: {last}");
        last
    }

    // #1573: the reply was over 91 s earlier and six helpers were working; closing the tab asked nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_whose_reply_is_over_still_loses_its_running_helpers() {
        let tmp = tempfile::tempdir().unwrap();
        let c = daemon(tmp.path()).await;
        // An agent process that is just there, under the name the pane's agent has.
        let agent = tmp.path().join("omp");
        std::os::unix::fs::symlink("/bin/bash", &agent).unwrap();
        let pty = open(&c, tmp.path(), json!([agent, "-c", "sleep 30; true"])).await;
        let session = tmp.path().join("s.jsonl");
        let spawn = json!({"type": "message", "message": {"role": "assistant", "content": [
            {"type": "toolCall", "id": "t", "name": "task", "arguments": {"tasks": [{"name": "Scout", "agent": "scout", "task": "Map it"}]}}]}});
        std::fs::write(&session, format!("{spawn}\n")).unwrap();
        std::fs::create_dir(tmp.path().join("s")).unwrap();
        std::fs::write(tmp.path().join("s/Scout.jsonl"), "").unwrap();
        for event in ["agent_start", "agent_end"] {
            post_hook(
                tmp.path(),
                "/hook/omp",
                json!({"pane_key": "p1", "payload": {"event": event, "session_file": session, "cwd": tmp.path()}}),
            );
        }
        let v = until(&c, &pty, |v| v["helpers"] == 1).await;
        assert_eq!(v["busy"], false, "the reply is over: {v}");
        assert_eq!(v["loses"], true, "{v}");
        // What the desktop's close question reads, as hostd says it.
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/hostd/pty_running.json"
        );
        // Values, not text: the order of the keys depends on which crates are built together.
        let stored = || -> Value {
            serde_json::from_str(&std::fs::read_to_string(fixture).unwrap_or_default())
                .unwrap_or_default()
        };
        if std::env::var_os("UPDATE_FIXTURES").is_some() && stored() != v {
            std::fs::write(fixture, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        }
        assert_eq!(stored(), v);
        // The helper reports: nothing is left, the agent at rest can go.
        std::fs::write(tmp.path().join("s/Scout.md"), "done").unwrap();
        let v = until(&c, &pty, |v| v["helpers"] == 0).await;
        assert_eq!(v["commands"], json!(["sleep 30"]), "{v}");
        // The program ends with its terminal, not with the suite.
        c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_shell_at_its_prompt_loses_nothing_and_a_program_in_it_does() {
        let tmp = tempfile::tempdir().unwrap();
        let c = daemon(tmp.path()).await;
        let pty = open(&c, tmp.path(), json!(["sh"])).await;
        let v = until(&c, &pty, |v| v["known"] == true && v["name"].is_null()).await;
        assert_eq!(v["loses"], false, "{v}");
        c.call("pty_write", json!({"pty": pty, "data": "c2xlZXAgMzAK"}))
            .await
            .unwrap();
        let v = until(&c, &pty, |v| v["name"] == "sleep").await;
        assert_eq!(v["loses"], true, "{v}");
        // The program ends with its terminal, not with the suite.
        c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    }

    async fn exit_of(
        events: &mut tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
    ) -> Value {
        tokio::time::timeout(atlas_core::scaling::HANG, async {
            loop {
                let ev = events.recv().await.unwrap();
                if ev["ev"] == "pty_exit" {
                    return (*ev).clone();
                }
            }
        })
        .await
        .expect("no pty_exit")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_held_close_keeps_the_program_and_its_screen_until_restored_or_its_time() {
        let tmp = tempfile::tempdir().unwrap();
        let c = daemon(tmp.path()).await;
        let pty = open(
            &c,
            tmp.path(),
            json!(["sh", "-c", "echo screen-$$; sleep 60"]),
        )
        .await;
        let mut events = c.events();
        // Printed before the close: what is asked is whether the screen is kept.
        tokio::time::timeout(atlas_core::scaling::HANG, async {
            loop {
                let screen = c.call("pty_read", json!({"pty": pty})).await.unwrap();
                if screen["text"].as_str().unwrap().contains("screen-") {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the program printed nothing");
        c.call("pty_attach", json!({"pty": pty, "output": false}))
            .await
            .unwrap();
        let held = c
            .call("pty_close", json!({"pty": pty, "hold_ms": 60_000}))
            .await
            .unwrap();
        assert!(held["until_ms"].as_u64().is_some(), "{held}");
        let before = c.call("pty_info", json!({"pty": pty})).await.unwrap();
        assert!(
            before["exited"].is_null(),
            "still running while held: {before}"
        );
        c.call("pty_restore", json!({"pty": pty})).await.unwrap();
        let after = c.call("pty_info", json!({"pty": pty})).await.unwrap();
        assert_eq!(after["pid"], before["pid"]);
        let screen = c.call("pty_read", json!({"pty": pty})).await.unwrap();
        assert!(
            screen["text"].as_str().unwrap().contains("screen-"),
            "{screen}"
        );
        let gone = c
            .call("pty_restore", json!({"pty": pty}))
            .await
            .unwrap_err();
        assert!(gone.to_string().contains("not waiting"), "{gone}");

        c.call("pty_close", json!({"pty": pty, "hold_ms": 200}))
            .await
            .unwrap();
        let ev = exit_of(&mut events).await;
        assert_eq!(ev["by"], "closed", "{ev}");
        tokio::time::timeout(atlas_core::scaling::HANG, async {
            while c.call("pty_info", json!({"pty": pty})).await.is_ok() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("a held close never ended the terminal");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_record_of_an_ended_terminal_says_who_ended_it() {
        let tmp = tempfile::tempdir().unwrap();
        let c = daemon(tmp.path()).await;
        let mut events = c.events();
        let left = open(&c, tmp.path(), json!(["sh", "-c", "sleep 0.3; exit 3"])).await;
        c.call("pty_attach", json!({"pty": left, "output": false}))
            .await
            .unwrap();
        let ev = exit_of(&mut events).await;
        assert_eq!(
            (ev["by"].as_str(), ev["code"].as_i64()),
            (Some("exit"), Some(3)),
            "{ev}"
        );

        let shot = open(&c, tmp.path(), json!(["sh", "-c", "sleep 60"])).await;
        c.call("pty_attach", json!({"pty": shot, "output": false}))
            .await
            .unwrap();
        c.call("pty_signal", json!({"pty": shot, "signal": "HUP"}))
            .await
            .unwrap();
        let ev = exit_of(&mut events).await;
        assert_eq!(ev["by"], "signal", "{ev}");
        assert!(ev["signal"].as_str().is_some_and(|s| !s.is_empty()), "{ev}");
        let list = c.call("pty_list", json!({})).await.unwrap();
        let entry = list["ptys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pty"] == shot.as_str())
            .unwrap();
        assert_eq!(entry["exited"]["by"], "signal", "{entry}");
    }
}
