//! Headless engine runners — one conversational turn per engine type.
//!
//! Each engine module implements the same contract: spawn the CLI tool,
//! parse its output, and return a [`TurnResult`] with the reply text,
//! updated session state, and optional token/cost usage.

pub mod claude;
mod claude_chat;
pub mod codex;
pub(crate) mod codex_home;
pub mod dry;
pub(crate) mod gate;
pub mod gate_cli;
#[cfg(unix)]
pub(crate) mod held;
pub(crate) mod launch;
pub mod omp;
mod omp_chat;
mod omp_extension;
pub(crate) mod omp_mcp;
pub mod opencode;
pub(crate) mod opencode_home;
pub(crate) mod sealed_home;
pub(crate) mod settings;
mod start_in;
pub(crate) mod turn_record;

pub(crate) use launch::McpServer;
pub use launch::{Exec, TurnCtx};

#[cfg(all(test, unix))]
pub(crate) mod tests;

use crate::engine_events::{ChildKind, ItemState};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::crew::store::{CrewmateSession, UsageRecord};

/// 2-hour hard timeout per crewmate task (mirrors runner::TASK_TIMEOUT).
const TASK_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

/// The turn timeout: [`TASK_TIMEOUT`], or what a test shortened it to (`TEST_TURN_TIMEOUT`).
pub(super) fn turn_timeout() -> Duration {
    #[cfg(test)]
    if let Some(d) = *TEST_TURN_TIMEOUT.lock() {
        return d;
    }
    TASK_TIMEOUT
}

/// Test-only: a shortened [`TASK_TIMEOUT`], so a test can watch a turn time out.
#[cfg(test)]
pub(crate) static TEST_TURN_TIMEOUT: parking_lot::Mutex<Option<Duration>> =
    parking_lot::Mutex::new(None);

/// Test-only: the program an engine module runs in place of its CLI (`claude`, `codex`, `opencode`,
/// `omp`), by engine kind. Unlike `TEST_ENGINE_BIN` the engine module itself still runs.
#[cfg(test)]
/// Belongs to the hostd of the test that set it (`test_scope`), not to the process.
pub(crate) static TEST_ENGINE_PROGRAM: crate::crew::test_scope::PerRuntime<(String, String)> =
    crate::crew::test_scope::PerRuntime::new();

/// The program `kind`'s module starts: its CLI name, or the test override.
pub(super) fn program(kind: &str) -> String {
    #[cfg(test)]
    if let Some((k, bin)) = TEST_ENGINE_PROGRAM.get()
        && k == kind
    {
        return bin;
    }
    kind.to_string()
}

/// Whether the engine of `kind` keeps a conversation a later task can resume (`session: continue`, #1063): every built-in agent
/// (`data/agents.json`) does; the AG-UI engine's thread is the remote agent's.
pub(crate) fn continues(kind: &str) -> bool {
    atlas_core::agents::get(kind).is_some()
}

/// How the engine carries on a conversation another running task holds (`fork` in `data/agents.json`): `Some("flag")`, in a
/// copy it makes when asked; `Some("own")`, by itself; `None`, it cannot.
pub(crate) fn fork(kind: &str) -> Option<&'static str> {
    atlas_core::agents::get(kind).and_then(|a| a.fork.as_deref())
}

/// How the engine takes the task's standing instructions as a system prompt of its own (`TurnCtx::standing`; `system_prompt` in
/// `data/agents.json`): `Some("every")` at every invocation, `--resume` included (claude); `Some("new_session")` only in a
/// session it starts, which keeps it and ignores a new one on `--resume` (omp, recorded in
/// `engine/testdata/omp_append_system_prompt.json`); `None`: the rules are in the prompt (codex, opencode).
pub(crate) fn system_prompt(kind: &str) -> Option<&'static str> {
    atlas_core::agents::get(kind).and_then(|a| a.system_prompt.as_deref())
}

/// Whether a crewmate's engine can pause for the user's approval of a tool call (`can_ask` in
/// `data/agents.json`). `claude` asks through its permission-prompt tool and `omp` through the approval
/// extension; `codex exec` and `opencode run --auto` have no approval channel here, so they only ever run
/// unattended. An unknown kind cannot ask.
pub(crate) fn can_ask(kind: &str) -> bool {
    atlas_core::agents::get(kind).is_some_and(|a| a.can_ask)
}

/// Whether a headless crewmate of engine `kind` can end its run at a held tool call and continue the same session after the
/// answer (`suspend` in `data/agents.json`). An unknown kind cannot.
pub(crate) fn suspends(kind: &str) -> bool {
    atlas_core::agents::get(kind).is_some_and(|a| a.suspend)
}

/// Whether the engine of `kind` ends its own turn when hostd answers a held call with a suspension: claude through the
/// permission tool's `interrupt`, omp through the RPC abort, both because they ask by themselves (`can_ask`). One that
/// only has hostd's gate in front of it (codex's hook, opencode's plugin) can only be denied the call, and the model goes on
/// (measured: a hook's `continue: false` does not end a codex turn, a plugin that throws gives opencode's model an error it
/// works around), so hostd ends its turn by killing the process tree. Its session is whole by then (the call is in the store
/// before the hook or the plugin runs) and `resume` continues it.
pub(crate) fn ends_its_own_turn(kind: &str) -> bool {
    can_ask(kind)
}

/// The turn of an engine that hostd cut at a held call (`ends_its_own_turn` false), as a finished one: the session it printed
/// before it was killed, no reply and no usage (the engines print their totals at the end, which never came). A turn that was
/// resuming a session continues it even when it was cut before it printed anything. `None` for a turn that was cancelled for
/// another reason, or that never printed a session on its first turn: nothing to continue.
pub(super) fn cut_at_hold(
    cancel: &TurnCancel,
    printed: Option<String>,
    session: &CrewmateSession,
) -> Option<TurnResult> {
    if !cancel.stop_requested() {
        return None;
    }
    Some(TurnResult {
        reply: String::new(),
        session: CrewmateSession {
            session_id: Some(printed.or_else(|| session.session_id.clone())?),
            session_file: None,
            created_at: session.created_at,
            fork: false,
        },
        usage: None,
        observed: None,
    })
}

/// How hostd decides the tool calls of a headless engine that cannot ask (`gate` in `data/agents.json`): `None` for
/// an engine that asks itself or that hostd does not see.
pub(crate) fn gate_of(kind: &str) -> Option<&'static str> {
    atlas_core::agents::get(kind).and_then(|a| a.gate.as_deref())
}

/// Whether every tool call of a headless crewmate's engine reaches hostd's decision (`approval::decide`): it asks by
/// itself (`can_ask`) or a gate in front of it does (`gate_of`). What the mode, `approval_supported` and the rails
/// mean for it. Whether an agent can *remove* its gate is another question: `approval::unattended_ok`.
pub(crate) fn decides(kind: &str) -> bool {
    can_ask(kind) || gate_of(kind).is_some()
}

/// A turn's cancel handle: whoever holds a clone can end the turn (`fire`), and the turn sees it
/// (`fired`). One per running task, kept in `CrewHub::turn_cancels` while the turn runs. `stop` asks the engine to end
/// the turn itself, which flushes its session (`stop_asked`: a held call was suspended, `crew::suspend`); `fire` is the
/// backstop that kills it.
#[derive(Clone)]
pub(crate) struct TurnCancel {
    kill: tokio::sync::watch::Sender<bool>,
    stop: tokio::sync::watch::Sender<bool>,
    /// What only this turn's own hook channel knows (`ATLAS_TURN_SECRET` of its engine and MCP server): the decision route
    /// accepts a call under this task's pane only with it, so another task of the crewmate, which holds the same hook token,
    /// cannot speak for this turn. `None`: a handle that is not a turn's (a stop, a login, a test's).
    secret: Option<std::sync::Arc<str>>,
    /// When the turn began (unix ms): a session a gate names for this turn must have been created after it.
    started_ms: u64,
    /// The session the engine printed for this turn, as soon as it did (opencode), for the checks that a session named by
    /// the gate is this turn's own and nobody else's (`runner::suspend`).
    printed: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
    /// The keeper holds this turn's engine (`held`): an update leaves it running.
    #[cfg_attr(windows, allow(dead_code))]
    held: std::sync::Arc<std::sync::atomic::AtomicBool>,
    leave: tokio::sync::watch::Sender<bool>,
}

impl TurnCancel {
    pub(crate) fn new() -> Self {
        Self {
            kill: tokio::sync::watch::channel(false).0,
            stop: tokio::sync::watch::channel(false).0,
            secret: None,
            started_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            printed: std::sync::Arc::default(),
            held: std::sync::Arc::default(),
            leave: tokio::sync::watch::channel(false).0,
        }
    }

    #[cfg(unix)]
    /// The handle of a turn an earlier hostd began at `started` (unix seconds), with the secret its engine already holds.
    pub(crate) fn taken_up(secret: &str, started: u64) -> Self {
        Self {
            secret: Some(secret.into()),
            started_ms: started.saturating_mul(1000),
            ..Self::new()
        }
    }

    #[cfg(unix)]
    pub(crate) fn set_held(&self) {
        self.held.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(unix)]
    pub(crate) fn is_held(&self) -> bool {
        self.held.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(unix)]
    /// Let go of the turn and leave its engine running, for the next hostd.
    pub(crate) fn leave(&self) {
        self.leave.send_replace(true);
    }

    pub(crate) fn is_left(&self) -> bool {
        *self.leave.borrow()
    }

    #[cfg(unix)]
    pub(super) async fn left(&self) {
        let mut rx = self.leave.subscribe();
        let _ = rx.wait_for(|left| *left).await;
    }

    /// When the turn began, in unix milliseconds.
    pub(crate) fn started_ms(&self) -> u64 {
        self.started_ms
    }

    /// The engine printed this turn's session.
    pub(crate) fn note_session(&self, id: &str) {
        *self.printed.lock() = Some(id.to_string());
    }

    /// The session the engine printed for this turn, if it did yet.
    pub(crate) fn printed_session(&self) -> Option<String> {
        self.printed.lock().clone()
    }

    /// The handle of one turn of a task: with a secret of its own.
    pub(crate) fn for_turn() -> Self {
        let secret = atlas_core::sys::random_hex(24).unwrap_or_else(|_| crate::paths::new_id());
        Self {
            secret: Some(secret.into()),
            ..Self::new()
        }
    }

    pub(crate) fn secret(&self) -> Option<&str> {
        self.secret.as_deref()
    }

    /// End the turn: its process tree is killed.
    pub(crate) fn fire(&self) {
        self.kill.send_replace(true);
    }

    /// Ask the engine to end the turn by itself (an engine that cannot is killed by [`fire`](Self::fire) after a grace).
    pub(crate) fn stop(&self) {
        self.stop.send_replace(true);
    }

    /// Whether [`stop`](Self::stop) was called.
    pub(crate) fn stop_requested(&self) -> bool {
        *self.stop.borrow()
    }

    /// Whether [`fire`](Self::fire) was called: a turn that is about to start looks first (a handover that ended the turns while
    /// this one was preparing must not leave a process behind).
    pub(crate) fn is_fired(&self) -> bool {
        *self.kill.borrow()
    }

    /// Resolves once [`fire`](Self::fire) was called (also when it was before this call).
    pub(super) async fn fired(&self) {
        let mut rx = self.kill.subscribe();
        let _ = rx.wait_for(|fired| *fired).await;
    }

    /// Resolves once [`stop`](Self::stop) was called.
    pub(super) async fn stop_asked(&self) {
        let mut rx = self.stop.subscribe();
        let _ = rx.wait_for(|asked| *asked).await;
    }
}

/// An engine CLI running one turn. It leads its own process group (Unix), and the whole tree is
/// killed when this is dropped: a turn future dropped by a timeout or a cancel can never leave the
/// agent (or the tools it started) running and spending.
pub(super) struct TurnProc {
    child: tokio::process::Child,
    pid: Option<u32>,
    /// The line of `turn_record` that names this process, removed when the turn is over.
    note: Option<std::path::PathBuf>,
}

impl TurnProc {
    /// Start `cmd` as a turn: own process group, tree killed on drop. Pipes are the caller's.
    pub(super) fn spawn(cmd: &mut tokio::process::Command) -> std::io::Result<Self> {
        #[cfg(unix)]
        cmd.process_group(0);
        let child = cmd.kill_on_drop(true).spawn()?;
        let pid = child.id();
        Ok(Self {
            child,
            pid,
            note: None,
        })
    }

    /// [`Self::spawn`], with the process written down under `record` while it runs (`turn_record`), under the task its
    /// environment names, working in `tree`.
    pub(super) fn spawn_noted(
        cmd: &mut tokio::process::Command,
        record: Option<&std::path::Path>,
        env: &std::collections::BTreeMap<String, String>,
        tree: &str,
    ) -> std::io::Result<Self> {
        let tree = std::path::Path::new(tree);
        let task = record.zip(crate::crew::pane::task_of_env(env));
        let intent = task
            .as_ref()
            .and_then(|(dir, task)| turn_record::intent(dir, task, tree));
        let spawned = Self::spawn(cmd).map(|mut proc| {
            proc.note = task
                .zip(proc.pid)
                .and_then(|((dir, task), pid)| turn_record::write(dir, &task, pid, tree));
            proc
        });
        if let Some(intent) = intent {
            // tree-access: hostd's own record in its store, never in a crewmate's tree
            let _ = std::fs::remove_file(intent);
        }
        spawned
    }

    pub(super) fn child(&mut self) -> &mut tokio::process::Child {
        &mut self.child
    }

    /// Kill the process and everything it started, and reap it.
    pub(super) async fn kill(&mut self) {
        self.kill_tree();
        let _ = self.child.wait().await;
    }

    fn kill_tree(&self) {
        let Some(pid) = self.pid else { return };
        // `process_group(0)` made the child's pid its group id, so this is exactly this turn's group (a tool that
        // left it with setsid is not reached, same as the pty); on Windows, the process and its descendants.
        atlas_core::sys::kill_tree(pid);
    }

    /// Wait for the process's output until it exits, `cancel` fires or the turn timeout passes; the
    /// tree is killed in the last two cases.
    pub(super) async fn output(
        mut self,
        cancel: &TurnCancel,
        label: &str,
        on_line: Option<&mut LineSink<'_>>,
    ) -> Result<std::process::Output, String> {
        let outcome = tokio::select! {
            r = wait_with_output(&mut self.child, on_line) => Ok(r),
            () = cancel.fired() => Err(format!("{label}: cancelled")),
            () = tokio::time::sleep(turn_timeout()) => Err(format!("{label}: timed out after 2 h")),
        };
        match outcome {
            Ok(r) => {
                // The CLI is done, but a tool it left behind must not outlive the turn.
                self.kill_tree();
                r.map_err(|e| format!("{label}: spawn failed: {e}"))
            }
            Err(e) => {
                self.kill().await;
                Err(e)
            }
        }
    }
}

impl Drop for TurnProc {
    fn drop(&mut self) {
        self.kill_tree();
        if let Some(note) = &self.note {
            // tree-access: hostd's own record in its store, never in a crewmate's tree
            let _ = std::fs::remove_file(note);
        }
    }
}

/// Told of each complete line the process prints to stdout, while it runs (`launch::output_lines`). It answers whether
/// the line stays in the output the engine parses when the process ends: a line that only fed a live view (a partial
/// message, 67 times the reply it spells) is dropped as it is read.
pub(crate) type LineSink<'a> = dyn FnMut(&str) -> bool + Send + 'a;

/// Read `r` to its end into `all`, telling `on_line` of every complete line as it arrives (the last one
/// without its newline too, when the stream ends); a line it does not keep is removed from `all`. Like `read_to_end`, what was read stays in `all` when
/// the read fails.
pub(crate) async fn read_lines(
    mut r: impl tokio::io::AsyncRead + Unpin,
    all: &mut Vec<u8>,
    mut on_line: Option<&mut LineSink<'_>>,
) -> std::io::Result<()> {
    use tokio::io::AsyncReadExt;
    // Read straight into `all`: a buffer of its own would live in this future, which sits inside the crew
    // command handlers' futures (a stack of 16 KiB per `wait_with_output` overflowed a worker's stack).
    let mut done = 0;
    let end = loop {
        match r.read_buf(all).await {
            Ok(0) => break Ok(()),
            Ok(_) => {}
            Err(e) => break Err(e),
        }
        if let Some(f) = on_line.as_deref_mut() {
            while let Some(i) = all[done..].iter().position(|b| *b == b'\n') {
                if f(&String::from_utf8_lossy(&all[done..done + i])) {
                    done += i + 1;
                } else {
                    all.drain(done..done + i + 1);
                }
            }
        }
    };
    if let Some(f) = on_line
        && done < all.len()
        && !f(&String::from_utf8_lossy(&all[done..]))
    {
        all.truncate(done);
    }
    end
}

/// `Child::wait_with_output` without consuming the child, so a cancelled wait can still kill it (and, on
/// Windows, the child's handle keeps its pid from being reused until the caller lets go of it): stdout and
/// stderr are read to the end while the process is waited for, stdout line by line to `on_line`.
pub(crate) async fn wait_with_output(
    child: &mut tokio::process::Child,
    on_line: Option<&mut LineSink<'_>>,
) -> std::io::Result<std::process::Output> {
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (o, e) = tokio::join!(
        async {
            match stdout.as_mut() {
                Some(p) => read_lines(p, &mut out, on_line).await,
                None => Ok(()),
            }
        },
        async {
            match stderr.as_mut() {
                Some(p) => read_lines(p, &mut err, None).await,
                None => Ok(()),
            }
        }
    );
    let status = child.wait().await?;
    o?;
    e?;
    Ok(std::process::Output {
        status,
        stdout: out,
        stderr: err,
    })
}

/// The text of a tool result: a string, or the text blocks of `[{type: "text", text}]` or of
/// `{content: [..]}` (omp's `tool_execution_end`, claude's `tool_result`, codex's MCP results).
pub(crate) fn tool_result_text(result: &serde_json::Value) -> String {
    use serde_json::Value;
    match result {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(o) => o.get("content").map(tool_result_text).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Tell `sink` of the pictures among the content blocks of a call's result, if there are any.
fn pictures_of(
    (call, tool, input): (&str, &str, &serde_json::Value),
    content: &serde_json::Value,
    sink: &ToolSink<'_>,
) {
    let sources = crate::chat::driver::pictures(content);
    if !sources.is_empty() {
        sink(ToolEvent::Pictures {
            call,
            tool,
            input,
            sources: &sources,
        });
    }
}

/// The stable names (`Task::error_code`) of the ways an engine's turn fails, so a client words the failure in its own
/// language instead of showing a provider's blob. An engine's error text is `"<code>: <message>"` ([`coded`]); the runner
/// takes the code off ([`split_code`]) and keeps the message as the task's `error`.
pub(crate) mod codes {
    /// The sign-in is missing or refused (HTTP 401/403, "not logged in"). The same string the sign-in gate uses
    /// (`engine_login::NEEDS_SIGNIN`).
    pub const NEEDS_SIGNIN: &str = "crew.engine.needs_signin";
    /// The account cannot pay for the call (a credit balance too low, an account on hold).
    pub const BILLING: &str = "crew.engine.billing";
    /// The plan's usage limit is used up; it says when it resets when the engine does.
    pub const USAGE_LIMIT: &str = "crew.engine.usage_limit";
    /// The provider refused for now (HTTP 429) and the engine's own retries are spent.
    pub const RATE_LIMITED: &str = "crew.engine.rate_limited";
    /// The configured model does not exist or the account cannot use it.
    pub const MODEL_UNAVAILABLE: &str = "crew.engine.model_unavailable";
    /// Any other error the provider or the engine reported for the turn.
    pub const PROVIDER_ERROR: &str = "crew.engine.provider_error";
    /// The engine process did not get to the point of taking the prompt.
    pub const NOT_STARTED: &str = "crew.engine.not_started";
    /// The turn ended and the agent said nothing.
    pub const NO_REPLY: &str = "crew.engine.no_reply";
    /// The engine could not continue the session the turn asked to resume (the runner starts a new one once).
    pub const SESSION_LOST: &str = "crew.engine.session_lost";
    /// The turn was still running at hostd's hard limit and was ended.
    pub const TIMEOUT: &str = "crew.engine.timeout";
    /// The server's spawn helper is older than hostd and cannot start this engine the way hostd starts it.
    pub const HELPER_OUTDATED: &str = "crew.engine.helper_outdated";

    pub(super) const ALL: [&str; 11] = [
        NEEDS_SIGNIN,
        BILLING,
        USAGE_LIMIT,
        RATE_LIMITED,
        MODEL_UNAVAILABLE,
        PROVIDER_ERROR,
        NOT_STARTED,
        NO_REPLY,
        SESSION_LOST,
        TIMEOUT,
        HELPER_OUTDATED,
    ];
}

// Contract with the clients: `testdata/crew/engine_error_codes.json` is every code an engine failure can carry; the desktop
// test (`taskOutcome.test.ts`) words each one. `UPDATE_FIXTURES=1` rewrites it.
#[cfg(test)]
#[test]
fn engine_error_codes_fixture_is_every_code() {
    let live = serde_json::json!(codes::ALL);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/crew/engine_error_codes.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        // tree-access: writes a file of this repository (the fixture the clients read), never a crewmate's tree
        std::fs::write(&path, serde_json::to_string_pretty(&live).unwrap() + "\n").unwrap();
    }
    // tree-access: reads a file of this repository (the fixture the clients read), never a crewmate's tree
    let stored: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect(
        "fixture missing: UPDATE_FIXTURES=1 cargo test -p atlas-host engine_error_codes_fixture",
    ))
    .unwrap();
    assert_eq!(
        stored, live,
        "engine_error_codes.json is stale: rerun with UPDATE_FIXTURES=1"
    );
}

/// An engine's error `message` with its stable `code`.
pub(crate) fn coded(code: &str, message: impl std::fmt::Display) -> String {
    format!("{code}: {message}")
}

/// The code an engine's error carries ([`coded`]) and the message without it. A text that does not start with one of
/// [`codes`] has no code.
pub(crate) fn split_code(error: &str) -> (Option<&'static str>, &str) {
    for code in codes::ALL {
        if let Some(rest) = error.strip_prefix(code).and_then(|r| r.strip_prefix(": ")) {
            return (Some(code), rest);
        }
    }
    (None, error)
}

/// Which of [`codes`] a provider's failure is: by the HTTP status when the engine reports one, else by what the text
/// says. Anything unknown is a provider error.
pub(crate) fn classify_failure(status: Option<u64>, text: &str) -> &'static str {
    let t = text.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&[
        "usage limit",
        "usage_limit",
        "hit your limit",
        "session limit",
    ]) {
        return codes::USAGE_LIMIT;
    }
    if status == Some(402)
        || has(&[
            "credit balance",
            "billing",
            "insufficient_quota",
            "account on hold",
        ])
    {
        return codes::BILLING;
    }
    if matches!(status, Some(401 | 403))
        || has(&[
            "not logged in",
            "authentication_error",
            "authentication_failed",
            "invalid api key",
            "invalid x-api-key",
            "unauthorized",
            "please run /login",
            "use /login",
            "no default model selected",
            "codex login",
        ])
    {
        return codes::NEEDS_SIGNIN;
    }
    if status == Some(404)
        || (has(&["model"]) && has(&["not found", "does not exist", "not_found", "may not exist"]))
    {
        return codes::MODEL_UNAVAILABLE;
    }
    if status == Some(429) || has(&["rate limit", "rate_limit"]) {
        return codes::RATE_LIMITED;
    }
    codes::PROVIDER_ERROR
}

/// Result of one conversational turn.
pub struct TurnResult {
    /// The engine's reply text.
    pub reply: String,
    /// Updated session state to persist for the next turn.
    pub session: CrewmateSession,
    /// Token/cost usage, only set when the engine reports it.
    pub usage: Option<UsageRecord>,
    /// The level and model the engine ran the session at, when it says (omp's `get_state`): what a client shows as effective.
    pub observed: Option<settings::Observed>,
}

/// Run one turn of conversation for `ctx.engine`: the engine's module launches its CLI through
/// [`launch`] (one env set, one spawn/exit path) and parses what it printed.
pub async fn run_turn(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    // Stamp created_at on first turn.
    let ctx = if ctx.session.created_at == 0 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let session = CrewmateSession {
            created_at: now,
            ..ctx.session
        };
        TurnCtx { session, ..ctx }
    } else {
        ctx
    };

    // A dry run: the recorded stream is parsed by the module of the engine that printed it, whatever the crewmate's
    // engine is (`dry`); nothing is started.
    if let Some(replay) = ctx.exec.replay() {
        return match replay.body {
            dry::Body::Claude => claude::run(ctx).await,
            dry::Body::Codex => codex::run(ctx).await,
            dry::Body::Opencode => opencode::run(ctx).await,
            dry::Body::Omp => omp::run(ctx).await,
        };
    }

    // In tests, a fake binary overrides all engine dispatch.
    // Clone out of the lock before awaiting so the guard is not held across an await point.
    #[cfg(test)]
    let test_bin = TEST_ENGINE_BIN.get();
    #[cfg(test)]
    if let Some(bin) = test_bin {
        return run_fake(&bin, ctx).await;
    }

    match ctx.engine.kind.as_str() {
        "claude" => claude::run(ctx).await,
        "codex" => codex::run(ctx).await,
        "opencode" => opencode::run(ctx).await,
        "omp" => omp::run(ctx).await,
        crate::crew::agui::engine::KIND => crate::crew::agui::engine::run(ctx).await,
        other => Err(format!("unknown engine kind '{other}'")),
    }
}

// ─── Test helpers ─────────────────────────────────────────────────────────────

/// What a turn's output says about a tool call. `id` is the engine's own id for the call (the pair of a start and an
/// end carry the same one).
pub(crate) enum ToolEvent<'a> {
    /// The agent is about to run the tool (only the engines whose stream says so before the call ends).
    Started {
        id: &'a str,
        tool: &'a str,
        input: &'a serde_json::Value,
    },
    /// The call ended: its tool, its arguments, what it printed, whether it failed.
    Finished {
        id: &'a str,
        tool: &'a str,
        input: &'a serde_json::Value,
        output: &'a str,
        failed: bool,
    },
    /// The agent began a phase of its work it names (an AG-UI `STEP_STARTED`): the task's step group from now on, the
    /// same field an agent's own title sets.
    Step(&'a str),
    /// The agent's checklist after one of its calls changed it, for an engine whose plan tool is an operation on a list
    /// hostd cannot see (omp's `todo`): its `phases`, as the call's result reports them (`engine_events::from_omp`).
    Todos(&'a serde_json::Value),
    /// Something the owner should read in the task that is not a tool call: a dialog the engine asked and hostd could not
    /// show (cancelled), a session that could not be continued. One line, added to the task's steps.
    Note(&'a str),
    /// The engine printed the id of the conversation this turn runs in (claude's `system/init`, codex's `thread.started`,
    /// opencode's first event), before the turn is over: the runner stores it at once for a turn that starts a new one.
    Session(&'a str),
    /// The engine is waiting out an error of the provider before it tries again (Claude's `system/api_retry`): why
    /// (`rate_limit`, `overloaded`, `usage_limit`), which attempt of how many, the wait, and when a usage limit resets
    /// (unix seconds) when the engine says. The task's `retrying` run event.
    Retrying {
        why: &'a str,
        attempt: u64,
        max: u64,
        delay_ms: u64,
        resets_at: Option<u64>,
    },
    /// The model started (`done: false`) or stopped thinking. Never the thought.
    Reasoning { done: bool },
    /// The call `call`, about to be reported, is a sub-agent's: it runs inside the call `parent`.
    CallParent { call: &'a str, parent: &'a str },
    /// A sub-agent of the turn changed state (the `child` run event).
    Child {
        id: &'a str,
        parent: Option<&'a str>,
        kind: ChildKind,
        name: &'a str,
        title: Option<&'a str>,
        /// The assignment it was given (`engine_events::brief`).
        brief: Option<&'a str>,
        agent: Option<&'a str>,
        state: ItemState,
        result: Option<&'a str>,
    },
    /// What happened to the run that is not a step (the `notice` run event).
    Notice {
        code: &'a str,
        params: &'a [(&'a str, &'a str)],
    },
    /// The pictures the result of the call `call` holds, each `{data, mime}` as the engine sends it (`chat::pictures`).
    /// Told before the call's end.
    Pictures {
        call: &'a str,
        tool: &'a str,
        input: &'a serde_json::Value,
        sources: &'a [serde_json::Value],
    },
    /// How many tokens of the model's context the turn holds, of how many.
    Context { used: u64, max: u64 },
}

pub(crate) type ToolSink<'a> = dyn Fn(ToolEvent<'_>) + Send + Sync + 'a;

/// What a turn's output says of the reply while it is written (`crew::stream`). Only the crewmate's own words: never a
/// model's thinking, never the partial input of a tool call, never a sub-agent's text.
pub(crate) enum TextEvent<'a> {
    /// More of the message being written. A message opens with its first delta.
    Delta(&'a str),
    /// The message is complete (the engine's own end of a message, or the end of the turn).
    End,
}

pub(crate) type TextSink<'a> = dyn Fn(TextEvent<'_>) + Send + Sync + 'a;

/// Test-only: override all engine dispatching with a fake binary.
/// Acquire `runner::TEST_BIN_LOCK` before setting to serialise tests.
#[cfg(test)]
/// Belongs to the hostd of the test that set it (`test_scope`), not to the process.
pub(crate) static TEST_ENGINE_BIN: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

/// Set (or clear) the fake engine binary used in tests.
#[cfg(all(test, unix))]
pub(crate) fn set_test_engine_bin(bin: Option<&str>) {
    TEST_ENGINE_BIN.set(bin.map(str::to_string));
}

/// Run a fake binary in place of the real engine CLI. The binary receives the
/// prompt as its first argument and its stdout is parsed as Claude-style JSON:
/// `{"type":"result","session_id":"...","result":"...","is_error":false}`.
/// Unknown shapes fall back to treating stdout as the plain reply text.
#[cfg(test)]
pub(crate) async fn run_fake(bin: &str, ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    let mut cmd = ctx.command(bin);
    // Forward session_id via arg so the fake script can detect --resume.
    if let Some(sid) = &ctx.session.session_id {
        cmd.arg("--resume").arg(sid);
    }
    cmd.arg(ctx.prompt);
    let out = launch::output(ctx.exec, cmd, ctx.cancel, "fake engine").await?;
    if !out.success() {
        return Err(format!("fake engine exited {:?}", out.code));
    }
    let text = out.stdout.as_str();
    let trimmed = text.trim();
    let v: serde_json::Value =
        serde_json::from_str(trimmed).unwrap_or(serde_json::json!({ "result": trimmed }));
    let reply = v["result"].as_str().unwrap_or(trimmed).to_string();
    let session_id = v["session_id"].as_str().map(str::to_string);
    let new_session = CrewmateSession {
        session_id,
        ..ctx.session
    };
    // A fake that reports what its turn used (`"usage": {"input_tokens": 5, "output_tokens": 1}`), so a test can spend.
    let usage = v
        .get("usage")
        .and_then(|u| serde_json::from_value::<UsageRecord>(u.clone()).ok());
    Ok(TurnResult {
        reply,
        session: new_session,
        usage,
        observed: None,
    })
}

#[cfg(test)]
mod read_tests {
    use super::*;

    // Regression: #928 first read through an 8 KiB array held across the await, twice per
    // `wait_with_output`, inside the future of every crew command that runs a process: worker threads overflowed.
    #[test]
    fn reading_lines_keeps_no_buffer_in_its_future() {
        let mut all = Vec::new();
        let fut = read_lines(tokio::io::empty(), &mut all, None);
        assert!(
            std::mem::size_of_val(&fut) < 512,
            "{}",
            std::mem::size_of_val(&fut)
        );
    }

    #[tokio::test]
    async fn every_line_is_told_once_as_it_arrives_and_the_last_without_a_newline() {
        let (mut w, r) = tokio::io::duplex(64);
        let big = "x".repeat(20_000);
        let sent = format!("a\n\n{big}\nlast");
        let writer = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            w.write_all(sent.as_bytes()).await.unwrap();
        });
        let (mut all, mut seen) = (Vec::new(), Vec::<String>::new());
        let mut on_line = |l: &str| {
            seen.push(l.to_string());
            true
        };
        read_lines(r, &mut all, Some(&mut on_line)).await.unwrap();
        writer.await.unwrap();
        assert_eq!(
            seen,
            ["a".to_string(), String::new(), big, "last".to_string()]
        );
        assert_eq!(all.len(), 2 + 1 + 20_000 + 1 + 4);
    }
}

#[cfg(test)]
mod system_prompt_tests {
    // What the real omp did with `--append-system-prompt` on a new session and on `--resume` decides how it gets the task's
    // standing rules (`system_prompt`): the recording is the evidence, not an assumption.
    #[test]
    fn omp_takes_the_rules_only_in_a_session_it_starts_because_it_ignores_a_new_append_on_resume() {
        let rec: serde_json::Value =
            serde_json::from_str(include_str!("testdata/omp_append_system_prompt.json")).unwrap();
        assert_eq!(rec["honoured_in_a_new_session"], true);
        assert_eq!(rec["new_append_applies_on_resume"], false);
        assert_eq!(rec["resumed_run"]["assistant"], "BLUE-1");
        assert_eq!(super::system_prompt("omp"), Some("new_session"));
        assert_eq!(super::system_prompt("claude"), Some("every"));
        assert_eq!(super::system_prompt("agui"), None);
    }
}
