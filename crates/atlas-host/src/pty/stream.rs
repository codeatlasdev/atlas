//! Output pipeline: reader thread → bounded channel → coalescer task, plus the
//! sinks it drives (ring/file append, title, exit).

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::json;
use tokio::sync::mpsc;

use super::master::Waiter;
use super::stop::Stop;
use super::title::{TitleParser, shown};
use super::{Buf, RING_MAX, RawOut, Session, bin_path, open_append};

const RING_DROP: usize = 64 * 1024;
pub(super) const FILE_MAX: u64 = 4 * 1024 * 1024;
const COALESCE: Duration = Duration::from_millis(8);
const COALESCE_BYTES: usize = 64 * 1024;
/// A raw reader that accepts nothing for this long is dropped (hung client): the
/// program must not freeze behind it.
const RAW_STALL: Duration = Duration::from_secs(2);
/// At most one `pty_activity` per interval while a program prints (#56: working/idle of agents without hooks).
pub(super) const ACTIVITY_EVERY: Duration = Duration::from_secs(1);

/// Throttle of `pty_activity`, one per coalescer.
#[derive(Default)]
pub(super) struct Activity {
    last: Option<std::time::Instant>,
}

impl Activity {
    /// True when output at `now` should be reported.
    pub(super) fn due(&mut self, now: std::time::Instant) -> bool {
        if self.last.is_some_and(|l| now < l + ACTIVITY_EVERY) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

pub(super) enum Msg {
    Data(Vec<u8>),
    Exit(Option<i32>),
    /// `freeze` asked the reader to stop; everything before this is flushed.
    Frozen,
}

/// The reader thread's name (15 characters at most, the kernel's limit): one per terminal, so a thread listing or a
/// wakeup count says which terminal a thread reads.
pub(super) fn reader_name(id: &str) -> String {
    format!("pty-{}", &id[..id.len().min(11)])
}

impl Session {
    /// Reader thread → bounded channel → coalescer task. `wait` blocks until the child
    /// is gone (after the reader hits EOF) and yields its code.
    pub(super) fn run(self: &Arc<Self>, reader: Box<dyn Read + Send>, wait: Waiter) {
        // Bounded (64 × 16 KiB): with a slow raw reader the thread blocks, the kernel
        // pty buffer fills, and the program waits.
        let (tx, rx) = mpsc::channel::<Msg>(64);
        // Pollable pty master (not pipe mode): lets `freeze` interrupt a blocked read.
        #[cfg(unix)]
        let poll_fd = self
            .io
            .lock()
            .as_ref()
            .and_then(|io| io.master.as_ref()?.raw_fd());
        #[cfg(windows)]
        let (poll_fd, wait) = (None, self.close_console_on_exit(wait));
        let me = self.clone();
        std::thread::Builder::new()
            .name(reader_name(&self.id))
            .spawn(move || read_loop(&me, reader, wait, poll_fd, &tx))
            .expect("spawn the pty reader thread");
        tokio::spawn(self.clone().coalesce(rx));
    }

    async fn coalesce(self: Arc<Self>, mut rx: mpsc::Receiver<Msg>) {
        let mut title = TitleParser::default();
        let mut activity = Activity::default();
        while let Some(msg) = rx.recv().await {
            let mut pending = match msg {
                Msg::Data(d) => d,
                Msg::Exit(code) => {
                    self.finish(code);
                    return;
                }
                Msg::Frozen => {
                    self.ack_frozen();
                    return;
                }
            };
            let deadline = tokio::time::Instant::now() + COALESCE;
            let mut exit = None;
            let mut frozen = false;
            while pending.len() < COALESCE_BYTES {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Some(Msg::Data(d))) => pending.extend_from_slice(&d),
                    Ok(Some(Msg::Exit(code))) => {
                        exit = Some(code);
                        break;
                    }
                    Ok(Some(Msg::Frozen)) => {
                        frozen = true;
                        break;
                    }
                    Ok(None) | Err(_) => break,
                }
            }
            if let Some(t) = title.feed(&pending) {
                self.set_title(shown(t));
            }
            if !pending.is_empty() && activity.due(std::time::Instant::now()) {
                let line = json!({"ev": "pty_activity", "pty": self.id}).to_string();
                self.buf.lock().notify(&self.id, &line);
            }
            for (conn, out) in self.publish(&pending) {
                if !send_raw(&out, &pending).await {
                    self.buf.lock().raw.remove(&conn);
                }
            }
            if let Some(code) = exit {
                self.finish(code);
                return;
            }
            if frozen {
                self.ack_frozen();
                return;
            }
        }
    }

    /// ConPTY opens by asking the terminal where the cursor is (`ESC [ 6 n`) and holds the
    /// program until it hears back. hostd answers for the fresh console (row 1, column 1) and
    /// keeps the query from the terminals: a session nobody watches yet still starts, and a
    /// watching terminal does not answer a second time (its reply would reach the shell as
    /// typed text). Only the first output is looked at; later queries belong to programs.
    fn answer_startup_query(&self, first: &mut Vec<u8>) {
        const DSR: &[u8] = b"[6n";
        if let Some(i) = first.windows(DSR.len()).position(|w| w == DSR) {
            first.drain(i..i + DSR.len());
            let _ = self.write(b"[1;1R");
        }
    }

    fn ack_frozen(&self) {
        if let Some(tx) = self.frozen.lock().take() {
            let _ = tx.send(());
        }
    }

    /// The scrollback file, written by the reader thread itself, not by the coalescer: a hostd killed loses at most
    /// [`PERSIST_BYTES`] and one read (#1568).
    pub(super) fn persist(self: &Arc<Self>, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.touch();
        let mut b = self.buf.lock();
        b.file_len += bytes.len() as u64;
        // Not while a rewrite runs: writing every byte to the file that is about to be replaced, beside its fsync, cost
        // a fifth of the throughput of a flood.
        if b.trim.is_none()
            && let Some(f) = b.file.as_mut()
        {
            let _ = f.write_all(bytes);
        }
        if let Some(since) = b.trim.as_mut() {
            since.extend_from_slice(bytes);
            // Restore reads the file's tail (the last `RING_MAX` bytes): a rewrite that is slow
            // (fsync under writeback pressure) must not hold more than that. Dropped in
            // `RING_DROP` steps like the ring, not a 2 MiB memmove per chunk under the lock.
            if since.len() > RING_MAX {
                let n = (since.len() - RING_MAX).div_ceil(RING_DROP) * RING_DROP;
                since.drain(..n.min(since.len()));
            }
        } else if b.file_len > FILE_MAX && !b.gone {
            // The rewrite is a 2 MiB write and an fsync: never under the lock that every
            // attach and every chunk of output waits on (#301).
            let end = b
                .file
                .as_ref()
                .and_then(|f| f.metadata().ok())
                .map(|m| m.len());
            // No file to read back (it could not be opened): the ring is what there is.
            let held = match end {
                Some(_) => Vec::new(),
                None => [b.ring_bytes(), bytes.to_vec()].concat(),
            };
            let epoch = b.epoch;
            b.trim = Some(Vec::new());
            let s = self.clone();
            std::thread::spawn(move || {
                let tail = end.map_or(held, |end| tail(&bin_path(&s.dir, &s.id), end));
                // A slow disk.
                #[cfg(unix)]
                if let Some(ms) = crate::keeper::fault("REWRITE_MS") {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                s.rewrite_scrollback(&tail, epoch);
            });
        }
    }

    /// Ring and JSON attachers; returns the raw readers, which the
    /// caller feeds outside the lock (awaiting them is the backpressure).
    fn publish(&self, bytes: &[u8]) -> Vec<(u64, RawOut)> {
        let mut b = self.buf.lock();
        b.ring.extend(bytes);
        if b.ring.len() > RING_MAX {
            let over = b.ring.len() - RING_MAX;
            let n = (over.div_ceil(RING_DROP) * RING_DROP).min(b.ring.len());
            b.ring.drain(..n);
        }
        b.unseen = if b.raw.is_empty() && b.attachers.is_empty() {
            (b.unseen + bytes.len()).min(b.ring.len())
        } else {
            0
        };
        let raw = b.raw.iter().map(|(k, v)| (*k, v.clone())).collect();
        // Only raw readers (GPU terminal): skip the JSON + base64 encode.
        if !b.attachers.is_empty() {
            let line =
                json!({"ev": "pty_output", "pty": self.id, "data": B64.encode(bytes)}).to_string();
            Buf::broadcast(&self.id, &mut b.attachers, &line);
        }
        raw
    }

    /// Bytes hostd itself puts on the screen.
    pub(super) fn append(self: &Arc<Self>, bytes: &[u8]) {
        self.persist(bytes);
        self.publish(bytes);
    }

    /// Both halves of a chunk of output, as the reader and the coalescer do them.
    #[cfg(all(test, unix))]
    pub(super) fn output(self: &Arc<Self>, bytes: &[u8]) -> Vec<(u64, RawOut)> {
        self.persist(bytes);
        self.publish(bytes)
    }

    /// Replace the scrollback file with `snapshot` (the ring when the file passed `FILE_MAX`), then
    /// append what arrived meanwhile. Runs on its own thread; the lock is taken only to finish. The
    /// write is atomic: a crash or a failure (full disk) leaves the previous `.bin`, which keeps
    /// growing until a later chunk tries again.
    pub(super) fn rewrite_scrollback(&self, snapshot: &[u8], epoch: u64) {
        let p = bin_path(&self.dir, &self.id);
        let written = atlas_core::fs::write_atomic(&p, snapshot, atlas_core::fs::Mode::Default);
        self.finish_rewrite(snapshot.len(), epoch, written);
    }

    /// The locked half of [`rewrite_scrollback`](Self::rewrite_scrollback): install the new file's
    /// handle and the output that arrived while it was written.
    pub(super) fn finish_rewrite(
        &self,
        snapshot_len: usize,
        epoch: u64,
        written: std::io::Result<()>,
    ) {
        let p = bin_path(&self.dir, &self.id);
        let mut b = self.buf.lock();
        if b.gone {
            // Closed while the file was written: the rename recreated it.
            let _ = std::fs::remove_file(&p);
            return;
        }
        let since = b.trim.take().unwrap_or_default();
        let cleared = b.epoch != epoch;
        if written.is_ok() {
            if cleared {
                // `clear` emptied the old file; the rename just brought its content back.
                let _ = std::fs::write(&p, b"");
            }
            b.file = open_append(&p);
        }
        if let Some(f) = b.file.as_mut() {
            let _ = f.write_all(&since);
        }
        let kept = if cleared { 0 } else { snapshot_len as u64 };
        b.file_len = match written {
            Ok(()) => kept + since.len() as u64,
            // The old file is still the file: try again after another `FILE_MAX / 2` of output.
            Err(_) if cleared => since.len() as u64,
            Err(_) => FILE_MAX / 2 + since.len() as u64,
        };
    }

    /// Wait, not for long, for a scrollback rewrite in flight: the output that arrived during it reaches the file
    /// only at its end, so a daemon that leaves first, or a successor that reads it, misses the newest of it.
    pub(crate) async fn rewritten(&self) {
        for _ in 0..300 {
            if self.buf.lock().trim.is_none() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Store the program's title and tell every attached client, unless it is the title already
    /// shown: omp redraws its spinner title on every frame, mostly with the text it had (#110).
    fn set_title(&self, t: String) {
        {
            let mut cur = self.title.lock();
            if *cur == t {
                return;
            }
            cur.clone_from(&t);
        }
        self.touch();
        let line = json!({"ev": "pty_title", "pty": self.id, "title": t}).to_string();
        self.buf.lock().notify(&self.id, &line);
    }

    /// ConPTY keeps the output pipe open after the child exits until the pseudo console is
    /// closed, so the reader would never see EOF. Wait for the child on its own thread, then drop
    /// the master (closing the console flushes the last output and ends the pipe); the reader
    /// collects the code after its EOF.
    #[cfg(windows)]
    fn close_console_on_exit(self: &Arc<Self>, wait: Waiter) -> Waiter {
        if self
            .io
            .lock()
            .as_ref()
            .and_then(|io| io.master.as_ref())
            .is_none()
        {
            // Pipe mode: stdout ends with the child.
            return wait;
        }
        let (ctx, crx) = std::sync::mpsc::channel();
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            let code = wait();
            let master = me
                .upgrade()
                .and_then(|s| s.io.lock().as_mut().and_then(|io| io.master.take()));
            drop(master);
            let _ = ctx.send(code);
        });
        Box::new(move || crx.recv().ok().flatten())
    }

    fn finish(self: &Arc<Self>, code: Option<i32>) {
        self.io.lock().take();
        self.input.close();
        // `exited` is set and announced under the buf lock, the lock `attach` registers under: a listener
        // either is in the map when the exit is sent, or sees `exited` and is told on the spot. Never neither.
        let order = std::sync::atomic::Ordering::SeqCst;
        let ended = if self.host_going.load(order) {
            crate::close::Ended::HostGone
        } else {
            crate::close::Ended::of(self.closing.load(order), self.pid)
        };
        // i18n-ignore: log
        eprintln!("hostd: pty {} ended: {}", self.id, ended.line(code));
        let mut b = self.buf.lock();
        *self.ended.lock() = Some(ended);
        *self.exited.lock() = Some(code);
        // Raw streams end with the pty: dropping the senders closes those connections.
        b.raw.clear();
        b.notify_force(&self.exit_line(code));
        drop(b);
        // All output was read: the keeper's copy of the master goes, the exit code stays with it.
        // In a thread of its own: a hung keeper must not stall the runtime.
        let me = self.clone();
        std::thread::spawn(move || me.unhold(true));
        self.touch();
        // The shell is gone: whatever it left behind under this terminal's tag (a backgrounded dev
        // server, a browser that daemonized) has no terminal to answer to.
        self.reap_leftovers();
    }
}

/// One read of the terminal, at most.
const READ_BYTES: usize = 16 * 1024;
/// Of a program that keeps printing, read bytes are written to the scrollback file once it pauses, or past this many.
const PERSIST_BYTES: usize = 8 * 1024;
/// What comes after a pause this long is written at once: a crash of hostd loses it only between the read and the write
/// (1 of 1500 kills, measured on Linux; 24 when it waited for the next pause).
const RESTED: std::time::Duration = std::time::Duration::from_millis(1);

/// The last `RING_MAX` bytes of the first `end` of the file.
fn tail(p: &std::path::Path, end: u64) -> Vec<u8> {
    use std::io::{Seek, SeekFrom};
    let from = end.saturating_sub(RING_MAX as u64);
    let mut out = Vec::with_capacity((end - from) as usize);
    if let Ok(mut f) = std::fs::File::open(p)
        && f.seek(SeekFrom::Start(from)).is_ok()
    {
        let _ = f.take(end - from).read_to_end(&mut out);
    }
    out
}

/// Blocking half of the pipeline: read the pty (or pipe) until EOF/`stop`, then reap.
#[cfg(unix)]
type PollFd = std::os::fd::RawFd;
/// No pollable handle on Windows: a read is only interrupted by the console closing.
#[cfg(windows)]
type PollFd = ();

pub(super) fn read_loop(
    s: &Arc<Session>,
    mut reader: Box<dyn Read + Send>,
    wait: Waiter,
    poll_fd: Option<PollFd>,
    tx: &mpsc::Sender<Msg>,
) {
    let stop: &Stop = &s.stop;
    let mut chunk = vec![0u8; PERSIST_BYTES + READ_BYTES];
    // Read and sent, not yet in the scrollback file: `chunk[..unsaved]`. It is what a crash of hostd loses (#1568).
    let mut unsaved = 0;
    let mut last_read: Option<std::time::Instant> = None;
    let mut startup_query =
        cfg!(windows) && s.io.lock().as_ref().is_some_and(|io| io.master.is_some());
    loop {
        if stop.is_set() {
            s.persist(&chunk[..unsaved]);
            let _ = tx.blocking_send(Msg::Frozen);
            return;
        }
        #[cfg(unix)]
        if let Some(fd) = poll_fd {
            // No timeout: the pty's output or `Stop::set`'s byte ends the wait, so a quiet terminal's reader never
            // wakes (it used to poll every 100 ms to look at the flag). With bytes to save, wait a millisecond: a
            // program that keeps printing has them written in larger pieces (a write per read cost a fifth of the
            // throughput), and before sleeping they are all written.
            let timeout = if unsaved > 0 { 1 } else { -1 };
            match atlas_core::sys::wait_either(fd, stop.wake_fd(), timeout) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Ok([false, false]) => {
                    s.persist(&chunk[..unsaved]);
                    unsaved = 0;
                    continue;
                }
                // Only the wake socket: the loop top acts on a request, and a byte left by a withdrawn one goes.
                Ok([false, true]) => {
                    if !stop.is_set() {
                        stop.drain();
                    }
                    continue;
                }
                // Readable, or `poll` failed: the read says which.
                _ => {}
            }
        }
        #[cfg(windows)]
        let _ = poll_fd;
        let n = match reader.read(&mut chunk[unsaved..unsaved + READ_BYTES]) {
            // The writer asks not to wait for a moment (`pty::input`), and this end shares the flag.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut read = chunk[unsaved..unsaved + n].to_vec();
        if startup_query {
            startup_query = false;
            s.answer_startup_query(&mut read);
        }
        unsaved += n;
        let now = std::time::Instant::now();
        let rested = last_read
            .replace(now)
            .is_none_or(|before| now - before >= RESTED);
        // Windows has no poll to tell whether more follows.
        if unsaved >= PERSIST_BYTES || poll_fd.is_none() {
            s.persist(&chunk[..unsaved]);
            unsaved = 0;
        }
        match tx.try_send(Msg::Data(read)) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(msg)) => {
                // A slow reader holds the program back: nothing stays unsaved meanwhile.
                s.persist(&chunk[..unsaved]);
                unsaved = 0;
                if tx.blocking_send(msg).is_err() {
                    break;
                }
            }
            Err(mpsc::error::TrySendError::Closed(_)) => break,
        }
        // After the send, so that the echo of a key waits for no disk.
        if rested {
            s.persist(&chunk[..unsaved]);
            unsaved = 0;
        }
    }
    s.persist(&chunk[..unsaved]);
    let code = wait();
    let _ = tx.blocking_send(Msg::Exit(code));
}

/// Feed one raw reader; `false` when it is gone or stalled past [`RAW_STALL`].
async fn send_raw(out: &RawOut, bytes: &[u8]) -> bool {
    let sent = tokio::time::timeout(RAW_STALL, out.send(bytes.to_vec())).await;
    matches!(sent, Ok(Ok(())))
}
