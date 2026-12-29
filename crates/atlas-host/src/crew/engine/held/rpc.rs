//! A held engine that is written to while it runs (omp's RPC): what it printed is read again from the journal, and the
//! lines an earlier hostd wrote to it are not written twice.
//!
//! The driver is run again from the start over the journal, and says the same lines in the same order: the first ones, as
//! many as `<task>.sent` counts, are passed over. A line is counted as on its way before any byte of it goes, so a hostd
//! killed inside a write leaves a turn in doubt, which is ended. So does a request to stop ([`ABORT`]): it is written when a
//! person or a held call asks, at no fixed place among the lines, and a replay could not tell which one it was.

use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll, ready};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::net::unix::pipe;

use super::{Held, Journal, Kept, file, id, journaled, open};
use crate::crew::engine::launch::{Cmd, Exec, Rpc, oom_cap_of};
use crate::crew::engine::omp::ABORT;
use crate::crew::engine::turn_timeout;
use crate::crew::spawn::cgroup::Oom;
use crate::keeper::Keeper;

/// `(on its way, gone)`: lines of the engine's input.
fn counts(mark: &std::fs::File) -> io::Result<(u64, u64)> {
    let mut b = [0u8; 16];
    let mut file = mark;
    match file.read(&mut b)? {
        0 => Ok((0, 0)),
        16 => {
            let mut n = [[0u8; 8]; 2];
            n[0].copy_from_slice(&b[..8]);
            n[1].copy_from_slice(&b[8..]);
            Ok((u64::from_le_bytes(n[0]), u64::from_le_bytes(n[1])))
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

/// How many lines the engine of `task` was given. `Err`: one was on its way, or the count cannot be read.
pub(super) fn sent(turns: &Path, task: &str) -> io::Result<u64> {
    match counts(&open(&file(turns, task, "sent"), false)?)? {
        (on_way, gone) if on_way == gone => Ok(gone),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

struct Writer {
    held: Arc<Held>,
    pipe: pipe::Sender,
    mark: std::fs::File,
    on_way: u64,
    gone: u64,
    /// The engine was asked to stop: the count stays in doubt.
    stopping: bool,
}

impl Writer {
    fn note(&self) -> io::Result<()> {
        let mut b = [0u8; 16];
        b[..8].copy_from_slice(&self.on_way.to_le_bytes());
        b[8..].copy_from_slice(&self.gone.to_le_bytes());
        self.mark.write_all_at(&b, 0)
    }
}

impl AsyncWrite for Writer {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let me = &mut *self;
        // One line at most, its newline with it.
        let line = buf
            .iter()
            .position(|b| *b == b'\n')
            .map_or(buf.len(), |i| i + 1);
        let ends = buf[..line].ends_with(b"\n");
        if me.held.written.load(Ordering::SeqCst) < me.held.recorded.load(Ordering::SeqCst) {
            if ends {
                me.held.written.fetch_add(1, Ordering::SeqCst);
            }
            return Poll::Ready(Ok(line));
        }
        me.stopping |= &buf[..line] == ABORT;
        if me.on_way == me.gone {
            me.on_way += 1;
            me.note()?;
        }
        let n = ready!(Pin::new(&mut me.pipe).poll_write(cx, &buf[..line]))?;
        if ends && n == line {
            if !me.stopping {
                me.gone = me.on_way;
                me.note()?;
            }
            me.held.written.fetch_add(1, Ordering::SeqCst);
        }
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe).poll_shutdown(cx)
    }
}

/// The journal and then the engine, one line to a read: the line being handled is the one `replaying` speaks of.
struct Reader {
    journal: Journal,
    pipe: pipe::Receiver,
    line: Vec<u8>,
    given: usize,
    ended: bool,
}

impl AsyncRead for Reader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let me = &mut *self;
        loop {
            if me.given < me.line.len() {
                let n = buf.remaining().min(me.line.len() - me.given);
                buf.put_slice(&me.line[me.given..me.given + n]);
                me.given += n;
                return Poll::Ready(Ok(()));
            }
            if let Some((mut line, newline)) = me.journal.next_line(me.ended) {
                if newline {
                    line.push(b'\n');
                }
                (me.line, me.given) = (line, 0);
                continue;
            }
            if me.ended {
                return Poll::Ready(Ok(()));
            }
            ready!(me.pipe.poll_read_ready(cx))?;
            match me.journal.read(&me.pipe) {
                Ok(0) => me.ended = true,
                // The helper's socket, not closed first, once its child died.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => me.ended = true,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
    }
}

impl Held {
    /// The pipes of the engine `cmd` under the keeper, started or taken up. `None`: the keeper could not start it.
    async fn rpc(self: &Arc<Self>, cmd: &Cmd) -> Option<Result<Rpc, String>> {
        let adopted = self.kept.lock().take();
        let (pid, task) = {
            let r = self.record.lock();
            (r.pid, r.task.clone())
        };
        let (pid, kept, on_record) = match adopted {
            Some(kept) => {
                let on_record =
                    journaled(&self.turns, &task).and_then(|j| Ok((j, sent(&self.turns, &task)?)));
                match on_record {
                    Ok((journal, lines)) => {
                        self.recorded.store(lines, Ordering::SeqCst);
                        (pid, kept, Some(journal))
                    }
                    Err(e) => {
                        self.end(pid).await;
                        return Some(Err(format!("omp: the turn's journal: {e}")));
                    }
                }
            }
            None => {
                let (me, cmd) = (self.clone(), cmd.clone());
                let (pid, kept) = tokio::task::spawn_blocking(move || me.start(&cmd))
                    .await
                    .ok()
                    .flatten()?;
                (pid, kept, None)
            }
        };
        self.holding.store(true, Ordering::SeqCst);
        let made = self.pipes(kept, on_record);
        if made.is_err() {
            self.end(pid).await;
        }
        Some(made.map_err(|e| format!("omp: {e}")))
    }

    fn pipes(self: &Arc<Self>, kept: Kept, on_record: Option<(Vec<u8>, u64)>) -> io::Result<Rpc> {
        let task = self.record.lock().task.clone();
        let mark = open(&file(&self.turns, &task, "sent"), false)?;
        let (_, gone) = counts(&mark)?;
        let stdin = kept.stdin.ok_or(io::ErrorKind::BrokenPipe)?;
        let writer = Writer {
            held: self.clone(),
            pipe: self.sender(stdin)?,
            mark,
            on_way: gone,
            gone,
            stopping: false,
        };
        let reader = Reader {
            journal: self.journal(on_record)?,
            pipe: self.receiver(kept.stdout)?,
            line: Vec::new(),
            given: 0,
            ended: false,
        };
        // Read and dropped: a pipe nobody reads fills, and the engine would stop on it.
        // The helper's one socket carries it: a second reader would take lines of the protocol.
        if self.own.is_none() {
            let mut stderr = self.receiver(kept.stderr)?;
            tokio::spawn(async move {
                let mut chunk = [0u8; 1024];
                while matches!(stderr.read(&mut chunk).await, Ok(1..)) {}
            });
        }
        let session = self.record.lock().helper;
        let oom = self
            .own
            .clone()
            .zip(session)
            .map(|((helper, ..), session)| {
                Box::new(move || oom_cap_of(&helper, session))
                    as Box<dyn FnOnce() -> Option<Oom> + Send>
            });
        Ok(Rpc {
            writer: Box::new(writer),
            reader: Box::new(reader),
            guard: Box::new(()),
            oom,
        })
    }

    /// The engine's turn is over: it and what it started end. One that is gone already may have left only its number.
    async fn finish(&self) {
        // The crewmate's own user: only the helper can end it.
        if self.own.is_some() {
            let pid = self.record.lock().pid;
            self.end(pid).await;
            return;
        }
        let pid = self.record.lock().pid;
        let keeper = self.keeper.clone();
        let task = self.record.lock().task.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let k = Keeper::at(&keeper);
            let running = k.list().ok().is_some_and(|l| {
                l.iter()
                    .any(|e| e.id == id(&task) && e.pid == pid && e.exited.is_none())
            });
            if running {
                atlas_core::sys::kill_tree(pid);
                let _ = k.signal(&id(&task), atlas_core::sys::SIGKILL);
            }
        })
        .await;
        self.end_left().await;
    }
}

impl Exec {
    /// The RPC pipes of a held turn. `None`: the caller starts the engine itself.
    pub(crate) async fn held_rpc(&self, cmd: &Cmd) -> Option<Result<Rpc, String>> {
        self.held.as_ref()?.rpc(cmd).await
    }

    /// Whether the keeper has the RPC engine of this turn.
    pub(crate) fn holding(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|h| h.holding.load(Ordering::SeqCst))
    }

    /// Whether the next line written to the engine is one an earlier hostd wrote: nothing is decided for it again.
    pub(crate) fn passes_over(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|h| h.written.load(Ordering::SeqCst) < h.recorded.load(Ordering::SeqCst))
    }

    /// How much of the turn's timeout is left: it goes on through a restart.
    pub(crate) fn turn_left(&self) -> Duration {
        let Some(held) = &self.held else {
            return turn_timeout();
        };
        let started = held.record.lock().started;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(started, |d| d.as_secs());
        turn_timeout().saturating_sub(Duration::from_secs(now.saturating_sub(started)))
    }

    /// End the engine of a held RPC turn, which does not end by itself.
    pub(crate) async fn end_held(&self) {
        if let Some(held) = &self.held {
            held.finish().await;
        }
    }
}
