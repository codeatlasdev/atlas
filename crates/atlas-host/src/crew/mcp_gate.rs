//! `atlas crew mcp-gate -- <command> [args]...` (#1117): the first process of an MCP server that needs a secret. It starts
//! `<command>` (`atlas crew secret exec ...`, which leases the secret and starts the server) **only once the engine sends
//! `initialize`**. It is a narrowing and nothing else: it never makes a lease reusable, and a start that never initializes gets
//! nothing.
//!
//! omp 19.5.1 probes the protocol by starting the server up to three times: `initialize` (then, once answered, `initialized` and
//! `server/discover`); `server/discover` alone; then the classic `initialize` and `tools/list`. Before this gate every start was a
//! lease. Now:
//!
//! * `server/discover` is answered here, with the error any server that does not know it gives (`-32601`), and never reaches the
//!   server. A start that sends nothing else (omp's second) ends on its own: **nothing was leased and no process holds the
//!   value**. The same for any start that never sends `initialize`.
//! * At `initialize` the command starts, and what was read is replayed to it **byte for byte** (only the lines the gate answered
//!   itself are left out); from then on stdin goes to it as it comes, and its stdout and stderr are the engine's own.
//!
//! The starts that do send `initialize` (omp's first and third) still lease, each its own: only omp can stop the first one, which
//! sends `initialize` to the real server before it asks anything else.
//!
//! **Framing.** The gate reads what the MCP stdio transport sends: one JSON-RPC message per line, newline-delimited. An engine that
//! frames differently (Content-Length headers) never produces a line the gate takes for `initialize`, so it fails closed: nothing
//! starts. The same when nothing initializes within [`WAIT`], or when what was read before it passes [`MAX_READ`]: the gate ends
//! with exit code 0 and starts nothing.
//!
//! The gate holds no secret: the lease is made by the command it starts, into that command's environment. Signals the engine
//! sends the gate (`SIGTERM`, `SIGINT`, `SIGHUP`) go to the command, as they did when it was the engine's direct child.

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long the gate waits for `initialize` before it gives up and starts nothing.
pub const WAIT: Duration = Duration::from_secs(60);

/// How much the gate keeps of what it read before `initialize` (a line not yet ended, plus the lines held): past it nothing starts.
pub const MAX_READ: usize = 1 << 20;

/// The error a server answers a method it does not know.
const METHOD_NOT_FOUND: i64 = -32601;

/// What the gate has read of the engine's messages: newline-delimited JSON-RPC, as an MCP stdio server speaks it.
#[derive(Default)]
struct Gate {
    /// The bytes of a line not yet complete.
    partial: Vec<u8>,
    /// How much of `partial` has been searched for a newline.
    scanned: usize,
    /// What was read passed [`MAX_READ`]: nothing starts.
    refused: bool,
    /// What goes to the command, byte for byte: every complete line the gate did not answer itself.
    held: Vec<u8>,
    /// `initialize` was read: the engine is starting the server.
    initialized: bool,
}

impl Gate {
    /// Take `bytes` from the engine; a `server/discover` request is answered on `reply`. Stops at the line of `initialize`: what
    /// follows it is for the command, held as it came.
    fn feed(&mut self, bytes: &[u8], reply: &mut impl Write) -> io::Result<()> {
        self.partial.extend_from_slice(bytes);
        while !self.initialized {
            let Some(at) = self.partial[self.scanned..]
                .iter()
                .position(|b| *b == b'\n')
            else {
                self.scanned = self.partial.len();
                break;
            };
            let end = self.scanned + at;
            self.scanned = 0;
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            let message = serde_json::from_slice::<Value>(&line).ok();
            match message.as_ref().and_then(|m| m["method"].as_str()) {
                Some("server/discover") => {
                    // A request has an id; a notification is dropped without an answer.
                    if let Some(id) = message.as_ref().and_then(|m| m.get("id")) {
                        let error = json!({
                            "jsonrpc": "2.0", "id": id,
                            "error": {"code": METHOD_NOT_FOUND, "message": "method not found: server/discover"},
                        });
                        writeln!(reply, "{error}")?;
                        reply.flush()?;
                    }
                    continue;
                }
                Some("initialize") => self.initialized = true,
                _ => {}
            }
            self.held.extend_from_slice(&line);
        }
        self.refused = self.held.len() + self.partial.len() > MAX_READ;
        Ok(())
    }
}

/// Read `input` until the engine sends `initialize`, then run `argv` with what was read and the rest of `input` on its stdin.
/// Returns its exit code, or 0 when the engine ended without initializing (nothing was started).
fn serve(
    argv: &[String],
    input: mpsc::Receiver<Vec<u8>>,
    reply: &mut impl Write,
) -> Result<i32, String> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| "mcp-gate: no command to run".to_string())?;
    let mut gate = Gate::default();
    let deadline = Instant::now() + WAIT;
    while !gate.initialized {
        // The engine ended it, never initialized, said too much first, or took too long: nothing is leased.
        let Ok(bytes) = input.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        else {
            return Ok(0);
        };
        if gate.feed(&bytes, reply).is_err() || gate.refused {
            return Ok(0);
        }
    }
    // A signal between the spawn and the child's pid being known would be lost: hold them for that moment.
    #[cfg(unix)]
    let held_signals = HeldSignals::new();
    // tree-access: starts the engine's own wrapper (`atlas crew secret exec`) as the crewmate, by the owner's definition
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("mcp-gate: cannot start {program}: {e}"))?;
    #[cfg(unix)]
    {
        CHILD.store(child.id() as i32, std::sync::atomic::Ordering::Relaxed);
        drop(held_signals);
    }
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let Gate { held, partial, .. } = gate;
    std::thread::spawn(move || {
        #[cfg(unix)]
        block_signals();
        // The child may end first (a lease refused): its end is the exit code, a broken pipe is not news.
        if stdin.write_all(&held).is_err() || stdin.write_all(&partial).is_err() {
            return;
        }
        for bytes in input {
            if stdin.write_all(&bytes).is_err() {
                return;
            }
        }
    });
    let status = child
        .wait()
        .map_err(|e| format!("mcp-gate: {program}: {e}"))?;
    #[cfg(unix)]
    if let Some(sig) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return Ok(128 + sig);
    }
    Ok(status.code().unwrap_or(1))
}

/// The signals the gate forwards.
#[cfg(unix)]
const FORWARDED: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// Block the forwarded signals in this thread: only the main thread takes them, so the handler never runs where a lost signal
/// could matter.
#[cfg(unix)]
fn block_signals() {
    // SAFETY: a signal set is plain memory; `pthread_sigmask` only changes this thread's mask.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for sig in FORWARDED {
            libc::sigaddset(&mut set, sig);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// The forwarded signals blocked in this thread until it is dropped, which delivers what arrived meanwhile (to the handler, with
/// the child's pid known).
#[cfg(unix)]
struct HeldSignals;

#[cfg(unix)]
impl HeldSignals {
    fn new() -> Self {
        block_signals();
        HeldSignals
    }
}

#[cfg(unix)]
impl Drop for HeldSignals {
    fn drop(&mut self) {
        // SAFETY: as in `block_signals`.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for sig in FORWARDED {
                libc::sigaddset(&mut set, sig);
            }
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        }
    }
}

/// The command the gate started, for the handlers below.
#[cfg(unix)]
static CHILD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

#[cfg(unix)]
extern "C" fn forward(sig: libc::c_int) {
    let pid = CHILD.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: `kill` and `_exit` are async-signal-safe.
    unsafe {
        if pid > 0 {
            libc::kill(pid, sig);
        } else {
            libc::_exit(128 + sig);
        }
    }
}

/// Run it: `args` is the command after `--`.
pub fn run(args: &[String]) -> Result<i32, String> {
    #[cfg(unix)]
    for sig in FORWARDED {
        // SAFETY: the handler only calls `kill` and `_exit`.
        unsafe { libc::signal(sig, forward as *const () as libc::sighandler_t) };
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        #[cfg(unix)]
        block_signals();
        let mut stdin = io::stdin().lock();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    serve(args, rx, &mut io::stdout())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
    const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    const DISCOVER: &str = r#"{"jsonrpc":"2.0","id":2,"method":"server/discover"}"#;
    const TOOLS: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#;

    fn lines(parts: &[&str]) -> String {
        parts.iter().map(|p| format!("{p}\n")).collect()
    }

    /// One start of the gate: `chunks` arrive in order and stdin then ends. The command writes `<file>.started`, then copies its
    /// stdin to `file`. Returns `(exit code, the gate's own answers, what the command got: None when it never started)`.
    fn start(chunks: &[&str]) -> (i32, String, Option<String>) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stdin");
        let script = format!("echo started > {0}.started; cat > {0}", file.display());
        let (tx, rx) = mpsc::channel();
        for c in chunks {
            tx.send(c.as_bytes().to_vec()).unwrap();
        }
        drop(tx);
        let mut reply = vec![];
        let code = serve(&s(&["sh", "-c", &script]), rx, &mut reply).unwrap();
        let started = dir.path().join("stdin.started").exists();
        let got = started.then(|| std::fs::read_to_string(&file).unwrap_or_default());
        (code, String::from_utf8(reply).unwrap(), got)
    }

    // omp's second start is `server/discover` alone: it is answered with the error any server gives, and the command never starts.
    #[test]
    fn a_bare_discover_is_answered_and_starts_nothing() {
        let (code, reply, got) = start(&[&lines(&[DISCOVER])]);
        assert_eq!((code, got), (0, None));
        let v: Value = serde_json::from_str(reply.trim()).unwrap();
        assert_eq!(
            (v["id"].clone(), v["error"]["code"].clone()),
            (json!(2), json!(-32601))
        );
        assert_eq!(reply.lines().count(), 1, "{reply}");
    }

    // A start that never sends `initialize` (work with no handshake, garbage, nothing, an `initialize` whose line never ends) leases
    // nothing, however long its stdin stays open before the engine ends it.
    #[test]
    fn a_start_that_never_sends_initialize_starts_nothing() {
        for chunks in [
            vec![lines(&[TOOLS, INITIALIZED])],
            vec![lines(&[TOOLS]), lines(&[TOOLS])],
            vec!["not json\n".to_string()],
            vec![],
            vec![INIT.to_string()],
        ] {
            let chunks: Vec<&str> = chunks.iter().map(String::as_str).collect();
            assert_eq!(start(&chunks).2, None, "{chunks:?}");
        }
    }

    // The classic start: what was sent goes to the command as it was, however the bytes were cut across reads (inside a line too).
    #[test]
    fn the_start_that_initializes_gets_what_was_sent_byte_for_byte() {
        let sent = lines(&[INIT, INITIALIZED, TOOLS]);
        for cut in [1, 40, INIT.len(), INIT.len() + 1, sent.len() - 1] {
            let (a, b) = sent.split_at(cut);
            let (code, reply, got) = start(&[a, b]);
            assert_eq!(
                (code, reply.as_str(), got.as_deref()),
                (0, "", Some(sent.as_str())),
                "cut at {cut}"
            );
        }
    }

    // claude asks `server/discover` first and `initialize` after, in one write: it is served, the command never sees the discover.
    #[test]
    fn initialize_after_discover_is_served_and_the_command_never_sees_the_discover() {
        let (code, reply, got) = start(&[&lines(&[DISCOVER, INIT]), &lines(&[INITIALIZED, TOOLS])]);
        assert_eq!(code, 0);
        assert!(reply.contains("-32601"), "{reply}");
        assert_eq!(got, Some(lines(&[INIT, INITIALIZED, TOOLS])));
    }

    // omp's first start: `initialize` alone and then, once it is answered, `initialized` and `server/discover`: the discover that
    // follows `initialize` is the server's to answer.
    #[test]
    fn a_discover_after_initialize_goes_to_the_command() {
        let (code, reply, got) = start(&[&lines(&[INIT]), &lines(&[INITIALIZED, DISCOVER])]);
        assert_eq!((code, reply.as_str()), (0, ""));
        assert_eq!(got, Some(lines(&[INIT, INITIALIZED, DISCOVER])));
    }

    // F3: what is read before `initialize` is bounded: a line that never ends, or many lines that are not `initialize`, past the cap
    // start nothing (and the search for a newline looks at each byte once).
    #[test]
    fn what_is_read_before_initialize_is_bounded() {
        let chunk = vec![b'x'; 64 * 1024];
        let (tx, rx) = mpsc::channel();
        for _ in 0..(MAX_READ / chunk.len() + 2) {
            tx.send(chunk.clone()).unwrap();
        }
        // Not dropped: a gate that kept reading would wait for the rest. It stops at the cap.
        assert_eq!(
            serve(&s(&["sh", "-c", "exit 9"]), rx, &mut vec![]).unwrap(),
            0
        );
        drop(tx);

        let (tx, rx) = mpsc::channel();
        let line = format!("{TOOLS}\n").into_bytes();
        for _ in 0..(MAX_READ / line.len() + 2) {
            tx.send(line.clone()).unwrap();
        }
        tx.send(lines(&[INIT]).into_bytes()).unwrap();
        assert_eq!(
            serve(&s(&["sh", "-c", "exit 9"]), rx, &mut vec![]).unwrap(),
            0
        );
        let mut gate = Gate::default();
        gate.feed(&chunk, &mut vec![]).unwrap();
        gate.feed(&chunk, &mut vec![]).unwrap();
        assert_eq!(gate.scanned, 2 * chunk.len());
    }

    // What the engine sends after the command started goes on to it, and its exit code is the gate's.
    #[test]
    fn what_follows_the_start_reaches_the_command_and_its_exit_code_is_returned() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("stdin");
        let (tx, rx) = mpsc::channel();
        tx.send(lines(&[INIT]).into_bytes()).unwrap();
        let later = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            tx.send(lines(&[TOOLS]).into_bytes()).unwrap();
        });
        let script = format!("cat > {}; exit 7", file.display());
        let code = serve(&s(&["sh", "-c", &script]), rx, &mut vec![]).unwrap();
        later.join().unwrap();
        assert_eq!(code, 7);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            lines(&[INIT, TOOLS])
        );
        assert!(serve(&[], mpsc::channel().1, &mut vec![]).is_err());
    }
}
