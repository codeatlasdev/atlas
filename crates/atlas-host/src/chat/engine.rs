//! The process of an engine: its pipes, the lines it prints and how it ends. The person's own environment, settings
//! and login: nothing of a crew's isolation is here.
//!
//! With a keeper ([`crate::keeper`]) the engine is its child and outlives this daemon: what it prints is journaled
//! ([`super::journal`]) before it is read for meaning, and what it is sent is journaled with how much of it went.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use super::journal::Shared;

/// The most of stderr kept to say why an engine ended.
const STDERR_KEEP: usize = 4096;
/// The most bytes of one line (omp frames are under 1 MiB, a claude tool result can be large).
const LINE_MAX: usize = 32 * 1024 * 1024;
/// How long the pipes of an engine that has ended are still read.
const PIPES: Duration = Duration::from_secs(2);

/// The values of the environment a debug view must not show.
pub(super) fn secrets() -> &'static [String] {
    static SECRETS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        atlas_core::login_env::vars()
            .into_iter()
            .filter(|(k, v)| {
                v.len() >= 8
                    && ["KEY", "TOKEN", "SECRET", "PASSWORD"]
                        .iter()
                        .any(|m| k.contains(m))
            })
            .map(|(_, v)| v)
            .collect()
    });
    &SECRETS
}

/// omp runs its MCP servers in a daemon of its own by default, which is nobody's child: hostd could not tell which
/// chat calls it (`mail::who`, so `atlas_agent_*` was refused). Each chat's omp keeps them as its children.
pub(super) fn omp_overlay(hostd: &Path) -> Result<PathBuf, String> {
    let path = hostd.join("omp-chat.yml");
    std::fs::write(&path, "mcp:\n  shared: false\n")
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub(crate) struct Engine {
    pub pid: Option<u32>,
    /// Which spawn of the chat this is: news of an older one is ignored.
    pub epoch: u64,
    /// Dropped: the engine's stdin closes.
    stdin: Option<mpsc::UnboundedSender<Write>>,
    gone: watch::Receiver<bool>,
    /// The keeper holds it.
    held: Option<Held>,
}

#[cfg_attr(windows, allow(dead_code))]
struct Held {
    journal: Shared,
    keeper: PathBuf,
    id: String,
    /// Its input, output and errors once more, for a keeper that takes over from one that died.
    #[cfg(unix)]
    ends: [Option<std::os::fd::OwnedFd>; 3],
    /// Left to the next hostd: its end is not this one's to clear.
    left: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The tasks on its pipes: ended to leave the engine to the next hostd.
    tasks: Vec<tokio::task::AbortHandle>,
}

enum Write {
    Line(String),
    /// A frame of the journal.
    Frame(u64),
    /// Nothing more: the input ends. Of a held engine, the keeper's copy too (its folder and name).
    End(Option<(PathBuf, String)>),
}

/// What the reader of an engine reports.
pub(crate) enum News {
    Line(String),
    /// The journal has more output.
    #[cfg_attr(windows, allow(dead_code))]
    Journaled,
    Exit {
        success: bool,
        code: Option<i32>,
        stderr: String,
    },
}

/// The keeper to start an engine in, and the journal of what passes.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) struct Keep<'a> {
    pub dir: &'a Path,
    /// The chat's name in the keeper; each engine adds its epoch.
    pub id: &'a str,
    pub journal: Shared,
}

/// The environment an engine is given: the person's, without what names a pane of ours.
pub(super) fn environment(chat: Option<&str>, cwd: &Path) -> Vec<(OsString, OsString)> {
    let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    env.extend(
        atlas_core::login_env::vars()
            .into_iter()
            .map(|(k, v)| (k.into(), v.into())),
    );
    // hostd may itself have been started from an Atlas terminal: the engine is no pane of it.
    for key in [
        "ATLAS_PANE_KEY",
        "ATLAS_HOOK_ENDPOINT",
        "ATLAS_PTY_ID",
        "ATLAS_TAB_ID",
        "ATLAS_WORKTREE_ID",
        "ATLAS_CHAT_ID",
    ] {
        env.remove(std::ffi::OsStr::new(key));
    }
    if let Some(chat) = chat {
        env.insert("ATLAS_CHAT_ID".into(), chat.into());
    }
    // opencode 2 works in `PWD`, not in the process's folder: hostd's own would be wherever hostd was started.
    env.insert("PWD".into(), cwd.into());
    env.into_iter().collect()
}

impl Engine {
    pub(crate) fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        piped: bool,
        epoch: u64,
        news: impl Fn(News) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_for(program, args, &[], cwd, piped, epoch, news)
    }

    /// `env`: over the person's. Of a chat, its `ATLAS_CHAT_ID`, which the `atlas` it starts says: an agent, not the
    /// person.
    pub(crate) fn spawn_for(
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        piped: bool,
        epoch: u64,
        news: impl Fn(News) + Send + 'static,
    ) -> std::io::Result<Self> {
        // `detach_tokio` below sets `DETACHED`, which has `CREATE_NO_WINDOW` and would replace a `no_window()` here.
        // ast-grep-ignore: child-without-no-window
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(environment(None, cwd))
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        atlas_core::sys::detach_tokio(&mut cmd);
        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdin = child.stdin.take().map(|pipe| writer(pipe, None).0);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (done, gone) = watch::channel(false);
        let ended = async move {
            match child.wait().await {
                Ok(s) => s.code(),
                Err(_) => None,
            }
        };
        let news = shared(news);
        let lines = tokio::spawn(read_lines(stdout, news.clone()));
        watch_end(lines, stderr, ended, done, news);
        Ok(Self {
            pid,
            epoch,
            stdin,
            gone,
            held: None,
        })
    }

    pub(crate) fn write(&self, frame: &serde_json::Value) {
        self.send(format!("{frame}\n"));
    }

    /// Write `words` as they are and end the input.
    pub(crate) fn last_words(&mut self, words: String) {
        self.send(words);
        self.end_input();
    }

    /// The input ends after what was sent. Asked again, nothing happens.
    pub(super) fn end_input(&mut self) {
        let held = self.held.as_mut().map(|h| {
            #[cfg(unix)]
            {
                h.ends[0] = None;
            }
            (h.keeper.clone(), h.id.clone())
        });
        if let Some(tx) = self.stdin.take() {
            let _ = tx.send(Write::End(held));
        }
    }

    fn send(&self, line: String) {
        let Some(tx) = &self.stdin else {
            return;
        };
        let write = match &self.held {
            Some(held) => match held.journal.lock().frame(&line) {
                Some(n) => Write::Frame(n),
                None => return,
            },
            None => Write::Line(line),
        };
        let _ = tx.send(write);
    }

    /// Give the keeper of now what it does not hold of this engine: the one that started it died. `false`: a crash of
    /// hostd would end its turn, and the next look tries again.
    #[cfg(unix)]
    pub(crate) fn park(&self, k: &crate::keeper::Keeper, held: &[crate::keeper::Entry]) -> bool {
        use std::os::fd::AsRawFd;
        let (Some(mine), Some(pid)) = (&self.held, self.pid) else {
            return true;
        };
        if *self.gone.borrow() || held.iter().any(|e| e.id == mine.id) {
            return true;
        }
        let parked = (|| {
            // An engine whose input was closed from the start still has three ends to hand over.
            let null = std::fs::File::options().write(true).open("/dev/null")?;
            let fds: Vec<_> = mine
                .ends
                .iter()
                .map(|fd| fd.as_ref().map_or(null.as_raw_fd(), AsRawFd::as_raw_fd))
                .collect();
            k.park(&mine.id, pid, &fds)
        })();
        parked
            .inspect_err(|e| {
                // i18n-ignore: log
                eprintln!("atlas chat: the new keeper did not take an engine: {e}");
            })
            .is_ok()
    }

    pub(crate) fn journal(&self) -> Option<&Shared> {
        self.held.as_ref().map(|h| &h.journal)
    }

    pub(crate) fn kill(&self) {
        if let Some(pid) = self.pid
            && !*self.gone.borrow()
        {
            atlas_core::sys::kill_tree(pid);
        }
    }

    /// Close stdin and wait for the process to end, killing it after `grace`. It is gone when this returns.
    pub(crate) async fn end(mut self, grace: Duration) {
        self.stdin = None;
        #[cfg(unix)]
        if let Some(held) = &mut self.held {
            held.ends[0] = None;
            // The writer's copy and the keeper's: then it reads the end of its input.
            if let Some(writer) = held.tasks.first() {
                writer.abort();
            }
            let _ = crate::keeper::Keeper::at(&held.keeper).shut_input(&held.id);
        }
        let mut gone = self.gone.clone();
        if tokio::time::timeout(grace, gone.wait_for(|g| *g))
            .await
            .is_err()
        {
            self.kill();
            let _ = tokio::time::timeout(grace, gone.wait_for(|g| *g)).await;
        }
    }

    /// Stop reading and writing and leave it running, for the next hostd. Nothing is read once this returns.
    pub(crate) async fn detach(self) {
        let Some(held) = &self.held else { return };
        held.left.store(true, std::sync::atomic::Ordering::SeqCst);
        for task in &held.tasks {
            task.abort();
        }
        for task in &held.tasks {
            while !task.is_finished() {
                tokio::task::yield_now().await;
            }
        }
    }
}

#[cfg(unix)]
mod keep {
    use std::os::fd::OwnedFd;

    use tokio::net::unix::pipe;

    use super::*;
    use crate::keeper::{self, Keeper, Stdio as Ends};

    impl Engine {
        #[allow(clippy::too_many_arguments)]
        /// Start it in the keeper. A keeper left from before an app update starts nothing (macOS: what it starts would
        /// not have what the person allowed Atlas); this daemon starts it and gives the keeper a copy.
        pub(crate) fn spawn_kept(
            keep: Keep<'_>,
            chat: &str,
            program: &Path,
            args: &[String],
            more: &[(String, String)],
            cwd: &Path,
            piped: bool,
            epoch: u64,
            news: impl Fn(News) + Send + 'static,
        ) -> std::io::Result<Self> {
            let k = Keeper::at(keep.dir);
            let mut argv = vec![program.to_string_lossy().into_owned()];
            argv.extend_from_slice(args);
            let mut env = environment(Some(chat), cwd);
            env.retain(|(k, _)| !more.iter().any(|(m, _)| k == m.as_str()));
            env.extend(more.iter().map(|(k, v)| (k.into(), v.into())));
            let cwd = cwd.to_string_lossy();
            let id = format!("{}-{epoch}", keep.id);
            let spawn = keeper::Spawn {
                id: &id,
                argv: &argv,
                cwd: &cwd,
                env: &env,
                cols: 0,
                rows: 0,
                umask: crate::pty::umask(),
                pipes: true,
            };
            if !keeper::same_identity(keep.dir) {
                return Err(std::io::ErrorKind::Unsupported.into());
            }
            let started = k.spawn(&spawn)?;
            if !piped {
                let _ = k.shut_input(&id);
            }
            let Ends::Pipes {
                stdin,
                stdout,
                stderr,
            } = started.io
            else {
                return Err(std::io::ErrorKind::InvalidData.into());
            };
            Self::attach(
                keep,
                started.pid,
                epoch,
                stdin.filter(|_| piped),
                stdout,
                stderr,
                None,
                news,
            )
        }

        /// The engine `keep.id` a hostd before this one left in the keeper, or `None` when it holds none.
        pub(crate) fn take(
            keep: Keep<'_>,
            epoch: u64,
            news: impl Fn(News) + Send + 'static,
        ) -> Option<Self> {
            let k = Keeper::at(keep.dir);
            let id = format!("{}-{epoch}", keep.id);
            let entry = k.list().ok()?.into_iter().find(|e| e.id == id)?;
            let Ends::Pipes {
                stdin,
                stdout,
                stderr,
            } = k.take(&id).ok()?
            else {
                return None;
            };
            Self::attach(
                keep,
                entry.pid,
                epoch,
                stdin,
                stdout,
                stderr,
                entry.exited,
                news,
            )
            .ok()
        }

        #[allow(clippy::too_many_arguments)]
        fn attach(
            keep: Keep<'_>,
            pid: u32,
            epoch: u64,
            stdin: Option<OwnedFd>,
            stdout: OwnedFd,
            stderr: OwnedFd,
            exited: Option<Option<i32>>,
            news: impl Fn(News) + Send + 'static,
        ) -> std::io::Result<Self> {
            let mut tasks = Vec::new();
            let ends = [
                stdin.as_ref().map(OwnedFd::try_clone).transpose()?,
                Some(stdout.try_clone()?),
                Some(stderr.try_clone()?),
            ];
            // Parked after a keeper died, an engine whose input was closed from the start has `/dev/null` for it.
            let stdin = match stdin.and_then(|fd| pipe::Sender::from_owned_fd(fd).ok()) {
                Some(pipe) => {
                    let (tx, task) = writer(pipe, Some(keep.journal.clone()));
                    tasks.push(task);
                    // What the last hostd had not finished writing.
                    for n in keep.journal.lock().unsent() {
                        let _ = tx.send(Write::Frame(n));
                    }
                    Some(tx)
                }
                None => None,
            };
            let stdout = pipe::Receiver::from_owned_fd(stdout)?;
            let stderr = pipe::Receiver::from_owned_fd(stderr)?;
            let (done, gone) = watch::channel(false);
            let (ended_tx, ended_rx) = tokio::sync::oneshot::channel();
            let id = format!("{}-{epoch}", keep.id);
            let (dir, name) = (keep.dir.to_path_buf(), id.clone());
            let left = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let kept = left.clone();
            // A thread of its own: it blocks until the engine ends, and a runtime waits for its blocking pool.
            std::thread::Builder::new()
                .name("chat-wait".into())
                .spawn(move || {
                    // A keeper that replaces itself is asked again. One that died leaves nobody to say the code.
                    let code = exited.unwrap_or_else(|| {
                        loop {
                            match Keeper::at(&dir).wait(&name) {
                                Ok(code) => break code,
                                Err(_) if atlas_core::sys::pid_alive(pid) => {
                                    std::thread::sleep(Duration::from_millis(200));
                                }
                                Err(_) => break Keeper::at(&dir).wait(&name).unwrap_or(None),
                            }
                        }
                    });
                    let _ = ended_tx.send(code);
                })?;
            let ended = async move { ended_rx.await.ok().flatten() };
            // The keeper keeps what it holds of an engine that ended until its end was applied: a hostd killed
            // before that finds it all again. (Reaped by then: forgotten while it runs, it would stay a zombie.)
            let (dir, name) = (keep.dir.to_path_buf(), id.clone());
            let news = shared(move |n| {
                let ended = matches!(n, News::Exit { .. });
                news(n);
                if ended && !kept.load(std::sync::atomic::Ordering::SeqCst) {
                    let _ = Keeper::at(&dir).forget(&name, false);
                }
            });
            let lines = tokio::spawn(read_journaled(stdout, keep.journal.clone(), news.clone()));
            tasks.extend(watch_end(lines, Some(stderr), ended, done, news));
            Ok(Self {
                pid: Some(pid),
                epoch,
                stdin,
                gone,
                held: Some(Held {
                    journal: keep.journal,
                    keeper: keep.dir.to_path_buf(),
                    id,
                    ends,
                    left,
                    tasks,
                }),
            })
        }
    }
}

/// For the tests of the moments around a write: `ATLAS_TEST_CHAT_DIE=before:<text>` or `after:<text>` ends this
/// process there, on the first frame holding `<text>`.
#[cfg(all(unix, debug_assertions))]
fn die_here(when: &str, frame: &[u8]) {
    let Ok(wanted) = std::env::var("ATLAS_TEST_CHAT_DIE") else {
        return;
    };
    if let Some((at, text)) = wanted.split_once(':')
        && at == when
        && String::from_utf8_lossy(frame).contains(text)
    {
        // Long enough for the engine to have read what was written.
        std::thread::sleep(Duration::from_millis(200));
        atlas_core::sys::signal_pid(std::process::id(), atlas_core::sys::SIGKILL);
        // The signal may land after `kill` returns: nothing is written meanwhile.
        loop {
            std::thread::park();
        }
    }
}

/// Write what is sent to `pipe`, a journaled frame with how much of it went after every write.
fn writer(
    mut pipe: impl AsyncWrite + Unpin + Send + 'static,
    journal: Option<Shared>,
) -> (mpsc::UnboundedSender<Write>, tokio::task::AbortHandle) {
    let (tx, mut rx) = mpsc::unbounded_channel::<Write>();
    let task = tokio::spawn(async move {
        while let Some(write) = rx.recv().await {
            match write {
                Write::End(held) => {
                    drop(pipe);
                    #[cfg(unix)]
                    if let Some((keeper, id)) = held {
                        let _ = crate::keeper::Keeper::at(&keeper).shut_input(&id);
                    }
                    #[cfg(not(unix))]
                    let _ = held;
                    return;
                }
                Write::Line(line) => {
                    if pipe.write_all(line.as_bytes()).await.is_err() || pipe.flush().await.is_err()
                    {
                        break;
                    }
                }
                Write::Frame(n) => {
                    let Some(journal) = &journal else { continue };
                    let Some((rest, mut sent)) = journal.lock().rest(n) else {
                        continue;
                    };
                    let mut rest = &rest[..];
                    while !rest.is_empty() {
                        journal.lock().writing(n);
                        #[cfg(all(unix, debug_assertions))]
                        die_here("before", rest);
                        let Ok(n_bytes @ 1..) = pipe.write(rest).await else {
                            return;
                        };
                        #[cfg(all(unix, debug_assertions))]
                        die_here("after", rest);
                        sent += n_bytes;
                        rest = &rest[n_bytes..];
                        journal.lock().sent(n, sent);
                    }
                }
            }
        }
    });
    (tx, task.abort_handle())
}

type Said = std::sync::Arc<parking_lot::Mutex<Box<dyn Fn(News) + Send>>>;

fn shared(news: impl Fn(News) + Send + 'static) -> Said {
    std::sync::Arc::new(parking_lot::Mutex::new(Box::new(news)))
}

/// Report what an engine prints, line by line.
async fn read_lines(stdout: Option<impl AsyncRead + Unpin>, news: Said) {
    let Some(mut pipe) = stdout else { return };
    let mut chunk = vec![0; 64 * 1024];
    let mut line = Vec::new();
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        for part in chunk[..n].split_inclusive(|b| *b == b'\n') {
            line.extend_from_slice(part);
            if line.ends_with(b"\n") || line.len() >= LINE_MAX {
                news.lock()(News::Line(String::from_utf8_lossy(&line).into_owned()));
                line.clear();
            }
        }
    }
    if !line.is_empty() {
        news.lock()(News::Line(String::from_utf8_lossy(&line).into_owned()));
    }
}

/// Journal what a held engine prints and say there is more.
#[cfg(unix)]
async fn read_journaled(pipe: tokio::net::unix::pipe::Receiver, journal: Shared, news: Said) {
    while pipe.readable().await.is_ok() {
        let read = journal.lock().fill(|spare| pipe.try_read(spare));
        match read {
            Ok(0) => return,
            Ok(_) => news.lock()(News::Journaled),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas chat: cannot journal the engine's output: {e}");
                return;
            }
        }
    }
}

/// Report the end of an engine once its pipes were read.
fn watch_end(
    lines: tokio::task::JoinHandle<()>,
    stderr: Option<impl AsyncRead + Unpin + Send + 'static>,
    ended: impl Future<Output = Option<i32>> + Send + 'static,
    done: watch::Sender<bool>,
    news: Said,
) -> [tokio::task::AbortHandle; 3] {
    let errors = tokio::spawn(tail(stderr));
    let readers = [lines.abort_handle(), errors.abort_handle()];
    let waiter = tokio::spawn(async move {
        let code = ended.await;
        let _ = done.send(true);
        // A grandchild may hold a pipe long after the engine has gone: it is not waited for.
        let quiet = (lines.abort_handle(), errors.abort_handle());
        if tokio::time::timeout(PIPES, lines).await.is_err() {
            quiet.0.abort();
        }
        let stderr = match tokio::time::timeout(PIPES, errors).await {
            Ok(tail) => tail.unwrap_or_default(),
            Err(_) => {
                quiet.1.abort();
                String::new()
            }
        };
        news.lock()(News::Exit {
            success: code == Some(0),
            code,
            stderr,
        });
    });
    let [a, b] = readers;
    [a, b, waiter.abort_handle()]
}

/// The last of what an engine wrote to stderr, to say why it ended.
async fn tail(stderr: Option<impl AsyncRead + Unpin>) -> String {
    let mut tail = Vec::new();
    if let Some(mut pipe) = stderr {
        let mut chunk = [0u8; 1024];
        while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
            tail.extend_from_slice(&chunk[..n]);
            let over = tail.len().saturating_sub(STDERR_KEEP);
            tail.drain(..over);
        }
    }
    String::from_utf8_lossy(&tail).trim().to_string()
}
