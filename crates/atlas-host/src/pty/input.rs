//! Keys and pastes on their way to the program (#1573).
//!
//! A program that does not read fills its terminal's input buffer, and writing to it then blocks. The request loop
//! used to do that write itself, so one such program stopped every later request of the app's one connection. Input
//! now waits in a queue of its terminal, in order and whole, and a thread of its own writes it. The thread exists
//! only while there is input, and ends [`LINGER`] after the last of it.
//!
//! On Unix that thread never sleeps in `write`: Linux does not wake such a write when the program ends, and closing the
//! terminal would leave the thread and its fd for good. It sleeps in `poll`, on the terminal and on a wake pipe.
//!
//! The queue is memory only: a hostd that dies or is replaced loses it. `<id>.unsent` is there while input waits, so
//! that the next hostd can say that it may not have arrived (`input_lost`). It is never typed again.

use std::collections::VecDeque;
use std::io::ErrorKind;
#[cfg(windows)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use atlas_core::progress::Coded;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::{Condvar, Mutex};
use serde_json::{Value, json};

#[cfg(unix)]
use super::stop::Stop;
use super::{Out, Session};
use crate::protocol::reply_failure;
use crate::server::Hub;
use atlas_core::progress::Failure;

/// No terminal keeps more unread input than this.
const LIMIT: usize = 8 << 20;
/// The most one `write` is handed: what was queued before an interrupt stops at the next of these.
const CHUNK: usize = 1024;
/// How long the writer stays for more: typing does not start a thread per key.
const LINGER: Duration = Duration::from_secs(2);
/// Input that has not moved for this long is waiting on the program, and the person is told.
const WAITING: Duration = Duration::from_secs(2);
/// Input that has not moved for this long is behind: a Ctrl-C would not reach the program in its turn.
const BEHIND: Duration = Duration::from_millis(200);

pub const INPUT_FULL: &str = "pty.input_full";

/// The refusal of input that does not fit. Nothing of it was taken.
pub(crate) fn full(pty: &str) -> Coded {
    Coded::new(
        INPUT_FULL,
        json!({"pty": pty, "limit": LIMIT}),
        "not typed: the program has not read what was already sent to it",
    )
}

/// What input is written to: the pty master, or the program's stdin in pipe mode.
#[cfg(unix)]
pub(super) type Writer = std::fs::File;
#[cfg(windows)]
pub(super) type Writer = Box<dyn Write + Send>;

pub(super) struct Input {
    state: Mutex<State>,
    more: Condvar,
    mark: PathBuf,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Vec<u8>>,
    /// Queued and not written yet.
    bytes: usize,
    /// Kept here while no thread writes.
    writer: Option<Writer>,
    writing: bool,
    /// When input last moved, or began to wait; `None` with nothing to write.
    since: Option<Instant>,
    /// Moves when what was queued is dropped.
    epoch: u64,
    /// Ends the writer's wait for room, while it runs.
    #[cfg(unix)]
    wake: Option<Arc<Stop>>,
    watched: bool,
    closed: bool,
    /// `mark` is on disk for what this hostd queued.
    marked: bool,
    /// The last hostd ended with input still waiting.
    lost: bool,
}

impl State {
    fn drop_queued(&mut self) {
        self.queue.clear();
        self.bytes = 0;
        self.since = None;
        self.epoch += 1;
        #[cfg(unix)]
        if let Some(wake) = &self.wake {
            wake.set();
        }
    }

    fn waited(&self, long: Duration) -> bool {
        self.since.is_some_and(|since| since.elapsed() >= long)
    }
}

fn mark_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.unsent"))
}

impl Input {
    pub(super) fn new(dir: &Path, id: &str) -> Self {
        let mark = mark_path(dir, id);
        let state = State {
            lost: mark.exists(),
            ..State::default()
        };
        Self {
            state: Mutex::new(state),
            more: Condvar::new(),
            mark,
        }
    }

    pub(super) fn lost(&self) -> bool {
        self.state.lock().lost
    }

    fn put_mark(&self, s: &mut State) {
        // A disk that cannot take it: the input still goes, only a loss would go unsaid.
        s.marked |= std::fs::write(&self.mark, b"").is_ok();
    }

    /// The terminal is being forgotten.
    pub(super) fn forget(&self) {
        let _ = std::fs::remove_file(&self.mark);
    }

    /// The terminal ended: what waits is dropped, and the writer with its file descriptor once it lets go.
    pub(super) fn close(&self) {
        let writer = {
            let mut s = self.state.lock();
            s.closed = true;
            s.drop_queued();
            s.writer.take()
        };
        self.more.notify_all();
        drop(writer);
    }

    #[cfg(all(test, unix))]
    fn idle(&self) -> bool {
        let s = self.state.lock();
        !s.writing && s.writer.is_none()
    }
}

/// The thread's end of a terminal: where it writes, and how it is woken while the program takes nothing.
struct Hand {
    writer: Writer,
    #[cfg(unix)]
    wake: Arc<Stop>,
    /// Writes in a row that took nothing although there was said to be room.
    #[cfg(unix)]
    refused: u32,
}

impl Hand {
    /// Hand the program what it takes of `piece` now. `None`: nothing went, look at the queue again.
    #[cfg(unix)]
    fn put(&mut self, piece: &[u8]) -> std::io::Result<Option<usize>> {
        use std::os::fd::AsRawFd;
        let fd = self.writer.as_raw_fd();
        let [_, woken] = atlas_core::sys::wait_to_write(fd, self.wake.wake_fd())?;
        if woken {
            self.wake.drain();
            return Ok(None);
        }
        match atlas_core::sys::write_nowait(fd, piece) {
            Ok(n) if n > 0 => {
                self.refused = 0;
                Ok(Some(n))
            }
            Err(e) if e.kind() != ErrorKind::WouldBlock => Err(e),
            // Room was announced and nothing taken (a line discipline with a full line): wait, do not spin.
            _ => {
                self.refused = (self.refused + 1).min(7);
                let mut ready = Vec::new();
                atlas_core::sys::wait_readable(
                    &[self.wake.wake_fd()],
                    1 << self.refused,
                    &mut ready,
                )?;
                self.wake.drain();
                Ok(None)
            }
        }
    }

    /// ConPTY's pipe: closing the console ends a write that waits.
    #[cfg(windows)]
    fn put(&mut self, piece: &[u8]) -> std::io::Result<Option<usize>> {
        match self.writer.write(piece)? {
            0 => Err(ErrorKind::WriteZero.into()),
            n => {
                let _ = self.writer.flush();
                Ok(Some(n))
            }
        }
    }
}

/// The thread of one terminal. A write that fails means the terminal is gone.
fn drain(input: &Input, mut hand: Hand) {
    let mut s = input.state.lock();
    loop {
        if s.closed {
            break;
        }
        let Some(piece) = s.queue.pop_front() else {
            s.since = None;
            if std::mem::take(&mut s.marked) {
                input.forget();
            }
            if input.more.wait_for(&mut s, LINGER).timed_out() && s.queue.is_empty() && !s.closed {
                s.writer = Some(hand.writer);
                break;
            }
            continue;
        };
        let epoch = s.epoch;
        let mut rest = &piece[..];
        while !rest.is_empty() && s.epoch == epoch {
            let wrote = parking_lot::MutexGuard::unlocked(&mut s, || {
                hand.put(&rest[..rest.len().min(CHUNK)])
            });
            match wrote {
                Ok(Some(n)) => {
                    rest = &rest[n..];
                    if s.epoch == epoch {
                        s.bytes -= n;
                        s.since = Some(Instant::now());
                    }
                }
                Ok(None) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    s.closed = true;
                    s.drop_queued();
                }
            }
        }
    }
    s.writing = false;
    #[cfg(unix)]
    {
        s.wake = None;
    }
}

impl Session {
    /// Queue `data` for the program. It never blocks on the program.
    pub fn write(&self, data: &[u8]) -> Result<()> {
        self.touch();
        #[cfg(unix)]
        if self.interrupted(data) {
            return Ok(());
        }
        let mut s = self.input.state.lock();
        // i18n-ignore: the text of a failed `pty_write` reply: clients ignore it or show it as the cause, nothing parses it
        let exited = || anyhow!("exited");
        if s.closed {
            return Err(exited());
        }
        if s.bytes + data.len() > LIMIT {
            return Err(full(&self.id).into());
        }
        if !s.writing {
            let writer = match s.writer.take() {
                Some(w) => w,
                // The writer moves here for good: writing it under `io` would block everything that asks the
                // terminal anything.
                None => {
                    let mut io = self.io.lock();
                    io.as_mut()
                        .and_then(|io| io.writer.take())
                        .ok_or_else(exited)?
                }
            };
            #[cfg(unix)]
            let hand = {
                let wake = Arc::new(Stop::default());
                s.wake = Some(wake.clone());
                Hand {
                    writer,
                    wake,
                    refused: 0,
                }
            };
            #[cfg(windows)]
            let hand = Hand { writer };
            let input = self.input.clone();
            std::thread::Builder::new()
                .name(format!("pty-in-{}", &self.id[..self.id.len().min(8)]))
                .spawn(move || drain(&input, hand))?;
            s.writing = true;
        }
        s.bytes += data.len();
        s.queue.push_back(data.to_vec());
        s.since.get_or_insert_with(Instant::now);
        // What is lost from the last hostd stops being news once the person types again.
        let typed_again = std::mem::take(&mut s.lost);
        if typed_again && !s.marked {
            self.input.forget();
        }
        if s.bytes > CHUNK && !s.marked {
            self.input.put_mark(&mut s);
        }
        drop(s);
        if typed_again {
            let line = json!({"ev": "pty_input", "pty": self.id, "lost": false}).to_string();
            self.buf.lock().notify(&self.id, &line);
        }
        self.input.more.notify_one();
        Ok(())
    }

    /// Ctrl-C while input is behind, on a terminal that turns it into a signal: the signal goes now, as the kernel
    /// would have sent it had the key arrived, and what was queued before it is dropped, as the kernel drops it. A
    /// program in raw mode takes Ctrl-C as a key, and gets it in its turn: a signal would end one that is only busy.
    #[cfg(unix)]
    fn interrupted(&self, data: &[u8]) -> bool {
        if data != b"\x03" || !self.input.state.lock().waited(BEHIND) {
            return false;
        }
        let io = self.io.lock();
        let Some(fd) = io.as_ref().and_then(|io| io.master.as_ref()?.raw_fd()) else {
            return false;
        };
        // While `io` is held the fd is the pty master.
        let sent = atlas_core::sys::interrupt_terminal(fd);
        drop(io);
        if sent {
            self.input.state.lock().drop_queued();
        }
        sent
    }

    /// Tell the attached clients when input waits on the program, and when it no longer does. At most one watch
    /// per terminal, only while there is input.
    pub(crate) fn watch_input(self: &Arc<Self>) {
        {
            let mut s = self.input.state.lock();
            if s.watched || s.since.is_none() {
                return;
            }
            s.watched = true;
        }
        let session = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut told = false;
            let mut pause = BEHIND;
            loop {
                tokio::time::sleep(pause).await;
                pause = LINGER / 4;
                let Some(session) = session.upgrade() else {
                    return;
                };
                let (waiting, over) = {
                    let mut s = session.input.state.lock();
                    let waiting = s.waited(WAITING);
                    let over = s.since.is_none();
                    if over {
                        s.watched = false;
                    } else if !s.marked && s.waited(BEHIND) {
                        session.input.put_mark(&mut s);
                    }
                    (waiting, over)
                };
                if waiting != told && session.exited().is_none() {
                    told = waiting;
                    let line = json!({"ev": "pty_input", "pty": session.id, "waiting": waiting})
                        .to_string();
                    session.buf.lock().notify(&session.id, &line);
                }
                if over {
                    return;
                }
            }
        });
    }
}

/// What a person's keys do to the unsent line: `Some(true)` it holds text, `Some(false)` it was sent or cleared,
/// `None` nothing (arrows, reports of the terminal, a key that edits).
fn leaves_a_draft(data: &[u8]) -> Option<bool> {
    match data {
        // Ctrl-C and Ctrl-U empty the line.
        [3] | [21] => Some(false),
        [0x1b, rest @ ..] => {
            if rest.starts_with(b"[200~") {
                return Some(true);
            }
            // A key as the kitty protocol says it: `CSI code [; modifiers] u`.
            let key = std::str::from_utf8(rest.strip_prefix(b"[")?.strip_suffix(b"u")?).ok()?;
            let (code, mods) = key.split_once(';').unwrap_or((key, "1"));
            let code: u32 = code.split(':').next()?.parse().ok()?;
            let plain = matches!(mods.split(':').next()?, "1" | "2");
            match code {
                13 if mods == "1" => Some(false),
                32.. if plain && code != 127 => Some(true),
                _ => None,
            }
        }
        [.., b'\r'] => Some(false),
        [first, ..] if *first >= 32 && *first != 127 => Some(true),
        _ => None,
    }
}

impl Session {
    /// Note what a person typed.
    pub(crate) fn typed(&self, data: &[u8]) {
        if let Some(draft) = leaves_a_draft(data) {
            self.draft
                .store(draft, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub(crate) fn has_draft(&self) -> bool {
        self.draft.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The agent reported a prompt: whatever was typed went with it.
    pub(crate) fn draft_sent(&self) {
        self.draft
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// `pty_write`.
pub(crate) fn write_command(
    hub: &Hub,
    pty: &str,
    data: &str,
    from_agent: Option<&str>,
) -> Result<Value, Failure> {
    let bytes = B64.decode(data).map_err(|x| Failure::from(x.to_string()))?;
    let session = hub.get(pty).map_err(Failure::from)?;
    match from_agent {
        Some(caller) => crate::agent_input::check(hub, &session, caller, &bytes)?,
        None => session.typed(&bytes),
    }
    session
        .write(&bytes)
        .map_err(|e| match e.downcast::<Coded>() {
            Ok(coded) => coded.into(),
            Err(e) => Failure::from(format!("{e:#}")),
        })?;
    session.watch_input();
    Ok(json!({}))
}

/// `pty_write` from the request loop. A person's is queued inline; an agent's is checked first (a `ps`), so off the
/// loop, whose writer awaits each reply.
pub(crate) fn answer_write(
    hub: &Arc<Hub>,
    pty: String,
    data: String,
    from_agent: Option<String>,
    id: u64,
    tx: &Out,
) {
    let Some(from) = from_agent else {
        let res = write_command(hub, &pty, &data, None);
        let _ = tx.force(reply_failure(id, res));
        return;
    };
    // A hostd that handed over writes nothing for an agent: the client reconnects to the new one.
    if hub.crew.handoff.is_over() {
        let res = Err("hostd is handing over to a new version: reconnect".into());
        let _ = tx.force(reply_failure(id, res));
        return;
    }
    let (hub, tx) = (hub.clone(), tx.clone());
    tokio::task::spawn_blocking(move || {
        let res = write_command(&hub, &pty, &data, Some(&from));
        let _ = tx.force(reply_failure(id, res));
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_line_a_person_typed_stays_a_draft_until_it_is_sent_or_cleared() {
        for (keys, draft) in [
            (&b"fix the"[..], Some(true)),
            ("\u{e9}".as_bytes(), Some(true)),
            (b"\x1b[200~pasted\x1b[201~", Some(true)),
            (b"\x1b[97u", Some(true)),
            (b"\r", Some(false)),
            (b"\x1b[13u", Some(false)),
            (b"\x03", Some(false)),
            // Arrows, focus reports, a shifted Enter and backspace change nothing.
            (b"\x1b[A", None),
            (b"\x1b[I", None),
            (b"\x1b[13;2u", None),
            (b"\x7f", None),
        ] {
            assert_eq!(leaves_a_draft(keys), draft, "{keys:?}");
        }
    }
    use crate::protocol::PtyCreate;

    /// A terminal whose program never reads.
    fn deaf(dir: &std::path::Path) -> PtyCreate {
        PtyCreate {
            cwd: dir.to_string_lossy().into_owned(),
            argv: ["/bin/sh", "-c", "stty raw -echo; sleep 30"]
                .map(String::from)
                .to_vec(),
            env: Default::default(),
            cols: 80,
            rows: 24,
            scope: Default::default(),
            title: None,
            mode: Default::default(),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_a_terminal_whose_writer_waits_leaves_no_thread_and_no_fd() {
        let dir = tempfile::tempdir().unwrap();
        let s = Session::spawn(deaf(dir.path()), dir.path()).unwrap();
        s.write(&vec![b'x'; 1 << 20]).unwrap();
        assert!(!s.input.idle());
        s.kill().await;
        tokio::time::timeout(atlas_core::scaling::HANG, async {
            while !s.input.idle() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the writer never let go");
    }

    // The close must not depend on the program dying: on Linux its end does not wake a write either.
    #[tokio::test(flavor = "multi_thread")]
    async fn dropping_the_input_frees_the_writer_while_the_program_lives_and_reads_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = Session::spawn(deaf(dir.path()), dir.path()).unwrap();
        s.write(&vec![b'x'; 1 << 20]).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        s.input.close();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !s.input.idle() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the writer waits on the program");
        assert!(s.exited().is_none(), "the program was not touched");
        s.kill().await;
    }
}
