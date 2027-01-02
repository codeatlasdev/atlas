//! Cloning a git repository for a person (`clone_*`): the app, the CLI and, through a computer or an SSH tunnel, another
//! computer or a server all ask the hostd of the place where the folder will be. The person's own git credentials are
//! used and nothing is ever asked in a terminal. A clone is made in a folder of its own beside the destination and
//! renamed into place when it is whole, so a cancel or a failure removes only what the clone made.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use atlas_core::progress::{Coded, Failure};
use atlas_core::sys::CommandExt as _;
use atlas_work::worktrees::origin::git_remote;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt as _;

use crate::server::Hub;

/// The capability `info.caps` lists on a hostd with these commands.
pub const CAP: &str = "clone";

pub const BAD_SOURCE: &str = "clone.bad_source";
pub const SECRET_IN_URL: &str = "clone.secret_in_url";
pub const BAD_FOLDER: &str = "clone.bad_folder";
pub const EXISTS: &str = "clone.exists";
pub const AUTH: &str = "clone.auth";
pub const HOST_KEY: &str = "clone.host_key";
pub const NOT_FOUND: &str = "clone.not_found";
pub const NETWORK: &str = "clone.network";
pub const DISK: &str = "clone.disk";
pub const DENIED: &str = "clone.denied";
pub const NO_GIT: &str = "clone.no_git";
pub const FAILED: &str = "clone.failed";
pub const FORBIDDEN: &str = "clone.forbidden";
pub const UNKNOWN_JOB: &str = "clone.unknown_job";

/// Jobs kept after they ended, for a client that asks late.
const KEPT_JOBS: usize = 20;
/// Folders looked at beside the destination for a clone of the same repository.
const NEIGHBOURS: usize = 500;
/// Pages of 100 repositories read from GitHub.
const REPO_PAGES: usize = 3;
const GH_DEADLINE: Duration = Duration::from_secs(30);

/// The `clone_*` commands.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
#[expect(
    clippy::enum_variant_names,
    reason = "every variant is a `clone_*` command on the wire, and serde names it after the variant"
)]
pub enum Cmd {
    /// What a clone would do, without doing it: `{url, name, parent, dest, taken, existing: [path]}`. `source` is a URL,
    /// `owner/repo` of GitHub or a folder with a repository; `parent` is the folder the clone goes in. A blank
    /// `source` answers only `{parent}`, where a clone would go by default.
    ClonePlan {
        source: String,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Start cloning: `{job, dest}`.
    CloneStart {
        source: String,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
    /// How a job is: `{job, state, phase, percent, dest, error?}`.
    CloneStatus {
        /// The `job` of `clone_start`.
        job: String,
    },
    /// Stop a running job and remove what it made.
    CloneCancel {
        /// The `job` of `clone_start`.
        job: String,
    },
    /// The person's GitHub repositories, when `gh` is signed in: `{state, repos}`.
    CloneRepos {},
}

/// One failure of each code, for the desktop's catalog test (`protocol::REPLY_CODES`).
#[cfg(test)]
pub(crate) fn samples() -> Vec<Coded> {
    [
        BAD_SOURCE,
        SECRET_IN_URL,
        BAD_FOLDER,
        EXISTS,
        AUTH,
        HOST_KEY,
        NOT_FOUND,
        NETWORK,
        DISK,
        DENIED,
        NO_GIT,
        FAILED,
        FORBIDDEN,
        UNKNOWN_JOB,
    ]
    .into_iter()
    .map(|code| {
        // The args each sentence uses.
        let args = match code {
            BAD_FOLDER | EXISTS | DENIED => json!({"path": "/work/shop"}),
            FAILED => json!({"detail": "fatal: sample"}),
            _ => json!({}),
        };
        Coded::new(code, args, "sample")
    })
    .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    /// The folder a clone of it gets.
    pub name: String,
}

fn fail(code: &'static str, args: Value, why: impl Into<String>) -> Failure {
    Coded::new(code, args, why.into()).into()
}

/// A word that reads as a token, so it is not an ordinary user name.
fn looks_secret(user: &str) -> bool {
    atlas_core::redact::TOKEN_PREFIXES
        .iter()
        .any(|p| user.starts_with(p))
        || user.len() >= 40
}

fn secret() -> Failure {
    fail(
        SECRET_IN_URL,
        json!({}),
        "the address carries a password or a token; remove it, git uses your own credentials",
    )
}

fn word(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['-', '.'])
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The folder name of a clone of the repository at `path`.
fn name_of(path: &str) -> Option<String> {
    let last = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\', ':'])
        .next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    folder_name(name).then(|| name.to_string())
}

fn folder_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn github(owner: &str, repo: &str, ssh: bool) -> Option<Source> {
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    if !word(owner) || !word(repo) {
        return None;
    }
    let url = if ssh {
        format!("git@github.com:{owner}/{repo}.git")
    } else {
        format!("https://github.com/{owner}/{repo}.git")
    };
    Some(Source {
        url,
        name: repo.to_string(),
    })
}

/// What `input` names. `ssh`: how `owner/repo` is written (the person's `gh` git protocol). Nothing that git or ssh
/// could read as an option or as a program to run passes, and a URL that carries a password or a token is refused, so
/// none is ever written to a log, a command line or `.git/config` by Atlas.
pub fn parse(input: &str, ssh: bool) -> Result<Source, Failure> {
    let text = input.trim();
    let bad = || fail(BAD_SOURCE, json!({}), "not a git repository address");
    if text.is_empty() || text.starts_with('-') || text.chars().any(char::is_control) {
        return Err(bad());
    }
    // A folder on this computer.
    if Path::new(text).is_absolute() || text.starts_with("~/") {
        let url = expand(text).to_string_lossy().into_owned();
        let name = name_of(&url).ok_or_else(bad)?;
        return Ok(Source { url, name });
    }
    if text.chars().any(char::is_whitespace) {
        return Err(bad());
    }
    if let Some((scheme, rest)) = text.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh" | "git" | "file") {
            return Err(bad());
        }
        let (authority, path) = rest.split_once('/').ok_or_else(bad)?;
        let (user, host) = authority
            .rsplit_once('@')
            .map_or((None, authority), |(u, h)| (Some(u), h));
        if host.starts_with('-') || (host.is_empty() && scheme != "file") {
            return Err(bad());
        }
        if let Some(user) = user {
            let web = matches!(scheme, "https" | "http");
            if user.contains(':') || (web && looks_secret(user)) {
                return Err(secret());
            }
            if user.starts_with('-') {
                return Err(bad());
            }
        }
        // A page of a repository on GitHub names the repository.
        if host.eq_ignore_ascii_case("github.com") && matches!(scheme, "https" | "http") {
            let path = path.split(['?', '#']).next().unwrap_or_default();
            let mut parts = path.split('/').filter(|p| !p.is_empty());
            let (owner, repo) = (parts.next(), parts.next());
            return owner
                .zip(repo)
                .and_then(|(o, r)| github(o, r, false))
                .ok_or_else(bad);
        }
        // A query or a fragment is where a token goes (`?private_token=`), and no git address needs one.
        if scheme != "file" && path.contains(['?', '#']) {
            return Err(secret());
        }
        let name = name_of(path).ok_or_else(bad)?;
        return Ok(Source {
            url: text.to_string(),
            name,
        });
    }
    if let Some(rest) = text.strip_prefix("github.com/") {
        let mut parts = rest.split('/');
        let (owner, repo) = (parts.next(), parts.next());
        return owner
            .zip(repo)
            .and_then(|(o, r)| github(o, r, ssh))
            .ok_or_else(bad);
    }
    // `[user@]host:path`. `helper::address` runs a program of git's choosing.
    if let Some((head, path)) = text.split_once(':') {
        // `me:token@host:path` reads as the host `me`.
        if path.contains('@') {
            return Err(secret());
        }
        let (user, host) = head
            .rsplit_once('@')
            .map_or((None, head), |(u, h)| (Some(u), h));
        if path.starts_with(':')
            || head.contains('/')
            || host.len() < 2
            || host.starts_with('-')
            || path.is_empty()
            || user.is_some_and(|u| u.starts_with('-') || u.contains(':'))
        {
            return Err(bad());
        }
        let name = name_of(path).ok_or_else(bad)?;
        return Ok(Source {
            url: text.to_string(),
            name,
        });
    }
    match text.split_once('/') {
        Some((owner, repo)) => github(owner, repo, ssh).ok_or_else(bad),
        None => Err(bad()),
    }
}

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => dirs::home_dir()
            .unwrap_or_default()
            .join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// One name for the repository an address or an origin names.
fn identity(url: &str) -> String {
    atlas_core::repo::key(url).unwrap_or_else(|| {
        let path = url.strip_prefix("file://").unwrap_or(url);
        let path = Path::new(path.trim_end_matches('/'));
        atlas_core::paths::canonical(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .into_owned()
    })
}

/// Where clones go when the person has not said: beside the other projects, else a usual folder of projects.
fn default_parent(projects: &[PathBuf]) -> PathBuf {
    let mut seen: Vec<(&Path, usize)> = Vec::new();
    for p in projects.iter().filter_map(|p| p.parent()) {
        match seen.iter_mut().find(|(d, _)| *d == p) {
            Some((_, n)) => *n += 1,
            None => seen.push((p, 1)),
        }
    }
    // The first of the most used wins: `max_by_key` would take the last.
    seen.reverse();
    if let Some((dir, _)) = seen.iter().max_by_key(|(d, n)| (d.is_dir(), *n))
        && dir.is_dir()
    {
        return dir.to_path_buf();
    }
    let home = dirs::home_dir().unwrap_or_default();
    ["Projects", "Developer", "code", "src"]
        .iter()
        .map(|n| home.join(n))
        .find(|p| p.is_dir())
        .unwrap_or_else(|| home.join("Projects"))
}

#[derive(Debug)]
struct Plan {
    source: Source,
    parent: PathBuf,
    dest: PathBuf,
    /// Something is already at `dest` (an empty folder is not something).
    taken: bool,
    /// Clones of the same repository already here.
    existing: Vec<PathBuf>,
}

fn empty_dir(path: &Path) -> bool {
    // Really there (no link or junction to one) and holding nothing: a clone may take its place.
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

fn plan(
    projects: &[PathBuf],
    input: &str,
    parent: Option<&str>,
    name: Option<&str>,
    ssh: bool,
) -> Result<Plan, Failure> {
    let mut source = parse(input, ssh)?;
    if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
        if !folder_name(name) {
            return Err(fail(BAD_FOLDER, json!({"path": name}), "not a folder name"));
        }
        source.name = name.to_string();
    }
    let parent = parent
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map_or_else(|| default_parent(projects), expand);
    if !parent.is_absolute() || (parent.exists() && !parent.is_dir()) {
        return Err(fail(
            BAD_FOLDER,
            json!({"path": parent}),
            format!("{} is not a folder", parent.display()),
        ));
    }
    let dest = parent.join(&source.name);
    let taken = dest.symlink_metadata().is_ok() && !empty_dir(&dest);
    let wanted = identity(&source.url);
    let neighbours = std::fs::read_dir(&parent)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .take(NEIGHBOURS)
        .map(|e| e.path());
    let mut existing: Vec<PathBuf> = Vec::new();
    for dir in std::iter::once(dest.clone())
        .chain(projects.iter().cloned())
        .chain(neighbours)
    {
        if !existing.contains(&dir) && git_remote(&dir).is_some_and(|url| identity(&url) == wanted)
        {
            existing.push(dir);
        }
    }
    Ok(Plan {
        source,
        parent,
        dest,
        taken,
        existing,
    })
}

#[derive(Debug, Clone)]
struct Progress {
    state: &'static str,
    phase: &'static str,
    percent: Option<u8>,
    error: Option<(&'static str, String)>,
}

pub(crate) struct Job {
    id: String,
    dest: PathBuf,
    progress: Mutex<Progress>,
    cancel: tokio::sync::Notify,
}

impl Job {
    fn running(&self) -> bool {
        self.progress.lock().state == "running"
    }

    fn wire(&self) -> Value {
        let p = self.progress.lock().clone();
        let mut v = json!({"job": self.id, "state": p.state, "phase": p.phase, "dest": self.dest});
        if let Some(percent) = p.percent {
            v["percent"] = percent.into();
        }
        if let Some((code, detail)) = p.error {
            v["error"] = json!({"code": code, "detail": detail});
        }
        v
    }
}

/// The clones of this hostd, running and just ended.
#[derive(Default)]
pub(crate) struct Jobs(Mutex<Vec<Arc<Job>>>);

impl Jobs {
    fn find(&self, id: &str) -> Result<Arc<Job>, Failure> {
        self.0
            .lock()
            .iter()
            .find(|j| j.id == id)
            .cloned()
            .ok_or_else(|| fail(UNKNOWN_JOB, json!({"job": id}), format!("no clone {id}")))
    }

    pub(crate) fn running(&self) -> usize {
        self.0.lock().iter().filter(|j| j.running()).count()
    }

    /// hostd is going: end every clone and wait, briefly, for each to remove what it made.
    pub(crate) async fn stop(&self) {
        for job in self.0.lock().iter().filter(|j| j.running()) {
            job.cancel.notify_one();
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while self.running() > 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
    }

    fn add(&self, job: Arc<Job>) {
        let mut jobs = self.0.lock();
        let mut ended = jobs.iter().filter(|j| !j.running()).count();
        jobs.retain(|j| {
            let keep = j.running() || ended <= KEPT_JOBS;
            ended -= usize::from(!keep);
            keep
        });
        jobs.push(job);
    }
}

fn job_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    format!("{now:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The folder a running clone writes into, removed when it is dropped unless it was renamed into place.
struct Staging(Option<PathBuf>);

impl Staging {
    fn new(parent: &Path, name: &str, id: &str) -> std::io::Result<Self> {
        let path = parent.join(format!(".{name}.atlas-clone-{id}"));
        std::fs::create_dir(&path)?;
        Ok(Self(Some(path)))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().expect("still staged")
    }

    /// Into `dest`, which is free or an empty folder. Unix renames over an empty folder and over nothing else; Windows
    /// needs it gone first, and it comes back when the rename fails.
    fn place(mut self, dest: &Path) -> std::io::Result<()> {
        #[cfg(windows)]
        let emptied = empty_dir(dest) && std::fs::remove_dir(dest).is_ok();
        let renamed = std::fs::rename(self.path(), dest);
        #[cfg(windows)]
        if renamed.is_err() && emptied {
            let _ = std::fs::create_dir(dest);
        }
        renamed?;
        self.0 = None;
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(e) = std::fs::remove_dir_all(&path)
        {
            // i18n-ignore: log
            eprintln!("clone: cannot remove {}: {e}", path.display());
        }
    }
}

/// What git said, as the code a client explains.
fn classify(stderr: &str) -> &'static str {
    let s = stderr.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(&["no space left", "disk quota exceeded", "file too large"]) {
        DISK
    } else if has(&["host key verification failed"]) {
        HOST_KEY
    } else if has(&[
        "authentication failed",
        "permission denied (publickey",
        "permission denied (password",
        "permission denied, please try again",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "returned error: 401",
        "returned error: 403",
        "access denied",
    ]) {
        AUTH
    } else if has(&[
        "repository not found",
        "does not appear to be a git repository",
        "' not found",
        "does not exist",
        "returned error: 404",
    ]) {
        NOT_FOUND
    } else if has(&[
        "could not resolve",
        "couldn't connect",
        "could not connect",
        "failed to connect",
        "connection refused",
        "connection timed out",
        "connection reset",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "early eof",
        "remote end hung up",
        "unable to access",
        "ssl",
    ]) {
        NETWORK
    } else if has(&["permission denied", "read-only file system"]) {
        DENIED
    } else {
        FAILED
    }
}

/// `Receiving objects:  45% (9/20)` as a phase and a percentage.
fn progress_of(line: &str) -> Option<(&'static str, Option<u8>)> {
    let line = line.trim().trim_start_matches("remote: ");
    let (head, rest) = line.split_once(':')?;
    let phase = match head {
        "Enumerating objects" | "Counting objects" | "Compressing objects" => "prepare",
        "Receiving objects" => "receive",
        "Resolving deltas" => "resolve",
        "Updating files" | "Checking out files" => "checkout",
        _ => return None,
    };
    let percent = rest
        .split_once('%')
        .and_then(|(n, _)| n.trim().parse::<u8>().ok());
    Some((phase, percent.map(|p| p.min(100))))
}

/// The longest line kept of what git, and through ssh the server, writes: a server decides those bytes.
const LINE_MAX: usize = 8 * 1024;
const LINES_KEPT: usize = 12;

/// The stderr of a clone: progress as it comes, and the last lines that are something else.
#[derive(Default)]
struct Said {
    pending: Vec<u8>,
    lines: Vec<String>,
}

impl Said {
    fn feed(&mut self, bytes: &[u8], progress: &Mutex<Progress>) {
        for &byte in bytes {
            if byte == b'\r' || byte == b'\n' {
                self.end_line(progress);
            } else if self.pending.len() < LINE_MAX {
                self.pending.push(byte);
            }
        }
    }

    fn end_line(&mut self, progress: &Mutex<Progress>) {
        // No escape a server writes reaches a person's terminal.
        let line: String = String::from_utf8_lossy(&self.pending)
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        self.pending.clear();
        if let Some((phase, percent)) = progress_of(&line) {
            let mut p = progress.lock();
            p.phase = phase;
            p.percent = percent;
        } else if !line.trim().is_empty() && !line.starts_with("Cloning into") {
            if self.lines.len() == LINES_KEPT {
                self.lines.remove(0);
            }
            self.lines.push(line);
        }
    }
}

/// Whether the person chose how git runs ssh. When not, ssh is told never to ask: nobody is there to answer.
async fn ssh_is_theirs(git: &Path) -> bool {
    let vars = atlas_core::login_env::vars();
    let named = |k: &str| std::env::var_os(k).is_some() || vars.iter().any(|(n, _)| n == k);
    if named("GIT_SSH_COMMAND") || named("GIT_SSH") {
        return true;
    }
    let mut cmd = tokio::process::Command::new(git);
    cmd.no_window()
        .envs(vars.iter().cloned())
        .args(["config", "--get", "core.sshCommand"]);
    #[cfg(test)]
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    crate::crew::proc::run_bounded(&mut cmd, "git config", Duration::from_secs(10))
        .await
        .is_ok_and(|o| o.status.success())
}

fn git_command(git: &Path, url: &str, into: &Path, own_ssh: bool) -> tokio::process::Command {
    // tree-access: the person's own clone, into a folder hostd just made for them
    let mut cmd = tokio::process::Command::new(git);
    cmd.no_window()
        .envs(atlas_core::login_env::vars())
        // Never a question: there is nobody at this terminal. Credential helpers and ssh agents still answer.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .env("LC_ALL", "C")
        .args([
            "-c",
            "protocol.ext.allow=never",
            "clone",
            "--progress",
            "--",
        ])
        .arg(url)
        .arg(into)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // ssh reads `/dev/tty` whatever git is told. In a session of its own there is none, and git leads its group.
    #[cfg(unix)]
    atlas_core::sys::detach_tokio(&mut cmd);
    if !own_ssh {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    #[cfg(test)]
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    cmd
}

/// The git process and everything it started, ended when dropped before it was waited for.
struct Tree(Option<u32>);

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            atlas_core::sys::kill_tree(pid);
        }
    }
}

enum Ended {
    Done,
    Cancelled,
    Failed(&'static str, String),
}

async fn run_git(job: &Job, url: &str, into: &Path) -> Ended {
    let git = atlas_core::login_env::which("git").unwrap_or_else(|| "git".into());
    let own_ssh = ssh_is_theirs(&git).await;
    let mut child = match git_command(&git, url, into, own_ssh).spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ended::Failed(NO_GIT, "git is not installed".into());
        }
        Err(e) => return Ended::Failed(FAILED, e.to_string()),
    };
    let mut tree = Tree(child.id());
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let mut said = Said::default();
    let mut chunk = [0u8; 4096];
    let cancelled = loop {
        let read = tokio::select! {
            () = job.cancel.notified() => break true,
            read = stderr.read(&mut chunk) => read,
        };
        match read {
            Ok(0) | Err(_) => break false,
            Ok(n) => said.feed(&chunk[..n], &job.progress),
        }
    };
    said.end_line(&job.progress);
    if cancelled {
        drop(tree);
        let _ = child.wait().await;
        return Ended::Cancelled;
    }
    let status = child.wait().await;
    // Waited for: its pid is not ours any more.
    tree.0 = None;
    match status {
        Ok(s) if s.success() => Ended::Done,
        _ => {
            let said = atlas_core::redact::redact(&said.lines.join("\n"));
            Ended::Failed(classify(&said), said)
        }
    }
}

async fn run(job: Arc<Job>, url: String, staging: Staging) {
    let ended = match run_git(&job, &url, staging.path()).await {
        Ended::Done => match staging.place(&job.dest) {
            Ok(()) => Ended::Done,
            Err(e) => {
                let taken = job.dest.symlink_metadata().is_ok() && !empty_dir(&job.dest);
                let code = match e.kind() {
                    _ if taken => EXISTS,
                    std::io::ErrorKind::PermissionDenied => DENIED,
                    _ => FAILED,
                };
                Ended::Failed(code, e.to_string())
            }
        },
        other => {
            // A large half clone takes a while to remove: off the async threads, and before the job says it ended.
            let _ = tokio::task::spawn_blocking(move || drop(staging)).await;
            other
        }
    };
    let mut p = job.progress.lock();
    p.percent = None;
    match ended {
        Ended::Done => p.state = "done",
        Ended::Cancelled => p.state = "cancelled",
        Ended::Failed(code, detail) => {
            p.state = "failed";
            p.error = Some((code, detail));
        }
    }
}

fn start(jobs: &Jobs, plan: Plan) -> Result<Value, Failure> {
    let exists = || {
        fail(
            EXISTS,
            json!({"path": plan.dest}),
            format!("{} already exists", plan.dest.display()),
        )
    };
    if plan.taken {
        return Err(exists());
    }
    let disk = |e: std::io::Error| {
        let code = match e.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => DENIED,
            std::io::ErrorKind::StorageFull => DISK,
            _ => BAD_FOLDER,
        };
        fail(
            code,
            json!({"path": plan.parent}),
            format!("{}: {e}", plan.parent.display()),
        )
    };
    std::fs::create_dir_all(&plan.parent).map_err(disk)?;
    let id = job_id();
    let staging = Staging::new(&plan.parent, &plan.source.name, &id).map_err(disk)?;
    let job = Arc::new(Job {
        id: id.clone(),
        dest: plan.dest.clone(),
        progress: Mutex::new(Progress {
            state: "running",
            phase: "connect",
            percent: None,
            error: None,
        }),
        cancel: tokio::sync::Notify::new(),
    });
    jobs.add(job.clone());
    tokio::spawn(run(job, plan.source.url, staging));
    Ok(json!({"job": id, "dest": plan.dest}))
}

/// `gh <args>` with the person's sign-in; `None` when `gh` is not installed.
async fn gh(args: &[&str]) -> Option<Result<String, String>> {
    let gh = atlas_core::login_env::which("gh")?;
    // tree-access: `gh` with hostd's own arguments, no tree cwd
    let mut cmd = tokio::process::Command::new(gh);
    cmd.no_window()
        .envs(atlas_core::login_env::vars())
        .env("GH_PROMPT_DISABLED", "1")
        .args(args);
    Some(
        match crate::crew::proc::run_bounded(&mut cmd, "gh", GH_DEADLINE).await {
            Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
            Ok(o) => Err(atlas_core::redact::redact(
                String::from_utf8_lossy(&o.stderr).trim(),
            )),
            Err(e) => Err(e),
        },
    )
}

async fn prefers_ssh() -> bool {
    matches!(
        gh(&["config", "get", "git_protocol", "--host", "github.com"]).await,
        Some(Ok(p)) if p.trim() == "ssh"
    )
}

fn repo_of(r: &Value, ssh: bool) -> Value {
    json!({
        "name": r["full_name"],
        "private": r["private"],
        "description": r["description"],
        "url": r[if ssh { "ssh_url" } else { "clone_url" }],
    })
}

async fn repos() -> Value {
    let ssh = prefers_ssh().await;
    let mut all: Vec<Value> = Vec::new();
    for page in 1..=REPO_PAGES {
        let path = format!("user/repos?per_page=100&sort=pushed&page={page}");
        let listed = match gh(&["api", &path]).await {
            None => return json!({"state": "no_gh", "repos": []}),
            Some(Err(e)) if e.contains("auth login") || e.contains("401") => {
                return json!({"state": "signed_out", "repos": []});
            }
            Some(Err(e)) => return json!({"state": "error", "detail": e, "repos": []}),
            Some(Ok(out)) => serde_json::from_str::<Vec<Value>>(&out).unwrap_or_default(),
        };
        all.extend(listed.iter().map(|r| repo_of(r, ssh)));
        if listed.len() < 100 {
            break;
        }
    }
    json!({"state": "ok", "repos": all})
}

/// The folders of the projects on this computer.
fn projects(registry: &Path) -> Vec<PathBuf> {
    crate::projects::entries(registry)
        .unwrap_or_default()
        .into_iter()
        .map(|e| PathBuf::from(e.root))
        .collect()
}

async fn planned(
    hub: &Hub,
    source: String,
    parent: Option<String>,
    name: Option<String>,
) -> Result<Plan, Failure> {
    if atlas_core::login_env::which("git").is_none() {
        return Err(fail(NO_GIT, json!({}), "git is not installed"));
    }
    // Only `owner/repo` depends on how the person's git talks to GitHub.
    let short = !source.contains(':') && !Path::new(source.trim()).is_absolute();
    let ssh = short && prefers_ssh().await;
    let registry = hub.data_dir().to_path_buf();
    tokio::task::spawn_blocking(move || {
        plan(
            &projects(&registry),
            &source,
            parent.as_deref(),
            name.as_deref(),
            ssh,
        )
    })
    .await
    .map_err(|e| Failure::Text(e.to_string()))?
}

pub(crate) async fn handle(hub: &Hub, cmd: Cmd, origin: &str) -> Result<Value, Failure> {
    if origin.starts_with("crewmate:") {
        return Err(fail(
            FORBIDDEN,
            json!({}),
            "a crewmate clones in its own workspace, not for the person",
        ));
    }
    Ok(match cmd {
        Cmd::ClonePlan { source, .. } if source.trim().is_empty() => {
            if atlas_core::login_env::which("git").is_none() {
                return Err(fail(NO_GIT, json!({}), "git is not installed"));
            }
            let registry = hub.data_dir().to_path_buf();
            let parent = tokio::task::spawn_blocking(move || default_parent(&projects(&registry)))
                .await
                .map_err(|e| Failure::Text(e.to_string()))?;
            json!({"parent": parent})
        }
        Cmd::ClonePlan {
            source,
            parent,
            name,
        } => {
            let p = planned(hub, source, parent, name).await?;
            json!({
                "url": p.source.url,
                "name": p.source.name,
                "parent": p.parent,
                "dest": p.dest,
                "taken": p.taken,
                "existing": p.existing,
            })
        }
        Cmd::CloneStart {
            source,
            parent,
            name,
        } => {
            let p = planned(hub, source, parent, name).await?;
            if hub.handing.load(Ordering::SeqCst) {
                let why = "Atlas is updating: try again";
                return Err(fail(FAILED, json!({"detail": why}), why));
            }
            start(&hub.clones, p)?
        }
        Cmd::CloneStatus { job } => hub.clones.find(&job)?.wire(),
        Cmd::CloneCancel { job } => {
            let job = hub.clones.find(&job)?;
            job.cancel.notify_one();
            job.wire()
        }
        Cmd::CloneRepos {} => repos().await,
    })
}

#[cfg(test)]
mod tests;
