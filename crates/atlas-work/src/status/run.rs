//! One read-only command with a deadline.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use atlas_core::sys::CommandExt as _;
use tokio::io::AsyncWriteExt as _;

pub(crate) struct Out {
    /// `None`: killed by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub(super) async fn run(
    program: &Path,
    dir: &Path,
    args: &[&str],
    timeout_s: u64,
) -> Result<Out, String> {
    feed(program, dir, args, "", timeout_s).await
}

pub(crate) async fn feed(
    program: &Path,
    dir: &Path,
    args: &[&str],
    input: &str,
    timeout_s: u64,
) -> Result<Out, String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.no_window()
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let name = program.display();
    let answer = async {
        let mut child = cmd.spawn()?;
        let pipe = child.stdin.take();
        let write = async {
            // A child that ends before reading it all says why on stderr.
            if let Some(mut p) = pipe {
                drop(p.write_all(input.as_bytes()).await);
            }
        };
        tokio::join!(write, child.wait_with_output()).1
    };
    let o = tokio::time::timeout(Duration::from_secs(timeout_s), answer)
        .await
        .map_err(|_| format!("{name}: no answer in {timeout_s} s"))?
        .map_err(|e| format!("{name}: {e}"))?;
    let text = |b: Vec<u8>| {
        String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    };
    Ok(Out {
        code: o.status.code(),
        stdout: text(o.stdout),
        stderr: text(o.stderr),
    })
}

/// Git, at most `cap` at once, never taking another worktree's index lock.
pub(super) struct Git {
    cap: tokio::sync::Semaphore,
    program: PathBuf,
}

impl Git {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
        Self {
            cap: tokio::sync::Semaphore::new(cores * 2),
            program: "git".into(),
        }
    }

    /// Exit code and output, for a command whose failure is an answer.
    pub async fn out(&self, dir: &Path, args: &[&str]) -> Result<Out, String> {
        let _turn = self.cap.acquire().await.map_err(|e| e.to_string())?;
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push("--no-optional-locks");
        all.extend_from_slice(args);
        run(&self.program, dir, &all, 20).await
    }

    /// stdout of a command that must succeed.
    pub async fn ok(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        let o = self.out(dir, args).await?;
        if o.code == Some(0) {
            Ok(o.stdout)
        } else {
            Err(format!(
                "git {} in {}: {}",
                args.first().copied().unwrap_or_default(),
                dir.display(),
                o.stderr.trim()
            ))
        }
    }

    /// For each pair of commits, the files that conflict when they are merged; `None` when git could not say. One
    /// process per core takes the pairs on stdin: a process per pair is most of the time of a large repository.
    pub async fn conflicts_of(
        &self,
        repo: &Path,
        pairs: &[(&str, &str)],
    ) -> Vec<Option<Vec<String>>> {
        let cores = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
        let size = pairs.len().div_ceil(cores).max(1);
        let chunks = super::all(pairs.chunks(size).map(|chunk| async move {
            let input: String = chunk.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
            let args = [
                "--no-optional-locks",
                "merge-tree",
                "--write-tree",
                "--stdin",
                "--no-messages",
                "--name-only",
            ];
            let out = match self.cap.acquire().await {
                Ok(_turn) => feed(&self.program, repo, &args, &input, 120).await.ok(),
                Err(_) => None,
            };
            let mut found = parse_merges(out.as_ref().map_or("", |o| &o.stdout));
            // A merge git could not do ends the process: it and the ones after are unknown.
            found.resize(chunk.len(), None);
            found
        }))
        .await;
        chunks.into_iter().flatten().collect()
    }

    /// Files that conflict when `a` and `b` are merged; touches no folder.
    pub async fn conflicts(
        &self,
        repo: &Path,
        a: &str,
        b: &str,
    ) -> Result<(String, Vec<String>), String> {
        let args = [
            "merge-tree",
            "--write-tree",
            "--no-messages",
            "--name-only",
            a,
            b,
        ];
        let o = self.out(repo, &args).await?;
        if !matches!(o.code, Some(0 | 1)) {
            return Err(format!("git merge-tree: {}", o.stderr.trim()));
        }
        let mut lines = o.stdout.lines();
        let tree = lines.next().unwrap_or_default().to_string();
        let files = if o.code == Some(1) {
            lines
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        Ok((tree, files))
    }
}

/// `merge-tree --stdin`: per merge `<1 clean | 0 conflict> NUL <tree> NUL (<file> NUL)* NUL`.
fn parse_merges(out: &str) -> Vec<Option<Vec<String>>> {
    let mut fields = out.split('\0');
    let mut all = Vec::new();
    while let Some("0" | "1") = fields.next() {
        if fields.next().is_none() {
            break;
        }
        let files = fields.by_ref().take_while(|f| !f.is_empty());
        all.push(Some(files.map(str::to_string).collect()));
    }
    all
}
