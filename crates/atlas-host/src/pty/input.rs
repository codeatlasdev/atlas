//! Keys and pastes on their way to the program (#1573).
//!
//! A program that does not read fills its terminal's input buffer, and writing to it then blocks. The request loop
//! used to do that write itself, so one such program stopped every later request of the app's one connection. Input
//! now waits in a queue of its terminal, in order and whole, and a thread of its own writes it. The thread exists
//! only while there is input, and ends [`LINGER`] after the last of it.
//!
//! The queue is memory only: a hostd that dies or is replaced loses it. `<id>.unsent` is there while input waits, so
//! that the next hostd can say that it may not have arrived (`input_lost`). It is never typed again.

use std::collections::VecDeque;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use atlas_core::progress::Coded;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::{Condvar, Mutex};
use serde_json::{Value, json};

use super::Session;
use crate::protocol::Failure;
use crate::server::Hub;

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

type Writer = Box<dyn Write + Send>;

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

/// The thread of one terminal. A write that fails means the terminal is gone.
fn drain(input: &Input, mut writer: Writer) {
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
                s.writer = Some(writer);
                s.writing = false;
                return;
            }
            continue;
        };
        let epoch = s.epoch;
        let mut rest = &piece[..];
        while !rest.is_empty() && s.epoch == epoch {
            let wrote = parking_lot::MutexGuard::unlocked(&mut s, || {
                writer.write(&rest[..rest.len().min(CHUNK)])
            });
            match wrote {
                Ok(n) if n > 0 => {
                    rest = &rest[n..];
                    if s.epoch == epoch {
                        s.bytes -= n;
                        s.since = Some(Instant::now());
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => {
                    s.closed = true;
                    s.drop_queued();
                }
            }
        }
        parking_lot::MutexGuard::unlocked(&mut s, || {
            let _ = writer.flush();
        });
    }
    s.writing = false;
    drop(s);
    drop(writer);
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
                    let io = io.as_mut().ok_or_else(exited)?;
                    std::mem::replace(&mut io.writer, Box::new(std::io::sink()))
                }
            };
            let input = self.input.clone();
            std::thread::Builder::new()
                .name(format!("pty-in-{}", &self.id[..self.id.len().min(8)]))
                .spawn(move || drain(&input, writer))?;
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

/// `pty_write`.
pub(crate) fn write_command(hub: &Hub, pty: &str, data: &str) -> Result<Value, Failure> {
    let bytes = B64.decode(data).map_err(|x| Failure::from(x.to_string()))?;
    let session = hub.get(pty).map_err(Failure::from)?;
    session
        .write(&bytes)
        .map_err(|e| match e.downcast::<Coded>() {
            Ok(coded) => coded.into(),
            Err(e) => Failure::from(format!("{e:#}")),
        })?;
    session.watch_input();
    Ok(json!({}))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::protocol::PtyCreate;

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_a_terminal_whose_writer_waits_leaves_no_thread_and_no_fd() {
        let dir = tempfile::tempdir().unwrap();
        let req = PtyCreate {
            cwd: dir.path().to_string_lossy().into_owned(),
            argv: ["/bin/sh", "-c", "stty raw -echo; sleep 30"]
                .map(String::from)
                .to_vec(),
            env: Default::default(),
            cols: 80,
            rows: 24,
            scope: Default::default(),
            title: None,
            mode: Default::default(),
        };
        let s = Session::spawn(req, dir.path()).unwrap();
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
}
