//! Local IPC endpoints named by a path (`~/.atlas/hostd.sock`, `desktop.sock`, …).
//!
//! Unix: a Unix domain socket at that path. Windows: a named pipe whose name is derived from the
//! path ([`pipe_name`]), so every caller keeps addressing endpoints by path and two directories
//! (tests, agent instances) never collide. Both carry the same byte stream; auth stays the
//! callers' token handshake.

use std::io;
use std::path::{Path, PathBuf};

pub use imp::{
    Listener, ReadHalf, Stream, SyncStream, WriteHalf, connect, connect_sync, peer_pid, split,
};

/// The named pipe that stands for the endpoint `path` on Windows: `\\.\pipe\atlas-<file>-<hash>`,
/// the hash taken over the path made absolute (its folder resolved on disk when it exists, so a
/// relative, `\\?\` or differently cased spelling of the same socket meets the same pipe) with
/// case and separators folded, as Windows paths compare.
pub fn pipe_name(path: &Path) -> String {
    let h = hash(
        resolved(path)
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase()
            .as_bytes(),
    );
    let file: String = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(40)
        .collect();
    format!(r"\\.\pipe\atlas-{file}-{h:016x}")
}

/// `path` made absolute, its folder resolved on disk when it exists: one spelling for one endpoint.
fn resolved(path: &Path) -> PathBuf {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .and_then(|d| crate::paths::canonical(d).ok())
        .zip(path.file_name())
        .map(|(d, f)| d.join(f))
        .or_else(|| std::path::absolute(path).ok())
        .map(|p| crate::paths::normalize(&p))
        .unwrap_or_else(|| path.to_path_buf())
}

/// FNV-1a 64: stable across builds and processes, no dependency.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The longest path a Unix socket can have here (`sun_path` without its NUL).
const MAX_SOCKET_PATH: usize = if cfg!(target_os = "linux") { 107 } else { 103 };

/// Where the socket named `path` really is: `path`, or a short name in `run` when the OS cannot take one that long
/// (a project deep in a worktree folder, #1475). The server and its clients work it out the same way.
fn place(path: &Path, run: &Path) -> PathBuf {
    if cfg!(windows) || path.as_os_str().len() <= MAX_SOCKET_PATH {
        return path.to_path_buf();
    }
    let h = hash(resolved(path).as_os_str().as_encoded_bytes());
    run.join(format!("{h:016x}.sock"))
}

fn run_dir() -> PathBuf {
    crate::paths::atlas_home().join("run")
}

/// Remove a leftover socket file at `path` before binding (a no-op for named pipes, which vanish
/// with their last handle).
pub fn remove_stale(path: &Path) -> io::Result<()> {
    remove_stale_in(path, &run_dir())
}

fn remove_stale_in(path: &Path, run: &Path) -> io::Result<()> {
    if cfg!(unix) {
        // For a long `path` that is the link to it, and the socket.
        for file in [path, &place(path, run)] {
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
mod imp {
    use super::*;

    pub type Stream = tokio::net::UnixStream;
    pub type ReadHalf = tokio::net::unix::OwnedReadHalf;
    pub type WriteHalf = tokio::net::unix::OwnedWriteHalf;
    pub type SyncStream = std::os::unix::net::UnixStream;

    pub async fn connect(path: &Path) -> io::Result<Stream> {
        tokio::net::UnixStream::connect(place(path, &run_dir())).await
    }

    pub fn connect_sync(path: &Path) -> io::Result<SyncStream> {
        std::os::unix::net::UnixStream::connect(place(path, &run_dir()))
    }

    pub fn split(s: Stream) -> (ReadHalf, WriteHalf) {
        s.into_split()
    }

    /// The process on the other end, as the kernel says.
    pub fn peer_pid(s: &Stream) -> Option<u32> {
        u32::try_from(s.peer_cred().ok()?.pid()?).ok()
    }

    pub struct Listener(tokio::net::UnixListener);

    impl Listener {
        pub fn bind(path: &Path) -> io::Result<Self> {
            Self::bind_in(path, &run_dir())
        }

        pub(super) fn bind_in(path: &Path, run: &Path) -> io::Result<Self> {
            use std::os::unix::fs::DirBuilderExt as _;
            let at = place(path, run);
            if at == path {
                return tokio::net::UnixListener::bind(path).map(Self);
            }
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(run)?;
            let listener = tokio::net::UnixListener::bind(&at)?;
            // Whoever looks for the socket at `path`, or changes its mode there, meets the real one.
            std::os::unix::fs::symlink(&at, path)?;
            Ok(Self(listener))
        }

        pub async fn accept(&self) -> io::Result<Stream> {
            self.0.accept().await.map(|(s, _)| s)
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_PIPE_BUSY: i32 = 231;
    const ERROR_BROKEN_PIPE: i32 = 109;
    const ERROR_PIPE_NOT_CONNECTED: i32 = 233;

    /// One end of a connection: the client that dialled or the server instance that accepted.
    pub enum Stream {
        Client(NamedPipeClient),
        Server(NamedPipeServer, Drain),
    }

    pub type ReadHalf = tokio::io::ReadHalf<Stream>;
    pub type WriteHalf = tokio::io::WriteHalf<Stream>;

    /// A blocking client end, with the read timeout a `UnixStream` has: a read waits (polling the
    /// pipe) at most that long for data, then fails with `TimedOut`.
    pub struct SyncStream {
        file: std::fs::File,
        read_timeout: std::cell::Cell<Option<Duration>>,
    }

    impl SyncStream {
        pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
            self.read_timeout.set(t);
            Ok(())
        }

        /// Writes to a pipe complete once the server's buffer takes them; no timeout needed.
        pub fn set_write_timeout(&self, _t: Option<Duration>) -> io::Result<()> {
            Ok(())
        }

        /// Wait until the pipe has bytes, is closed, or the read timeout passes.
        fn wait_readable(&self) -> io::Result<()> {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Pipes::PeekNamedPipe;
            let Some(limit) = self.read_timeout.get() else {
                return Ok(());
            };
            let t0 = std::time::Instant::now();
            loop {
                let mut avail = 0u32;
                // SAFETY: valid pipe handle; null buffers only ask for the byte count.
                let ok = unsafe {
                    PeekNamedPipe(
                        self.file.as_raw_handle(),
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                        &mut avail,
                        std::ptr::null_mut(),
                    )
                };
                // Closed (the read reports EOF) or data waiting.
                if ok == 0 || avail > 0 {
                    return Ok(());
                }
                if t0.elapsed() >= limit {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "pipe read timed out",
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl io::Read for &SyncStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.wait_readable()?;
            // The server closing its end after the client has read everything is how a byte stream ends: Windows
            // reports it as ERROR_BROKEN_PIPE (109) or ERROR_PIPE_NOT_CONNECTED (233), where Unix reads 0. std maps
            // the anonymous-pipe 109 to EOF the same way; without this `read_to_string` failed on a complete reply.
            match (&self.file).read(buf) {
                Err(e)
                    if matches!(
                        e.raw_os_error(),
                        Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                    ) =>
                {
                    Ok(0)
                }
                r => r,
            }
        }
    }

    impl io::Read for SyncStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            (&*self).read(buf)
        }
    }

    impl io::Write for &SyncStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            (&self.file).write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            (&self.file).flush()
        }
    }

    impl io::Write for SyncStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            (&*self).write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            (&*self).flush()
        }
    }

    impl AsyncRead for Stream {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let read = match self.get_mut() {
                Stream::Client(c) => Pin::new(c).poll_read(cx, buf),
                Stream::Server(s, _) => Pin::new(s).poll_read(cx, buf),
            };
            // The other end going away after everything was read is how the stream ends, as for `SyncStream`: Windows
            // says ERROR_BROKEN_PIPE (109) or, after the server's DisconnectNamedPipe, ERROR_PIPE_NOT_CONNECTED (233),
            // where Unix reads 0. Seen on CI: a client that had read the whole reply got 233 instead of EOF (#529).
            match read {
                Poll::Ready(Err(e))
                    if matches!(
                        e.raw_os_error(),
                        Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                    ) =>
                {
                    Poll::Ready(Ok(()))
                }
                other => other,
            }
        }
    }

    impl AsyncWrite for Stream {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            match self.get_mut() {
                Stream::Client(c) => Pin::new(c).poll_write(cx, buf),
                Stream::Server(s, _) => Pin::new(s).poll_write(cx, buf),
            }
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            match self.get_mut() {
                Stream::Client(c) => Pin::new(c).poll_flush(cx),
                Stream::Server(s, _) => Pin::new(s).poll_flush(cx),
            }
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            match self.get_mut() {
                Stream::Client(c) => Pin::new(c).poll_shutdown(cx),
                // A server end has no half-close: disconnecting tells the client EOF. But `DisconnectNamedPipe`
                // DISCARDS whatever the client has not read yet, including writes still queued behind a full pipe
                // buffer (#529). So wait first (bounded) until the client has read everything we wrote.
                Stream::Server(s, drain) => {
                    if matches!(drain, Drain::Idle) {
                        *drain = Drain::Waiting(drain_pipe(s));
                    }
                    if let Drain::Waiting(wait) = drain {
                        std::task::ready!(wait.as_mut().poll(cx));
                        *drain = Drain::Done;
                    }
                    // Past the bound the flush may still be blocked on its own handle; the disconnect ends the pipe
                    // instance for the client either way.
                    let _ = s.disconnect();
                    Pin::new(s).poll_shutdown(cx)
                }
            }
        }
    }

    /// How long a shutdown waits for the client to read what is still in the pipe before it gives up and
    /// disconnects anyway: a stuck client must not hang the server's teardown.
    const DRAIN_BOUND: Duration = if cfg!(test) {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(5)
    };

    /// Waits until the client has read every byte written to `s` (`FlushFileBuffers` blocks until then), or the
    /// client is gone, or [`DRAIN_BOUND`] passes. The blocking call runs on a duplicate of the handle on the blocking
    /// pool, so a cancelled shutdown never leaves it a dangling handle.
    fn drain_pipe(s: &NamedPipeServer) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        use std::os::windows::io::{AsRawHandle, BorrowedHandle};
        use windows_sys::Win32::Storage::FileSystem::FlushFileBuffers;
        // SAFETY: the raw handle is owned by `s`, which outlives this call.
        let dup = unsafe { BorrowedHandle::borrow_raw(s.as_raw_handle()) }.try_clone_to_owned();
        Box::pin(async move {
            let Ok(handle) = dup else { return };
            // SAFETY: `handle` is a valid pipe handle owned by the closure.
            let flush = tokio::task::spawn_blocking(move || unsafe {
                FlushFileBuffers(handle.as_raw_handle());
            });
            let _ = tokio::time::timeout(DRAIN_BOUND, flush).await;
        })
    }

    /// Progress of draining a server end before it disconnects.
    pub enum Drain {
        Idle,
        Waiting(Pin<Box<dyn Future<Output = ()> + Send>>),
        Done,
    }

    /// All instances busy: the server is between `accept`s. Retry for up to ~2 s.
    fn busy(e: &io::Error) -> bool {
        e.raw_os_error() == Some(ERROR_PIPE_BUSY)
    }

    pub async fn connect(path: &Path) -> io::Result<Stream> {
        let name = pipe_name(path);
        for _ in 0..200 {
            match ClientOptions::new().open(&name) {
                Err(e) if busy(&e) => tokio::time::sleep(Duration::from_millis(10)).await,
                r => return r.map(Stream::Client),
            }
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "pipe busy"))
    }

    pub fn connect_sync(path: &Path) -> io::Result<SyncStream> {
        let name = pipe_name(path);
        for _ in 0..200 {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&name)
            {
                Err(e) if busy(&e) => std::thread::sleep(Duration::from_millis(10)),
                r => {
                    return r.map(|file| SyncStream {
                        file,
                        read_timeout: Default::default(),
                    });
                }
            }
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "pipe busy"))
    }

    pub fn split(s: Stream) -> (ReadHalf, WriteHalf) {
        tokio::io::split(s)
    }

    /// The process on the other end, as the kernel says (a server end only).
    pub fn peer_pid(s: &Stream) -> Option<u32> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
        let Stream::Server(s, _) = s else {
            return None;
        };
        let mut pid = 0;
        // SAFETY: the handle is owned by `s` and the out pointer is valid.
        (unsafe { GetNamedPipeClientProcessId(s.as_raw_handle(), &mut pid) } != 0).then_some(pid)
    }

    /// Accepts connections on the pipe for one path. An instance is always listening, so clients
    /// never see "not found" between two `accept`s.
    pub struct Listener {
        name: String,
        next: tokio::sync::Mutex<NamedPipeServer>,
    }

    impl Listener {
        /// Fails with `AddrInUse` when another process already serves this path.
        pub fn bind(path: &Path) -> io::Result<Self> {
            let name = pipe_name(path);
            let first = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&name)
                .map_err(|e| {
                    if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
                        io::Error::new(io::ErrorKind::AddrInUse, format!("{name} is in use"))
                    } else {
                        e
                    }
                })?;
            Ok(Self {
                name,
                next: tokio::sync::Mutex::new(first),
            })
        }

        pub async fn accept(&self) -> io::Result<Stream> {
            let mut next = self.next.lock().await;
            next.connect().await?;
            let fresh = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&self.name)?;
            Ok(Stream::Server(
                std::mem::replace(&mut *next, fresh),
                Drain::Idle,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    // Windows path syntax (drive letters, `\`); on Unix `\` is part of a file name.
    #[cfg(windows)]
    #[test]
    fn pipe_names_are_stable_distinct_per_path_and_fold_case_and_separators() {
        let a = pipe_name(Path::new(r"C:\Users\u\.atlas\hostd.sock"));
        assert_eq!(a, pipe_name(Path::new("c:/users/U/.atlas/hostd.sock")));
        assert_ne!(a, pipe_name(Path::new(r"C:\Users\v\.atlas\hostd.sock")));
        assert!(a.starts_with(r"\\.\pipe\atlas-hostd.sock-"), "{a}");
    }

    #[test]
    fn a_relative_and_an_absolute_spelling_of_one_socket_name_the_same_pipe() {
        let d = tempfile::tempdir().unwrap();
        let abs = d.path().join("x.sock");
        // The same file, reached through `..` from the temp dir's own folder.
        let name = d.path().file_name().unwrap();
        let roundabout = d.path().join("..").join(name).join("x.sock");
        assert_eq!(pipe_name(&abs), pipe_name(&roundabout));
        assert_ne!(pipe_name(&abs), pipe_name(&d.path().join("y.sock")));
    }

    // #517 (askpass on Windows): once the server closes its end after the client has read the reply, the next read is
    // #1475: a project in a deep worktree folder had a runner that ran and could not be reached.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_path_longer_than_the_os_takes_still_names_one_endpoint() {
        use tokio::io::AsyncReadExt as _;
        let d = tempfile::tempdir().unwrap();
        // Short whatever the temp folder of this machine is.
        let run = tempfile::Builder::new()
            .prefix("ipc")
            .tempdir_in("/tmp")
            .unwrap();
        let deep = |name: &str| {
            let dir = d.path().join("d".repeat(MAX_SOCKET_PATH)).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            dir.join("atlas.sock")
        };
        let (a, b) = (deep("a"), deep("b"));
        let la = Listener::bind_in(&a, run.path()).unwrap();
        let _lb = Listener::bind_in(&b, run.path()).unwrap();
        assert!(a.exists(), "found where it is looked for");
        assert!(Listener::bind_in(&a, run.path()).is_err(), "one server");

        // Another spelling of the folder is the same endpoint, and not the neighbour's.
        let roundabout = a.parent().unwrap().join("../a/atlas.sock");
        let mut c = tokio::net::UnixStream::connect(place(&roundabout, run.path()))
            .await
            .unwrap();
        let mut s = la.accept().await.unwrap();
        s.write_all(b"a").await.unwrap();
        assert_eq!(c.read_u8().await.unwrap(), b'a');

        drop(la);
        remove_stale_in(&a, run.path()).unwrap();
        assert!(!a.exists() && a.symlink_metadata().is_err());
        assert!(b.exists());
        Listener::bind_in(&a, run.path()).unwrap();
    }

    // EOF, not an error (Windows says ERROR_BROKEN_PIPE where Unix says 0). The server waits for the client before it
    // closes, so no byte is discarded by the close.
    #[tokio::test]
    async fn a_sync_client_reads_the_reply_and_then_sees_eof_when_the_server_closes() {
        use std::io::Read as _;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("eof.sock");
        let l = Listener::bind(&p).unwrap();
        let (read_done, wait_read) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let mut s = l.accept().await.unwrap();
            s.write_all(b"hello pipe").await.unwrap();
            s.flush().await.unwrap();
            wait_read.await.unwrap();
            drop(s); // the close the client observes
        });
        let client = tokio::task::spawn_blocking(move || {
            let mut c = connect_sync(&p).unwrap();
            c.set_read_timeout(Some(crate::scaling::HANG)).unwrap();
            let mut got = [0u8; 10];
            c.read_exact(&mut got).unwrap();
            read_done.send(()).unwrap();
            // Everything arrived; what follows is the server closing: EOF.
            let mut rest = Vec::new();
            c.read_to_end(&mut rest).unwrap();
            (got, rest)
        });
        let (got, rest) = client.await.unwrap();
        server.await.unwrap();
        assert_eq!(&got, b"hello pipe");
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn a_listener_serves_several_clients_in_turn_and_a_second_bind_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sock");
        let l = Listener::bind(&p).unwrap();
        assert!(Listener::bind(&p).is_err());
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let s = l.accept().await.unwrap();
                let (r, mut w) = split(s);
                let mut line = String::new();
                BufReader::new(r).read_line(&mut line).await.unwrap();
                w.write_all(format!("echo {line}").as_bytes())
                    .await
                    .unwrap();
            }
        });
        for i in 0..3 {
            let (r, mut w) = split(connect(&p).await.unwrap());
            w.write_all(format!("{i}\n").as_bytes()).await.unwrap();
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await.unwrap();
            assert_eq!(line, format!("echo {i}\n"));
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_blocking_client_talks_to_an_async_listener() {
        use std::io::{BufRead, Write};
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.sock");
        let l = Listener::bind(&p).unwrap();
        let server = tokio::spawn(async move {
            let (r, mut w) = split(l.accept().await.unwrap());
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await.unwrap();
            w.write_all(line.to_uppercase().as_bytes()).await.unwrap();
        });
        let p2 = p.clone();
        let got = tokio::task::spawn_blocking(move || {
            let mut s = connect_sync(&p2).unwrap();
            s.write_all(b"hi\n").unwrap();
            let mut line = String::new();
            std::io::BufReader::new(s).read_line(&mut line).unwrap();
            line
        })
        .await
        .unwrap();
        assert_eq!(got, "HI\n");
        server.await.unwrap();
    }

    // The server stays silent until the test says otherwise (an event, not a sleep: a slow machine cannot make it
    // answer or close first), so a read that returns at all returned because its timeout fired; one that ignores
    // the timeout blocks until the hang ceiling.
    #[tokio::test]
    async fn a_blocking_read_gives_up_after_its_timeout_when_the_server_stays_silent() {
        use std::io::Read;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("q.sock");
        let l = Listener::bind(&p).unwrap();
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let s = l.accept().await.unwrap();
            let _ = held.await;
            drop(s);
        });
        let p2 = p.clone();
        let err = tokio::time::timeout(
            crate::scaling::HANG,
            tokio::task::spawn_blocking(move || {
                let s = connect_sync(&p2).unwrap();
                s.set_read_timeout(Some(Duration::from_millis(200)))
                    .unwrap();
                (&s).read(&mut [0u8; 8]).unwrap_err().kind()
            }),
        )
        .await
        .expect("the read ignored its timeout")
        .unwrap();
        assert!(
            matches!(err, io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock),
            "{err:?}"
        );
        let _ = release.send(());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn connecting_to_a_path_nobody_serves_fails() {
        let d = tempfile::tempdir().unwrap();
        assert!(connect(&d.path().join("none.sock")).await.is_err());
    }

    /// A payload larger than any pipe buffer, with a position-dependent pattern so a lost or reordered chunk shows.
    fn payload() -> Vec<u8> {
        (0..1 << 20).map(|i: usize| (i % 251) as u8).collect()
    }

    // #529: on Windows `DisconnectNamedPipe` discards what the client has not read. A server that writes more than
    // the pipe holds and shuts down at once (the raw-terminal attach loop when the PTY ends) must still deliver every
    // byte to a client that is slow to read, and only then EOF.
    #[tokio::test]
    async fn a_shutdown_straight_after_a_big_write_still_delivers_every_byte_to_a_slow_client() {
        use tokio::io::AsyncReadExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("big.sock");
        let l = Listener::bind(&p).unwrap();
        let want = payload();
        let sent = want.clone();
        let server = tokio::spawn(async move {
            let mut s = l.accept().await.unwrap();
            s.write_all(&sent).await.unwrap();
            s.shutdown().await.unwrap();
        });
        let mut c = connect(&p).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await; // the server has shut down before we read a byte
        let mut got = Vec::new();
        tokio::time::timeout(crate::scaling::HANG, c.read_to_end(&mut got))
            .await
            .expect("the read hung")
            .unwrap();
        server.await.unwrap();
        assert_eq!(got.len(), want.len());
        assert!(got == want, "the bytes differ");
    }

    // #529: dropping a server stream without a shutdown (`atlas-desktop`'s ctl/debug replies) must not lose the
    // reply either.
    #[tokio::test]
    async fn dropping_the_server_stream_after_a_big_write_still_delivers_every_byte() {
        use tokio::io::AsyncReadExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("drop.sock");
        let l = Listener::bind(&p).unwrap();
        let want = payload();
        let sent = want.clone();
        let server = tokio::spawn(async move {
            let mut s = l.accept().await.unwrap();
            s.write_all(&sent).await.unwrap();
            drop(s);
        });
        let mut c = connect(&p).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut got = Vec::new();
        tokio::time::timeout(crate::scaling::HANG, c.read_to_end(&mut got))
            .await
            .expect("the read hung")
            .unwrap();
        server.await.unwrap();
        assert_eq!(got.len(), want.len());
        assert!(got == want, "the bytes differ");
    }

    // #529: the wait for the client is bounded. A client that connects and never reads must not hang the server's
    // shutdown. Windows only: a Unix socket's write blocks on its own when the client does not read. The payload fits
    // the pipe's 64 KiB buffer, so the write completes and what is tested is the shutdown's wait (a write bigger than
    // the buffer would block in `write_all` itself, which is not what this guards).
    #[cfg(windows)]
    #[tokio::test]
    async fn a_shutdown_does_not_hang_on_a_client_that_never_reads() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("stuck.sock");
        let l = Listener::bind(&p).unwrap();
        let sent = vec![7u8; 16 * 1024];
        let server = tokio::spawn(async move {
            let mut s = l.accept().await.unwrap();
            s.write_all(&sent).await.unwrap();
            s.shutdown().await.unwrap();
        });
        let _stuck = connect(&p).await.unwrap(); // held open, never read
        tokio::time::timeout(crate::scaling::HANG, server)
            .await
            .expect("the shutdown hung on a client that never reads")
            .unwrap();
    }
}
