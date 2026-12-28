//! The process of an engine: its pipes, the lines it prints and how it ends. The person's own environment, settings
//! and login: nothing of a crew's isolation is here.

use std::path::Path;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};

/// The most of stderr kept to say why an engine ended.
const STDERR_KEEP: usize = 4096;
/// The most bytes of one line (omp frames are under 1 MiB, a claude tool result can be large).
const LINE_MAX: usize = 32 * 1024 * 1024;
/// How long the pipes of an engine that has ended are still read.
const PIPES: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) struct Engine {
    pub pid: Option<u32>,
    /// Which spawn of the chat this is: news of an older one is ignored.
    pub epoch: u64,
    /// Dropped: the engine's stdin closes.
    stdin: Option<mpsc::UnboundedSender<String>>,
    gone: watch::Receiver<bool>,
}

/// What the reader of an engine reports.
pub(crate) enum News {
    Line(String),
    Exit { success: bool, stderr: String },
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
        Self::spawn_for(None, program, args, cwd, piped, epoch, news)
    }

    /// `chat`: the conversation it runs, which the `atlas` it starts says (`ATLAS_CHAT_ID`): an agent, not the person.
    pub(crate) fn spawn_for(
        chat: Option<&str>,
        program: &Path,
        args: &[String],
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
            .envs(atlas_core::login_env::vars())
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // hostd may itself have been started from an Atlas terminal: the engine is no pane of it.
        for key in [
            "ATLAS_PANE_KEY",
            "ATLAS_HOOK_ENDPOINT",
            "ATLAS_PTY_ID",
            "ATLAS_TAB_ID",
            "ATLAS_WORKTREE_ID",
        ] {
            cmd.env_remove(key);
        }
        cmd.env_remove("ATLAS_CHAT_ID");
        if let Some(chat) = chat {
            cmd.env("ATLAS_CHAT_ID", chat);
        }
        atlas_core::sys::detach_tokio(&mut cmd);
        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdin = child.stdin.take().map(|mut pipe| {
            let (tx, mut rx) = mpsc::unbounded_channel::<String>();
            tokio::spawn(async move {
                while let Some(line) = rx.recv().await {
                    if pipe.write_all(line.as_bytes()).await.is_err() || pipe.flush().await.is_err()
                    {
                        break;
                    }
                }
            });
            tx
        });
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (done, gone) = watch::channel(false);
        let errors = tokio::spawn(tail(stderr));
        let news = std::sync::Arc::new(parking_lot::Mutex::new(news));
        let said = news.clone();
        let lines = tokio::spawn(async move {
            if let Some(pipe) = stdout {
                let mut reader = BufReader::new(pipe);
                let mut line = Vec::new();
                while let Ok(1..) = (&mut reader)
                    .take(LINE_MAX as u64)
                    .read_until(b'\n', &mut line)
                    .await
                {
                    said.lock()(News::Line(String::from_utf8_lossy(&line).into_owned()));
                    line.clear();
                }
            }
        });
        tokio::spawn(async move {
            let success = child.wait().await.is_ok_and(|s| s.success());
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
            news.lock()(News::Exit { success, stderr });
        });
        Ok(Self {
            pid,
            epoch,
            stdin,
            gone,
        })
    }

    pub(crate) fn write(&self, frame: &serde_json::Value) {
        if let Some(tx) = &self.stdin {
            let _ = tx.send(format!("{frame}\n"));
        }
    }

    pub(crate) fn kill(&self) {
        if let Some(pid) = self.pid
            && !*self.gone.borrow()
        {
            atlas_core::sys::kill_tree(pid);
        }
    }

    /// Close stdin and wait for the process to end, killing it after `grace`. It is gone when this returns.
    pub(crate) async fn end(mut self, grace: std::time::Duration) {
        self.stdin = None;
        let mut gone = self.gone.clone();
        if tokio::time::timeout(grace, gone.wait_for(|g| *g))
            .await
            .is_err()
        {
            self.kill();
            let _ = tokio::time::timeout(grace, gone.wait_for(|g| *g)).await;
        }
    }
}

/// The last of what an engine wrote to stderr, to say why it ended.
async fn tail(stderr: Option<tokio::process::ChildStderr>) -> String {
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
