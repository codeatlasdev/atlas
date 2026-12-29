//! How an agent turn is launched, in one place: what every engine gets (`TurnCtx`), the process it is
//! described as (`command`: cwd, crewmate secrets, then hostd's own `ATLAS_*` set), where it runs
//! (`Exec`: as the crew user, or as the crewmate's own Linux user through the spawn helper, issue #200)
//! and how it is waited for (`output`, `rpc`: cancel, timeout, tree kill). The one description of the
//! atlas MCP server that each engine renders in its own config language is `McpServer`.
//!
//! Everything an engine adds is data (`Cmd`); nothing outside this file knows which executor ran it.
//! Through the helper a process gets one end of a socketpair as stdin and stdout with stderr merged into
//! stdout: there is no separate stderr, so on failure the error text is the output.

use atlas_core::sys::CommandExt as _;
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(unix)]
use super::read_lines;
#[cfg(unix)]
use super::turn_timeout;
use super::{LineSink, TextSink, ToolSink, TurnCancel, TurnProc};
use crate::crew::store::{CrewmateSession, EngineConfig};

#[cfg(unix)]
use crate::crew::spawn::client::Client;
#[cfg(unix)]
use crate::crew::spawn::protocol::{Mode, SpawnReq};

/// One process to run: what an engine adds to [`TurnCtx::command`] before [`output`] or [`rpc`] start it.
#[derive(Debug, Clone)]
pub struct Cmd {
    /// An engine binary: a bare name (`claude`) that the helper resolves in its pinned directories and
    /// the crew user finds on its `PATH`, or (tests) a path.
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: String,
}

impl Cmd {
    pub fn new(program: &str, cwd: &str) -> Self {
        Self {
            program: program.to_string(),
            args: vec![],
            env: BTreeMap::new(),
            cwd: cwd.to_string(),
        }
    }

    pub fn arg(&mut self, a: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.args.push(a.as_ref().to_string_lossy().into_owned());
        self
    }

    pub fn args<I: IntoIterator<Item = String>>(&mut self, a: I) -> &mut Self {
        self.args.extend(a);
        self
    }

    pub fn env(&mut self, k: impl Into<String>, v: impl Into<String>) -> &mut Self {
        self.env.insert(k.into(), v.into());
        self
    }

    pub fn envs<'a>(&mut self, e: impl IntoIterator<Item = (&'a String, &'a String)>) -> &mut Self {
        for (k, v) in e {
            self.env.insert(k.clone(), v.clone());
        }
        self
    }
}

/// Where a turn's processes run.
#[derive(Debug, Clone, Default)]
pub struct Exec {
    #[cfg(unix)]
    iso: Option<(Client, String)>,
    /// A dry run: the engine's turn is this recorded stream and no process may start (`engine::dry`).
    dry: Option<std::sync::Arc<super::dry::Replay>>,
    /// What this turn prints is kept as a replay file (`crew::record`): the crewmate's recording is on.
    rec: Option<std::sync::Arc<crate::crew::record::Recorder>>,
    /// Where the processes of a turn are written down while they run (`engine::turn_record`).
    turn: Option<std::sync::Arc<std::path::PathBuf>>,
    /// The engine's own process of this turn is the keeper's (`engine::held`).
    #[cfg(unix)]
    held: Option<std::sync::Arc<super::held::Held>>,
}

impl Exec {
    /// The crew user runs the process (no helper): how every crewmate ran before isolation.
    pub fn local() -> Self {
        Self::default()
    }

    /// The crewmate's own user runs it, through the helper.
    #[cfg(unix)]
    pub fn isolated(client: Client, user: String) -> Self {
        Self {
            iso: Some((client, user)),
            ..Self::default()
        }
    }

    /// The file at `path` as this turn's crewmate reads it (at most 64 KiB, a regular file, no more than the crewmate can read), or
    /// an error (its text) when it is not an isolated turn or the file cannot be read that way: not a regular file, over the cap, not
    /// readable by the crewmate, or a root helper that does not know the request. Blocking: call it from `spawn_blocking`.
    pub fn read_file_as_crewmate(&self, path: &str) -> Result<String, String> {
        #[cfg(unix)]
        {
            let (client, user) = self.iso.as_ref().ok_or("not an isolated turn")?;
            let bytes = client.read_file(user, path).map_err(|e| e.to_string())?;
            String::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Err("not an isolated turn".to_string())
        }
    }

    /// A dry run: turns are answered from `replay`, and any other process is refused.
    pub fn dry_run(replay: std::sync::Arc<super::dry::Replay>) -> Self {
        Self {
            dry: Some(replay),
            ..Self::default()
        }
    }

    /// This executor, and what the turn prints kept by `rec`.
    pub(crate) fn with_recorder(
        mut self,
        rec: Option<std::sync::Arc<crate::crew::record::Recorder>>,
    ) -> Self {
        self.rec = rec;
        self
    }

    /// This executor, and every process it starts written down under `dir` while it runs, so that a hostd started after
    /// this one was killed can end it.
    pub(crate) fn with_turn_record(mut self, dir: std::path::PathBuf) -> Self {
        self.turn = Some(std::sync::Arc::new(dir));
        self
    }

    /// This executor, with the engine's process held by the keeper.
    #[cfg(unix)]
    pub(crate) fn with_held(mut self, held: Option<std::sync::Arc<super::held::Held>>) -> Self {
        self.held = held;
        self
    }

    /// The file a held turn's MCP server reads hostd's address from, for every call: it outlives the hostd that started it.
    /// Empty otherwise.
    fn hook_endpoint_file(&self) -> String {
        #[cfg(unix)]
        if let Some(held) = &self.held {
            return held.endpoint.clone();
        }
        String::new()
    }

    /// The recorded turn of a dry run.
    pub fn replay(&self) -> Option<&std::sync::Arc<super::dry::Replay>> {
        self.dry.as_ref()
    }

    /// Whether the process runs as the crewmate's own user (through the helper).
    pub fn is_isolated(&self) -> bool {
        #[cfg(unix)]
        {
            self.iso.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
}

/// What a finished process left.
#[derive(Debug)]
pub struct Output {
    /// `None` when the code is unknown (a signal death off the helper path).
    pub code: Option<i32>,
    pub stdout: String,
    /// Empty through the helper (merged into `stdout`).
    pub stderr: String,
    /// The kernel killed the process for memory under the heavy budget (a gate, `cgroup::CapSource::Heavy`). An agent's
    /// own kill is an `Err` of [`output`] (its turn is dead); a gate's is its result, which the caller reports.
    pub oom: Option<crate::crew::spawn::cgroup::Oom>,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// The text to show when the process failed: stderr, or the merged output.
    pub fn error_text(&self) -> &str {
        if self.stderr.is_empty() {
            &self.stdout
        } else {
            &self.stderr
        }
    }
}

/// Everything one turn needs, whatever the engine.
pub struct TurnCtx<'a> {
    pub engine: &'a EngineConfig,
    pub session: CrewmateSession,
    pub prompt: &'a str,
    /// Where the engine writes what its agent reads (mcp config, codex output file, omp extension):
    /// `<store>/crew/<id>/`, or `crew-runtime/` under isolation, where the agent can read it but not
    /// change it.
    pub crewmate_dir: &'a Path,
    pub crewmate_id: &'a str,
    pub hook_port: u16,
    pub hook_token: &'a str,
    /// PTY pane key for permission prompts (`crew:<id>:<task_id>`).
    pub pane_key: &'a str,
    /// What this turn's gate must say when it reports in (`approval::State::gate_begin`): a hook or plugin that did not start
    /// from this turn's environment cannot (R16). Empty for an engine with no gate.
    pub gate_nonce: &'a str,
    /// Crewmate-scoped secrets, forwarded as env vars (hostd's `ATLAS_*` always win over them).
    pub extra_env: &'a BTreeMap<String, String>,
    pub work_dir: &'a str,
    /// Told of every finished tool call as the engine's own output reports it (each engine's stream carries them).
    pub tools: Option<&'a ToolSink<'a>>,
    /// Told of the reply's text as the engine writes it, for the engines whose stream says it (`crew::stream`).
    pub text: Option<&'a TextSink<'a>>,
    /// Fires when the task is cancelled or the crew paused: the turn's process tree ends.
    pub cancel: &'a TurnCancel,
    /// Where the turn's processes run.
    pub exec: &'a Exec,
    /// The external MCP servers the crewmate is granted besides `atlas` (`crew::capability::render`): only an engine
    /// whose every call reaches hostd's decision is given any, so the list is empty for the others.
    pub mcp: &'a [McpServer],
    /// Told `(server, status)` of an MCP server the engine could not connect, when its own output says so.
    pub health: Option<&'a HealthSink<'a>>,
    /// The crewmate's folder in hostd's store (`<store>/crew/<id>/`), where the `agui` engine keeps its files: the
    /// one engine with no process, so none of the others read it.
    pub agui_dir: Option<&'a Path>,
    /// The standing instructions of the task, for the engines that take a system prompt of their own ([`super::system_prompt`]):
    /// the rules (how to ask a person, how to keep the memory) that a summary of the conversation must never restate as
    /// something the user said. Empty: none, and the rules are in `prompt`.
    pub standing: &'a str,
}

impl TurnCtx<'_> {
    /// The env hostd owns for this turn. The one list of these names and values: the agent, the
    /// approval extension and the MCP server all read them, so a crewmate secret must never replace them.
    pub fn atlas_env(&self) -> [(&'static str, String); 7] {
        [
            // What reads the endpoint file before the environment (the crew MCP server, the git helper) must find none here, or
            // the task's own for a turn that outlives hostd: never what hostd inherited or a secret of the crewmate names.
            ("ATLAS_HOOK_ENDPOINT", self.exec.hook_endpoint_file()),
            ("ATLAS_HOOK_PORT", self.hook_port.to_string()),
            ("ATLAS_HOOK_TOKEN", self.hook_token.to_string()),
            ("ATLAS_CREWMATE_ID", self.crewmate_id.to_string()),
            ("ATLAS_PANE_KEY", self.pane_key.to_string()),
            ("ATLAS_HOOK_DECISION_SECS", "1800".to_string()),
            // This turn's own: its decisions are tied to it (`TurnCancel::for_turn`). Empty for a handle that is not a turn's.
            (
                "ATLAS_TURN_SECRET",
                self.cancel.secret().unwrap_or_default().to_string(),
            ),
        ]
    }

    /// `program` in the work dir with the crewmate's secrets, then hostd's `ATLAS_*` set on top (set
    /// last, so they win). The one place this is built, for the crew user and the helper alike.
    pub fn command(&self, program: &str) -> Cmd {
        let mut cmd = Cmd::new(program, self.work_dir);
        for (k, v) in self.extra_env {
            cmd.env(k, v);
        }
        for (k, v) in self.atlas_env() {
            cmd.env(k, v);
        }
        if !self.gate_nonce.is_empty() {
            cmd.env("ATLAS_GATE_NONCE", self.gate_nonce);
        }
        cmd
    }

    /// What starts the atlas MCP server: this executable as `atlas mcp --crewmate <id>`. A test binary is not `atlas`:
    /// there the test names the process that serves the tools in its place.
    fn mcp_command(&self) -> (String, Vec<String>) {
        #[cfg(test)]
        if let Some(over) = TEST_MCP_SERVER.get() {
            return over;
        }
        let command = atlas_exe();
        let args = vec![
            "mcp".to_string(),
            "--crewmate".into(),
            self.crewmate_id.into(),
        ];
        (command, args)
    }

    /// The atlas MCP server for this crewmate (`atlas mcp --crewmate <id>`), described once.
    pub fn mcp_server(&self) -> McpServer {
        let (command, args) = self.mcp_command();
        McpServer {
            name: crate::crew::capability::OWN.to_string(),
            command,
            args,
            // What `crew/mcp.rs` reads; the decision timeout is the agent's, not the server's.
            env: self
                .atlas_env()
                .into_iter()
                .filter(|(k, _)| *k != "ATLAS_HOOK_DECISION_SECS")
                // The turn's secret is never written to a file a sibling task of the crewmate can read: the engine's own env has
                // it, and claude passes its env to its stdio MCP servers (measured on 2.1.340).
                .filter(|(k, _)| *k != "ATLAS_TURN_SECRET")
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    /// Every MCP server of this run: hostd's own, then the granted external ones.
    pub fn mcp_servers(&self) -> Vec<McpServer> {
        let mut all = vec![self.mcp_server()];
        all.extend(self.mcp.iter().cloned());
        all
    }
}

/// The variable that says a process starts in an empty folder and not in its `cwd`, which it is told by argument. Its
/// value is the folder for a crewmate that is not isolated; the spawn helper has one of its own for an isolated one.
pub(crate) const START_IN: &str = "ATLAS_START_IN";

/// What a person reads when the server's spawn helper does not know [`START_IN`].
pub(crate) const HELPER_OUTDATED: &str = "this server's helper is older than Atlas and cannot start omp in its own folder; run on your computer: atlas crew update <your server>";

/// omp starts in an empty folder, `<dir>/launch`, and is told the project's with `--cwd`.
/// The folder is kept and only its contents go, so a start never takes it from under one still running. `dir` is hostd's
/// own engine folder of the crewmate (`crew-runtime` under isolation, which the crewmate cannot write); a crewmate that
/// is not isolated is hostd's own user, and a link found in the folder's place is removed, never followed.
pub(crate) fn start_outside(
    env: &mut BTreeMap<String, String>,
    dir: &std::path::Path,
) -> Result<(), String> {
    let empty = dir.join("launch");
    empty_out(&empty).map_err(|e| {
        format!(
            "cannot prepare the folder the engine starts in, {}: {e}",
            empty.display()
        )
    })?;
    env.insert(START_IN.into(), empty.to_string_lossy().into_owned());
    Ok(())
}

fn empty_out(dir: &std::path::Path) -> std::io::Result<()> {
    // Another start may remove the same leftover first.
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    };
    // tree-access: hostd's own engine folder (see `start_outside`); a link is seen as a link, not followed
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {
            // tree-access: the same folder, a real directory
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                // tree-access: an entry of that folder; a link is seen as a link, and of one only the link goes
                gone(match entry.file_type() {
                    // tree-access: a real directory inside it; links in it are not followed
                    Ok(t) if t.is_dir() => std::fs::remove_dir_all(path),
                    // tree-access: a file or a link itself
                    Ok(_) => std::fs::remove_file(path),
                    Err(e) => Err(e),
                })?;
            }
            return Ok(());
        }
        // tree-access: something else stands in its place: the thing itself goes
        Ok(_) => gone(std::fs::remove_file(dir))?,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    // tree-access: makes hostd's own engine folder
    std::fs::create_dir_all(dir)
}

/// Where a process of `cwd` starts. A `cwd` that is gone is kept: the spawn fails as it should.
pub(crate) fn start_dir<'a>(env: &'a BTreeMap<String, String>, cwd: &'a str) -> &'a str {
    env.get(START_IN)
        // tree-access: only asks whether the folder is there, for a crewmate that is not isolated (the helper does its own)
        .filter(|_| std::path::Path::new(cwd).is_dir())
        .map_or(cwd, String::as_str)
}

// tree-access: reached only for a crewmate that is not isolated; an isolated one runs through the spawn helper (`output_isolated`)
fn tokio_cmd(cmd: &Cmd) -> tokio::process::Command {
    // tree-access: reached only for a crewmate that is not isolated; an isolated one runs through the spawn helper (`output_isolated`)
    let mut c = tokio::process::Command::new(&cmd.program);
    c.args(&cmd.args)
        .current_dir(start_dir(&cmd.env, &cmd.cwd))
        .envs(&cmd.env);
    c.no_window();
    c
}

/// Run `cmd` as a turn (own process group, tree killed on drop, cancel and timeout) and return what it
/// printed. A process that cannot start is `"<name>: spawn failed: …"`. Whether a non-zero exit is an
/// error is the engine's call (claude still parses a result it printed).
pub async fn output(
    exec: &Exec,
    cmd: Cmd,
    cancel: &TurnCancel,
    name: &str,
) -> Result<Output, String> {
    refuse_in_dry_run(exec, name)?;
    output_lines(exec, cmd, cancel, name, None).await
}

/// A dry run starts no process: anything that is not the engine's own turn ends here.
fn refuse_in_dry_run(exec: &Exec, name: &str) -> Result<(), String> {
    if exec.dry.is_some() {
        // i18n-ignore: error text of a dry run's refusal, shown in its report
        return Err(format!(
            "{name}: a dry run starts no process (crew.dry_run.spawn)"
        ));
    }
    Ok(())
}

/// [`output`] that also tells `on_line` of each complete line of stdout as it is printed, while the
/// process runs (an engine's event stream: its tool calls reach the board and the audit as they happen).
pub async fn output_lines(
    exec: &Exec,
    cmd: Cmd,
    cancel: &TurnCancel,
    name: &str,
    on_line: Option<&mut LineSink<'_>>,
) -> Result<Output, String> {
    let Some(rec) = exec.rec.clone() else {
        return output_lines_to(exec, cmd, cancel, name, on_line).await;
    };
    let mut inner = on_line;
    let mut tee = move |line: &str| {
        rec.push_line(line);
        inner.as_deref_mut().is_none_or(|f| f(line))
    };
    output_lines_to(exec, cmd, cancel, name, Some(&mut tee)).await
}

async fn output_lines_to(
    exec: &Exec,
    cmd: Cmd,
    cancel: &TurnCancel,
    name: &str,
    on_line: Option<&mut LineSink<'_>>,
) -> Result<Output, String> {
    if let Some(replay) = &exec.dry {
        return Ok(replay.play(&cmd, on_line));
    }
    // Ended before it started (the handover of a live upgrade fires every turn, and this one was still preparing): no process.
    if cancel.is_fired() {
        return Err(format!("{name}: cancelled"));
    }
    #[cfg(unix)]
    if let Some((client, user)) = &exec.iso {
        return output_isolated(client, user, &cmd, cancel, name, on_line).await;
    }
    // Only the engine's own process, the one whose lines are read as they come: not a probe of the same turn.
    #[cfg(unix)]
    let on_line = {
        let mut on_line = on_line;
        if let Some(held) = &exec.held
            && on_line.is_some()
        {
            let lines = on_line.as_mut().map(|f| &mut **f as &mut LineSink<'_>);
            if let Some(ran) = held.run(&cmd, cancel, name, lines).await {
                return ran;
            }
        }
        on_line
    };
    let mut c = tokio_cmd(&cmd);
    // Nothing to send: a CLI that reads its stdin to the end before it starts (`omp -p`, `opencode run`, codex) gets its EOF at once
    // and not hostd's own stdin, which an open pipe or a terminal never ends (the reply summary hung on it, #1060). Through the
    // helper the same is done by closing hostd's end of the socket (`output_isolated`).
    c.stdin(std::process::Stdio::null());
    c.stdout(std::process::Stdio::piped());
    c.stderr(std::process::Stdio::piped());
    let out = TurnProc::spawn_noted(
        &mut c,
        exec.turn.as_deref().map(|d| d.as_path()),
        &cmd.env,
        start_dir(&cmd.env, &cmd.cwd),
    )
    .map_err(|e| format!("{name}: spawn failed: {e}"))?
    .output(cancel, name, on_line)
    .await?;
    Ok(Output {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        oom: None,
    })
}

/// The error for a turn whose process exited non-zero: `"<name>: exited <code>: <stderr>"`.
pub fn exit_error(name: &str, out: &Output) -> String {
    format!(
        "{name}: exited {}: {}",
        out.code.unwrap_or(-1),
        out.error_text()
    )
}

/// An engine's line protocol on stdin/stdout (omp RPC). Dropping it ends the process and everything
/// it started: the local arm kills the process group, the helper's arm signals the session's group.
pub struct Rpc {
    pub writer: Box<dyn AsyncWrite + Unpin + Send>,
    pub reader: Box<dyn AsyncRead + Unpin + Send>,
    /// Ends the process tree when dropped.
    pub guard: Box<dyn Send>,
    /// Asked once the stream has ended (the process is gone): the memory cap the kernel killed it under
    /// (#296), if it did. Only a process started through the helper has one.
    pub oom: Option<Box<dyn FnOnce() -> Option<crate::crew::spawn::cgroup::Oom> + Send>>,
}

/// Start `cmd` with its stdin and stdout connected to the caller. The process is not expected to exit
/// by itself: the engine drops the handle when the turn is over.
pub async fn rpc(exec: &Exec, cmd: Cmd, name: &str) -> Result<Rpc, String> {
    let mut rpc = rpc_inner(exec, cmd, name).await?;
    if let Some(rec) = exec.rec.clone() {
        rpc.reader = Box::new(crate::crew::record::TeeRead {
            inner: rpc.reader,
            rec,
        });
    }
    Ok(rpc)
}

async fn rpc_inner(exec: &Exec, cmd: Cmd, name: &str) -> Result<Rpc, String> {
    if let Some(replay) = &exec.dry {
        return Ok(Rpc {
            writer: Box::new(tokio::io::sink()),
            reader: Box::new(std::io::Cursor::new(replay.stdout.clone().into_bytes())),
            guard: Box::new(()),
            oom: None,
        });
    }
    #[cfg(unix)]
    if let Some((client, user)) = &exec.iso {
        return rpc_isolated(client, user, &cmd, name).await;
    }
    let _ = exec;
    let mut c = tokio_cmd(&cmd);
    c.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut proc = TurnProc::spawn_noted(
        &mut c,
        exec.turn.as_deref().map(|d| d.as_path()),
        &cmd.env,
        start_dir(&cmd.env, &cmd.cwd),
    )
    .map_err(|e| format!("{name}: spawn failed: {e}"))?;
    let stdin = proc
        .child()
        .stdin
        .take()
        .ok_or_else(|| format!("{name}: no stdin pipe"))?;
    let stdout = proc
        .child()
        .stdout
        .take()
        .ok_or_else(|| format!("{name}: no stdout pipe"))?;
    Ok(Rpc {
        writer: Box::new(stdin),
        reader: Box::new(stdout),
        // `TurnProc` kills the whole group when dropped.
        guard: Box::new(proc),
        oom: None,
    })
}

/// The turn timeout as text for an error ("2 h", or "90 s" for a test's shortened one). Only the
/// helper's arm words it (the local arm's `TurnProc` has its own message).
#[cfg(unix)]
fn timeout_text() -> String {
    let s = turn_timeout().as_secs();
    if s >= 3600 && s.is_multiple_of(3600) {
        format!("{} h", s / 3600)
    } else {
        format!("{s} s")
    }
}

#[cfg(unix)]
fn wire_req(user: &str, cmd: &Cmd) -> SpawnReq {
    let mut argv = vec![cmd.program.clone()];
    argv.extend(cmd.args.iter().cloned());
    SpawnReq {
        user: user.to_string(),
        argv,
        env: cmd.env.clone(),
        cwd: cmd.cwd.clone(),
        mode: Mode::Pipe,
        cols: 120,
        rows: 40,
        task: crate::crew::pane::task_of_env(&cmd.env),
    }
}

/// hostd's end of the helper's socketpair as an async stream.
#[cfg(unix)]
fn stream(fd: std::os::fd::OwnedFd) -> std::io::Result<tokio::net::UnixStream> {
    let s = std::os::unix::net::UnixStream::from(fd);
    s.set_nonblocking(true)?;
    tokio::net::UnixStream::from_std(s)
}

/// How many helper sessions are being started or ended (see [`Counted`]).
#[cfg(unix)]
static ENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One unit of [`ending`] for as long as it lives.
#[cfg(unix)]
struct Counted;

#[cfg(unix)]
impl Counted {
    fn new() -> Self {
        ENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

#[cfg(unix)]
impl Drop for Counted {
    fn drop(&mut self) {
        ENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// How many helper spawns are waiting for their answer, plus helper sessions that are being ended and are not gone yet: the
/// old hostd of a live upgrade waits for none before it tells its successor to go on (`runner::handoff::end_turns`). A spawn
/// counts although the turn that asked for it is gone (its future was dropped): the process it starts is ended by its job.
#[cfg(unix)]
pub(crate) fn ending() -> usize {
    ENDING.load(std::sync::atomic::Ordering::SeqCst)
}

/// A helper session that is ended (SIGKILL of its process group) when this is dropped: the helper's
/// counterpart of `TurnProc`, so a turn future dropped by a cancel or a timeout can never leave the agent,
/// or the tools it started, running as another user and spending. Like `TurnProc` it does not reach a tool
/// that left the group with `setsid`; and it never uses `Reap`, which ends every process of the crewmate,
/// a concurrent terminal agent of the same crewmate included.
#[cfg(unix)]
struct Session {
    client: Client,
    session: u64,
    live: bool,
}

#[cfg(unix)]
impl Session {
    /// The process is done by itself: its tree still goes (a tool it left behind must not outlive the turn).
    fn end(&mut self) {
        if !std::mem::replace(&mut self.live, false) {
            return;
        }
        let (client, session) = (self.client.clone(), self.session);
        // Counted until the process is gone, so a handover can wait for it (`ending`) before its exit takes this thread.
        let counted = Counted::new();
        // Off the caller's thread: the helper answers quickly, but this may run in a runtime.
        std::thread::spawn(move || {
            let _counted = counted;
            if client.signal(session, atlas_core::sys::SIGKILL).is_ok() {
                client.wait_exit(session);
            }
        });
    }
}

#[cfg(unix)]
impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(unix)]
async fn spawn_isolated(
    client: &Client,
    user: &str,
    cmd: &Cmd,
    name: &str,
) -> Result<(Session, tokio::net::UnixStream), String> {
    let req = wire_req(user, cmd);
    let c = client.clone();
    // The job owns the session from the moment the helper answers: a caller dropped while the helper is still starting the
    // process (the turn aborted) leaves the job to run on, and the result it cannot deliver is dropped here, which ends the
    // process. Counted until then, so the handover does not exit with a process the helper is about to start.
    let counted = Counted::new();
    let (session, fd, _) = tokio::task::spawn_blocking(move || {
        let (sp, fd) = c.spawn(&req)?;
        let session = Session {
            client: c,
            session: sp.session,
            live: true,
        };
        // Dropped last: a session that ends is counted by then.
        Ok::<_, std::io::Error>((session, fd, counted))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| {
        let e = e.to_string();
        if crate::crew::engine::split_code(&e).0.is_some() {
            e
        } else {
            format!("{name}: spawn failed: {e}")
        }
    })?;
    let s = stream(fd).map_err(|e| format!("{name}: {e}"))?;
    Ok((session, s))
}

#[cfg(unix)]
async fn output_isolated(
    client: &Client,
    user: &str,
    cmd: &Cmd,
    cancel: &TurnCancel,
    name: &str,
    on_line: Option<&mut LineSink<'_>>,
) -> Result<Output, String> {
    use tokio::io::AsyncWriteExt;
    let (session, mut s) = spawn_isolated(client, user, cmd, name).await?;
    let mut buf = Vec::new();
    // The child's stdin is the same socket and there is nothing to send: close hostd's write side so the engine gets its EOF.
    // `opencode run` waits for the end of a stdin that is not a terminal before it starts (measured on 2.0.16), and codex
    // reads one too; the read side stays open for what the engine prints.
    let _ = s.shutdown().await;
    let read = tokio::select! {
        r = read_lines(&mut s, &mut buf, on_line) => Ok(r),
        () = cancel.fired() => Err(format!("{name}: cancelled")),
        () = tokio::time::sleep(turn_timeout()) => Err(format!("{name}: timed out after {}", timeout_text())),
    };
    match read {
        // Dropping `session` signals the process group.
        Err(e) => Err(e),
        Ok(r) => {
            // A reset when the child dies is the normal end of a socketpair that was not closed first.
            if let Err(e) = r
                && e.kind() != std::io::ErrorKind::ConnectionReset
            {
                return Err(format!("{name}: read failed: {e}"));
            }
            let (code, oom) = finish_isolated(session, name).await?;
            Ok(Output {
                code,
                stdout: String::from_utf8_lossy(&buf).into_owned(),
                stderr: String::new(),
                oom,
            })
        }
    }
}

/// The exit of a session whose output has ended: its code, or the memory cap the kernel killed it under (what it printed
/// before is a partial turn, and "exited 137" does not say which setting to raise, #296). Its tree goes either way: a tool
/// the CLI left behind must not outlive the turn. A kill under the heavy budget (a gate) is not an error: the code comes
/// back with the cap, and the caller says it was the gate that ran out of memory.
#[cfg(unix)]
async fn finish_isolated(
    mut session: Session,
    name: &str,
) -> Result<(Option<i32>, Option<crate::crew::spawn::cgroup::Oom>), String> {
    use crate::crew::spawn::cgroup::CapSource;
    let (c, sid) = (session.client.clone(), session.session);
    let code = tokio::task::spawn_blocking(move || c.wait_exit(sid))
        .await
        .map_err(|e| e.to_string())?;
    let c = session.client.clone();
    if let Ok(Ok((_, _, Some(oom)))) = tokio::task::spawn_blocking(move || c.wait_oom(sid)).await {
        session.end();
        if oom.source == CapSource::Heavy {
            return Ok((code, Some(oom)));
        }
        return Err(format!(
            "{name}: {}",
            crate::crew::spawn::cgroup::oom_reason(oom)
        ));
    }
    session.end();
    Ok((code, None))
}

/// Run `cmd` as the crewmate through the helper with `input` on its stdin (closed after it, so a program that reads to the
/// end gets its EOF) and return what it printed, stdout and stderr merged, at most `max` bytes. Not an engine turn: no
/// cancel handle and its own `timeout`. Dropping the future ends the process tree, like [`output`]. What `capture` runs
/// its runner with (`crew::capture`), which is a script that takes a JSON document on stdin and prints a report.
#[cfg(unix)]
pub(crate) async fn output_with_input(
    client: &Client,
    user: &str,
    cmd: &Cmd,
    input: &[u8],
    timeout: std::time::Duration,
    max: u64,
    name: &str,
) -> Result<Output, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (session, mut s) = spawn_isolated(client, user, cmd, name).await?;
    let io = async {
        // The runner reads all of stdin before it prints; a write error means it already died, which its exit reports.
        let _ = s.write_all(input).await;
        let _ = s.shutdown().await;
        let mut out = Vec::new();
        let r = (&mut s).take(max).read_to_end(&mut out).await;
        (r, out)
    };
    let (r, out) = tokio::time::timeout(timeout, io)
        .await
        .map_err(|_| format!("{name}: timed out after {} s", timeout.as_secs()))?;
    if let Err(e) = r
        && e.kind() != std::io::ErrorKind::ConnectionReset
    {
        return Err(format!("{name}: read failed: {e}"));
    }
    let (code, oom) = finish_isolated(session, name).await?;
    Ok(Output {
        code,
        stdout: String::from_utf8_lossy(&out).into_owned(),
        stderr: String::new(),
        oom,
    })
}

/// The cap (and its setting) session `sid` was OOM-killed under, once the helper has collected its exit (it does that every
/// 100 ms, so right after the stream ended it may still be "running"; a process that is really still alive
/// is never OOM-killed, so waiting about a second is enough to tell). Blocking.
#[cfg(unix)]
fn oom_cap_of(client: &Client, sid: u64) -> Option<crate::crew::spawn::cgroup::Oom> {
    for _ in 0..10 {
        match client.wait_oom(sid) {
            Ok((true, _, cap)) => return cap,
            Ok((false, _, _)) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => return None,
        }
    }
    None
}

#[cfg(unix)]
async fn rpc_isolated(client: &Client, user: &str, cmd: &Cmd, name: &str) -> Result<Rpc, String> {
    let (session, s) = spawn_isolated(client, user, cmd, name).await?;
    let (r, w) = s.into_split();
    let (client, sid) = (session.client.clone(), session.session);
    Ok(Rpc {
        writer: Box::new(w),
        reader: Box::new(r),
        guard: Box::new(session),
        oom: Some(Box::new(move || oom_cap_of(&client, sid))),
    })
}

/// This executable, which is the crew's `atlas`: what starts hostd's MCP server and `crew mcp-exec` for the engine.
pub(crate) fn atlas_exe() -> String {
    #[cfg(test)]
    if let Some(over) = TEST_ATLAS_EXE.get() {
        return over;
    }
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "atlas".into())
}

/// Test-only: the program hostd renders for `crew mcp-exec` instead of the current executable (a test binary is not
/// `atlas`). Per test runtime, like [`TEST_MCP_SERVER`].
#[cfg(test)]
pub(crate) static TEST_ATLAS_EXE: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

/// Test-only: the command and arguments the atlas MCP server is rendered with, instead of `atlas mcp --crewmate <id>`
/// (the current executable is the test binary there). Per test runtime, like the engine program override.
#[cfg(test)]
pub(crate) static TEST_MCP_SERVER: crate::crew::test_scope::PerRuntime<(String, Vec<String>)> =
    crate::crew::test_scope::PerRuntime::new();

/// One MCP stdio server, engine-neutral. Each engine renders it in its own config language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    /// The name the engine knows it by: `atlas` for hostd's own, the registered name for an external one.
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Told `(server, status)` of an MCP server an engine could not connect.
pub type HealthSink<'a> = dyn Fn(&str, &str) + Sync + 'a;

/// claude's `--mcp-config` file: `{"mcpServers": {"<name>": {command, args, env}}}`.
pub fn claude_json(servers: &[McpServer]) -> Value {
    let entries: serde_json::Map<String, Value> = servers
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                json!({ "command": s.command, "args": s.args, "env": s.env }),
            )
        })
        .collect();
    json!({ "mcpServers": entries })
}

/// omp's `.mcp.json` of an extension package: `{"mcpServers": {"<name>": {type, command, args, env}}}`. omp has no
/// flag for a server of one run; it reads the servers an extension package (`--extension <dir>`) brings in its own
/// `.mcp.json`, and an explicit `type: "stdio"` is its portable form (docs/mcp-config.md).
pub fn omp_json(servers: &[McpServer]) -> Value {
    let entries: serde_json::Map<String, Value> = servers
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                json!({ "type": "stdio", "command": s.command, "args": s.args, "env": s.env }),
            )
        })
        .collect();
    json!({ "mcpServers": entries })
}

impl McpServer {
    /// codex's per-run `-c key=value` overrides (values are TOML). `default_tools_approval_mode =
    /// "approve"` is required: `codex exec` has nobody to ask, so without it every call of this
    /// server is cancelled with "user cancelled MCP tool call" (openai/codex#29857, #24135).
    pub fn codex_overrides(&self) -> Vec<String> {
        let toml = |s: &str| Value::String(s.to_string()).to_string();
        let args: Vec<String> = self.args.iter().map(|a| toml(a)).collect();
        let env: Vec<String> = self
            .env
            .iter()
            .map(|(k, v)| format!("{}={}", toml(k), toml(v)))
            .collect();
        let mut out = vec![];
        for (key, value) in [
            ("command", toml(&self.command)),
            ("args", format!("[{}]", args.join(","))),
            ("env", format!("{{{}}}", env.join(","))),
            ("default_tools_approval_mode", toml("approve")),
        ] {
            out.push("-c".to_string());
            out.push(format!("mcp_servers.atlas.{key}={value}"));
        }
        out
    }

    /// opencode's config with the atlas server as `mcp.atlas`: `type: "local"`, `command: [..]`,
    /// `environment: {..}`. This is the V1 shape on purpose: V2 reads it natively ("Supported V1
    /// syntax remains quiet", opencode.ai/docs/migrate-v1), while V1 cannot read V2's `mcp.servers`
    /// (it would see a server named "servers" and run without the crew tools, silently). One shape
    /// that both majors load needs no version probe. Passed as `OPENCODE_CONFIG_CONTENT`, which
    /// opencode merges after the project's own config and never writes into the user's repo.
    pub fn opencode_config(&self) -> Value {
        let mut command = vec![self.command.clone()];
        command.extend(self.args.iter().cloned());
        json!({ "mcp": { "atlas": {
            "type": "local", "command": command, "environment": self.env,
        } } })
    }
}

#[cfg(test)]
mod mcp_tests {
    use super::*;

    fn atlas() -> McpServer {
        McpServer {
            name: "atlas".into(),
            command: "/usr/bin/atlas".into(),
            args: vec!["mcp".into(), "--crewmate".into(), "c1".into()],
            env: BTreeMap::from([("ATLAS_CREWMATE_ID".to_string(), "c1".to_string())]),
        }
    }

    fn linear() -> McpServer {
        McpServer {
            name: "my-lin".into(),
            command: "python3".into(),
            args: vec!["srv.py".into()],
            env: BTreeMap::from([("TEAM".to_string(), "ATL".to_string())]),
        }
    }

    // A crewmate with no registry is rendered as before: what an older hostd wrote (compared as JSON values: the key
    // order of an object depends on whether another crate of the build turns on serde_json's `preserve_order`).
    #[test]
    fn with_no_external_server_the_config_is_what_it_always_was() {
        assert_eq!(
            claude_json(&[atlas()]),
            json!({"mcpServers": {"atlas": {"args": ["mcp", "--crewmate", "c1"], "command": "/usr/bin/atlas", "env": {"ATLAS_CREWMATE_ID": "c1"}}}})
        );
        assert_eq!(
            omp_json(&[atlas()]),
            json!({"mcpServers": {"atlas": {"args": ["mcp", "--crewmate", "c1"], "command": "/usr/bin/atlas", "env": {"ATLAS_CREWMATE_ID": "c1"}, "type": "stdio"}}})
        );
        assert_eq!(
            atlas()
                .codex_overrides()
                .iter()
                .filter(|a| a.starts_with("mcp_servers.atlas."))
                .count(),
            4
        );
    }

    #[test]
    fn an_external_server_is_one_more_entry_under_its_own_name() {
        let both = [atlas(), linear()];
        let claude = claude_json(&both);
        assert_eq!(claude["mcpServers"]["my-lin"]["command"], "python3");
        assert_eq!(claude["mcpServers"]["atlas"]["command"], "/usr/bin/atlas");
        let omp = omp_json(&both);
        assert_eq!(omp["mcpServers"]["my-lin"]["type"], "stdio");
        assert_eq!(omp["mcpServers"]["my-lin"]["env"]["TEAM"], "ATL");
    }
}
