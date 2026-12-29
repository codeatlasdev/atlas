//! Who holds a worktree, and whether they are still there.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use atlas_core::worktree_lock::{APP_OWNER, owner_of};
use serde::Serialize;

/// A transcript written this recently belongs to a session that may be between two writes.
const QUIET: Duration = Duration::from_secs(3600);

/// The person or agent this command serves.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    /// The agent session id, `None` for a person or an agent that does not say.
    pub session: Option<String>,
    /// An agent's shell, whether or not it says which session it is.
    pub agent: bool,
    pub user: String,
}

impl Caller {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let session = var("PI_SESSION_ID")
            .map(|id| root_session(id, var("PI_SESSION_FILE").as_deref().map(Path::new)))
            .or_else(|| var("CLAUDE_CODE_SESSION_ID"))
            .or_else(|| var("CODEX_THREAD_ID"));
        let agent = session.is_some()
            || ["OMPCODE", "CLAUDECODE", "CODEX_SANDBOX"]
                .iter()
                .any(|k| var(k).is_some());
        let user = var("USER").or_else(|| var("USERNAME")).unwrap_or_default();
        Self {
            session,
            agent,
            user,
        }
    }

    /// Is this lock the caller's: their session's, or (a person) their own or Atlas's.
    pub fn owns(&self, reason: &str) -> bool {
        if let Some(session) = &self.session {
            return owner_of(reason)
                .and_then(|o| o.strip_prefix("session:"))
                .is_some_and(|id| id == session);
        }
        if self.agent {
            return false;
        }
        owner_of(reason) == Some(APP_OWNER)
            || reason
                .strip_prefix("owner=human:")
                .and_then(|r| r.split_whitespace().next())
                == Some(self.user.as_str())
    }
}

/// omp gives each subagent a session of its own; the worktrees are locked for the one that started the chain.
pub(super) fn root_session(own: String, file: Option<&Path>) -> String {
    fn header(file: &Path) -> Option<serde_json::Value> {
        use std::io::{BufRead as _, Read as _};
        let head = std::io::BufReader::new(std::fs::File::open(file).ok()?.take(16 * 1024));
        head.lines()
            .take(3)
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(&l).ok())
            .find(|v| v["type"] == "session")
    }
    let mut next = file.and_then(header);
    let mut id = own.clone();
    for _ in 0..16 {
        let Some(h) = next.filter(|h| h["forkTrigger"] == "task") else {
            return id;
        };
        next = h["parentSession"]
            .as_str()
            .and_then(|p| header(Path::new(p)));
        let Some(parent) = next.as_ref().and_then(|p| p["id"].as_str()) else {
            return own;
        };
        id = parent.to_string();
    }
    own
}

#[derive(Debug, Clone, Serialize)]
pub struct Holder {
    /// `session`, `app`, `person` or `other`.
    pub kind: &'static str,
    /// Session id or user name.
    pub id: Option<String>,
    /// The lock reason as git stores it.
    pub reason: String,
}

impl Holder {
    pub fn of(reason: &str) -> Self {
        let (kind, id) = match owner_of(reason) {
            Some(APP_OWNER) => ("app", None),
            Some(o) => ("session", o.strip_prefix("session:")),
            None => match reason.strip_prefix("owner=human:") {
                Some(r) => ("person", r.split_whitespace().next()),
                None => ("other", None),
            },
        };
        Self {
            kind,
            id: id.map(str::to_string),
            reason: reason.to_string(),
        }
    }
}

/// The session transcripts of omp, Claude Code and Codex under `home`, listed once.
pub(super) struct Transcripts(Vec<PathBuf>);

impl Transcripts {
    pub fn read(home: &Path) -> Self {
        fn walk(dir: &Path, depth: u8, into: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = e.path();
                if path.extension().is_some_and(|x| x == "jsonl") {
                    into.push(path);
                } else if depth > 0 {
                    walk(&path, depth - 1, into);
                }
            }
        }
        let mut found = Vec::new();
        walk(&home.join(".omp/agent/sessions"), 1, &mut found);
        walk(&home.join(".claude/projects"), 1, &mut found);
        walk(&home.join(".codex/sessions"), 3, &mut found);
        Self(found)
    }

    /// `Some(true)` written within the hour, `Some(false)` on this machine and quiet, `None` unknown.
    pub fn alive(&self, session: &str) -> Option<bool> {
        if session.len() < 8 {
            return None;
        }
        let mut quiet = None;
        for path in &self.0 {
            let named = path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with(session));
            if !named {
                continue;
            }
            let written = path.metadata().and_then(|m| m.modified()).ok()?;
            if SystemTime::now()
                .duration_since(written)
                .map_or(true, |age| age < QUIET)
            {
                return Some(true);
            }
            quiet = Some(false);
        }
        quiet
    }
}
