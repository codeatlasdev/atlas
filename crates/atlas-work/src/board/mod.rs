//! The board of a repository: holds, claims and known failures, for every computer with push access and no server.
//! One ref of the repository's own remote, `refs/atlas/board`, a commit with one small JSON ([`store`]).
//!
//! What is on it was written by others and is shown to agents: text is cleaned before it is stored and shown.

mod store;
#[cfg(all(test, unix))]
mod tests;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use atlas_core::sys::CommandExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::worktrees::repo::Caller;

pub(crate) use store::{FETCH_REFSPEC, fetched};
pub use store::{Refresh, read};

pub const HOLD: &str = "hold";
pub const CLAIM: &str = "claim";
pub const KNOWN: &str = "known";
/// An agent holds no longer than this.
pub const AGENT_HOLD_S: u64 = 2 * 3600;
const MAX_ENTRIES: usize = 200;
const MAX_TEXT: usize = 200;

/// Who wrote an entry. `extra`, here and below: what a newer Atlas wrote, kept when an older one writes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct By {
    /// Stable and random: one per computer and session. All a public repository's board has to tell writers apart.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub computer: String,
    pub name: String,
    pub email: String,
    pub agent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
    /// The caller says the repository of this write is private ([`is_private`]). Anything else is public.
    #[serde(skip)]
    pub private: bool,
}

impl By {
    /// The caller of a command in `dir`: this computer, the git identity, agent or person.
    pub fn of(dir: &Path, caller: &Caller) -> Self {
        let config = |key: &str| {
            crate::check::git::run(dir, &["config", "--get", key], None)
                .ok()
                .map(|v| clean(v.trim()))
                .filter(|v| !v.is_empty())
        };
        let name = config("user.name").unwrap_or_else(|| clean(&caller.user));
        Self {
            id: writer_id(caller.session.as_deref()),
            private: false,
            computer: clean(&atlas_core::sys::hostname().unwrap_or_else(|| "?".into())),
            email: config("user.email").unwrap_or_default(),
            name,
            agent: caller.agent,
            session: caller.session.clone(),
            extra: Map::new(),
        }
    }

    /// The same session; without one, the same kind of caller with the same identity on the same computer.
    pub fn same(&self, other: &By) -> bool {
        if !self.id.is_empty() && !other.id.is_empty() {
            return self.agent == other.agent && self.id == other.id;
        }
        match (&self.session, &other.session) {
            (Some(a), Some(b)) => a == b,
            (None, None) => {
                self.agent == other.agent
                    && self.computer == other.computer
                    && self.email == other.email
                    && self.name == other.name
            }
            _ => false,
        }
    }

    /// `an agent of Ana on linux`, or `Ana on linux`.
    pub fn who(&self) -> String {
        let mut who = clean(&self.name);
        if !self.computer.is_empty() {
            who = format!("{who} on {}", clean(&self.computer));
        }
        if self.agent {
            format!("an agent of {who}")
        } else {
            who
        }
    }
}

/// The id of this computer and `session`: a hash with a random secret of this computer, so it says nothing of either.
fn writer_id(session: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let file = atlas_core::paths::atlas_home().join("board-id");
    let read = || {
        std::fs::read_to_string(&file)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let secret = read().unwrap_or_else(|| {
        let made = atlas_core::sys::random_hex(16).unwrap_or_default();
        if let Some(parent) = file.parent() {
            drop(std::fs::create_dir_all(parent));
        }
        drop(std::fs::write(&file, &made));
        read().unwrap_or(made)
    });
    // No randomness: no id, and writers are told apart by what else the entry says.
    if secret.is_empty() {
        return String::new();
    }
    let mut hash = Sha256::new();
    hash.update(secret.as_bytes());
    hash.update(b"\0");
    hash.update(session.unwrap_or_default().as_bytes());
    hash.finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether only invited people read what is pushed to `origin`: GitHub says `PRIVATE` of its one push address.
/// Anything else is public: no origin, several addresses, another host, no `gh`, offline, an error.
pub fn is_private(dir: &Path) -> bool {
    let Ok(urls) = crate::check::git::run(
        dir,
        &["remote", "get-url", "--push", "--all", "origin"],
        None,
    ) else {
        return false;
    };
    let mut urls = urls.lines();
    let (Some(url), None) = (urls.next(), urls.next()) else {
        return false;
    };
    // A token in the address is not handed to another program's arguments.
    let url = match url.split_once("://") {
        Some((scheme, rest)) => {
            let host_on = rest
                .find('@')
                .filter(|at| *at < rest.find('/').unwrap_or(rest.len()));
            format!("{scheme}://{}", host_on.map_or(rest, |at| &rest[at + 1..]))
        }
        None => url.to_string(),
    };
    visibility(dir, &url).is_some_and(|v| v == "PRIVATE")
}

/// What `gh` says, within ten seconds.
fn visibility(dir: &Path, url: &str) -> Option<String> {
    let mut child = std::process::Command::new("gh")
        .args([
            "repo",
            "view",
            url,
            "--json",
            "visibility",
            "-q",
            ".visibility",
        ])
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .no_window()
        .spawn()
        .ok()?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while child.try_wait().ok()?.is_none() {
        if std::time::Instant::now() >= until {
            drop(child.kill());
            drop(child.wait());
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// [`HOLD`], [`CLAIM`], [`KNOWN`], or one of a newer Atlas.
    pub kind: String,
    pub why: String,
    pub by: By,
    /// Unix seconds.
    pub at: u64,
    /// Unix seconds; `None` never ends by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// Of a claim: globs relative to the repository; a folder covers what is in it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// Of a known failure: a check id or the name of a test.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<u64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Entry {
    fn active(&self, now: u64) -> bool {
        self.until.is_none_or(|u| u > now)
    }

    /// Whether one of the claimed paths covers one of `files`.
    pub fn covers<'a>(&self, files: impl IntoIterator<Item = &'a str>) -> bool {
        let mut set = globset::GlobSetBuilder::new();
        for path in &self.paths {
            let path = path.trim_end_matches('/');
            for glob in [path.to_string(), format!("{path}/**")] {
                if let Ok(g) = globset::Glob::new(&glob) {
                    set.add(g);
                }
            }
        }
        set.build()
            .is_ok_and(|set| files.into_iter().any(|f| set.is_match(f)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Board {
    pub v: u32,
    pub entries: Vec<Entry>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            v: 1,
            entries: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl Board {
    /// The entries that have not ended.
    pub fn active(&self, now: u64) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.active(now))
    }

    /// The hold that ends last: what a landing waits for.
    pub fn hold(&self, now: u64) -> Option<&Entry> {
        self.active(now)
            .filter(|e| e.kind == HOLD)
            .max_by_key(|e| e.until.unwrap_or(u64::MAX))
    }

    /// The known failure a failed check is: by its id, or by a test its output names as failing.
    pub fn known(&self, now: u64, id: &str, output: &str) -> Option<&Entry> {
        let failing = |line: &str| {
            let line = line.to_lowercase();
            ["fail", "panic", "error", "✗"]
                .iter()
                .any(|w| line.contains(w))
        };
        self.active(now).filter(|e| e.kind == KNOWN).find(|e| {
            e.check
                .as_deref()
                .is_some_and(|c| c == id || output.lines().any(|l| l.contains(c) && failing(l)))
        })
    }

    /// Takes what says who somebody is out of every entry: for a board that anybody can read.
    fn scrub(&mut self) {
        for by in self.entries.iter_mut().map(|e| &mut e.by) {
            by.computer.clear();
            by.email.clear();
            by.session = None;
            by.extra.clear();
        }
    }

    /// Ended entries leave, then the oldest of what is not a hold.
    fn bound(&mut self, now: u64) {
        self.entries.retain(|e| e.active(now));
        while self.entries.len() > MAX_ENTRIES {
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| (e.kind == HOLD, e.at))
                .map(|(i, _)| i);
            let Some(i) = oldest else { break };
            self.entries.remove(i);
        }
    }
}

/// A refused write, or a board that cannot be read.
#[derive(Debug, Clone)]
pub struct Refused {
    pub code: &'static str,
    pub message: String,
    pub next: Option<String>,
}

fn refused(code: &'static str, message: impl Into<String>, next: Option<&str>) -> Box<Refused> {
    Box::new(Refused {
        code,
        message: message.into(),
        next: next.map(str::to_string),
    })
}

/// One line, short: no control characters reach a terminal or an agent.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_TEXT)
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `2026-12-29 14:05`, this computer's time.
pub fn date(unix: u64) -> String {
    i64::try_from(unix)
        .ok()
        .and_then(|s| jiff::Timestamp::from_second(s).ok())
        .map_or_else(String::new, |t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
}

/// A path as claims are stored: from the top of the repository. What names nothing under `dir` is taken as such.
pub fn repo_path(dir: &Path, arg: &str) -> String {
    let arg = arg.strip_prefix("./").unwrap_or(arg);
    let prefix =
        crate::check::git::run(dir, &["rev-parse", "--show-prefix"], None).unwrap_or_default();
    // A glob exists when the folder before its first `*` does.
    let fixed = arg.split(['*', '?', '[', '{']).next().unwrap_or_default();
    if !fixed.is_empty() && !Path::new(arg).is_absolute() && dir.join(fixed).exists() {
        format!("{}{arg}", prefix.trim())
    } else {
        arg.to_string()
    }
}

/// `90m`, `2h`, `3d`.
pub fn seconds(text: &str) -> Option<u64> {
    let unit = match text.chars().last()? {
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => return None,
    };
    text[..text.len() - 1]
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)?
        .checked_mul(unit)
}

fn entry(kind: &str, by: &By, why: &str, lasts: u64) -> Entry {
    let at = now();
    Entry {
        kind: kind.into(),
        why: clean(why),
        by: by.clone(),
        at,
        until: Some(at.saturating_add(lasts)),
        ..Entry::default()
    }
}

/// Adds `new`, taking the place of the same caller's entry about the same thing.
fn put(dir: &Path, new: Entry) -> Result<Entry, Box<Refused>> {
    store::update(dir, &new.by.clone(), |board| {
        board.entries.retain(|e| {
            !(e.kind == new.kind
                && e.by.same(&new.by)
                && e.check == new.check
                && e.paths == new.paths)
        });
        board.entries.push(new.clone());
        Ok(new.clone())
    })
}

/// Nothing lands anywhere until this ends or is released.
pub fn hold(dir: &Path, by: &By, why: &str, lasts: u64) -> Result<Entry, Box<Refused>> {
    if by.agent && lasts > AGENT_HOLD_S {
        return Err(refused(
            "board.hold_too_long",
            "an agent holds for 2 h at most: a person holds longer",
            Some("atlas work hold <why> --for 2h"),
        ));
    }
    put(dir, entry(HOLD, by, why, lasts))
}

pub fn claim(
    dir: &Path,
    by: &By,
    paths: &[String],
    why: &str,
    lasts: u64,
) -> Result<Entry, Box<Refused>> {
    let mut new = entry(CLAIM, by, why, lasts);
    new.paths = paths.iter().map(|p| clean(p)).collect();
    put(dir, new)
}

pub fn known(
    dir: &Path,
    by: &By,
    check: &str,
    why: &str,
    issue: Option<u64>,
    lasts: u64,
) -> Result<Entry, Box<Refused>> {
    let mut new = entry(KNOWN, by, why, lasts);
    new.check = Some(clean(check));
    new.issue = issue;
    // One record per failure, whoever wrote the last.
    store::update(dir, by, |board| {
        let since = board
            .entries
            .iter()
            .find(|e| e.kind == KNOWN && e.check == new.check)
            .map(|e| e.at);
        board
            .entries
            .retain(|e| !(e.kind == KNOWN && e.check == new.check));
        let mut new = new.clone();
        new.at = since.unwrap_or(new.at);
        board.entries.push(new.clone());
        Ok(new)
    })
}

/// Without `what`: the holds the caller may release. With it: the claim of that path or the known failure of that
/// name. An agent releases its own; a person any.
pub fn release(dir: &Path, by: &By, what: Option<&str>) -> Result<Vec<Entry>, Box<Refused>> {
    store::update(dir, by, |board| {
        let named = |e: &Entry| match what {
            None => e.kind == HOLD,
            Some(w) => e.check.as_deref() == Some(w) || e.paths.iter().any(|p| p == w),
        };
        let (gone, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut board.entries)
            .into_iter()
            .partition(|e| named(e) && (!by.agent || e.by.same(by)));
        board.entries = kept;
        if gone.is_empty()
            && let Some(other) = board.entries.iter().find(|e| named(e))
        {
            return Err(refused(
                "board.not_yours",
                format!(
                    "it is of {}: an agent releases only its own, a person any",
                    other.by.who()
                ),
                None,
            ));
        }
        Ok(gone)
    })
}

/// The lines of the note a session reads as it starts: every hold, and the claims of others that cover `files`, the
/// files this worktree changes (every one when it changes none yet). Local copy only, no network.
pub(crate) fn note(dir: &Path, files: &[&str], caller: &Caller) -> Option<String> {
    let board = read(dir).ok()?;
    if board.entries.is_empty() {
        return None;
    }
    let me = By::of(dir, caller);
    let now = now();
    let mut lines = Vec::new();
    if let Some(h) = board.hold(now) {
        lines.push(format!(
            "Nothing lands until {}: {} holds the repository: {:?}",
            date(h.until.unwrap_or_default()),
            h.by.who(),
            clean(&h.why)
        ));
    }
    let claims = board.active(now).filter(|e| {
        e.kind == CLAIM && !e.by.same(&me) && (files.is_empty() || e.covers(files.iter().copied()))
    });
    for c in claims.take(3) {
        lines.push(format!(
            "Claimed by {} until {}: {}{}",
            c.by.who(),
            date(c.until.unwrap_or_default()),
            clean(&c.paths.join(", ")),
            if c.why.is_empty() {
                String::new()
            } else {
                format!(" ({:?})", clean(&c.why))
            }
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}
