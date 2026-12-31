//! Who is asking and about which repository: what every `atlas work` command starts from. Read from git, never only from
//! the registry, so a worktree Atlas did not make is seen too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use super::clean::Fut;
use super::git::{git, run};
use super::naming::slug;
use super::registry::{self, Entry};

/// Why a command did not do it: a stable `code`, what to say, and the command to run next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
    pub next: Option<String>,
}

impl Refusal {
    pub fn new(code: &'static str, message: impl Into<String>, next: Option<String>) -> Refusal {
        Refusal {
            code,
            message: message.into(),
            next,
        }
    }
}

/// git's own words, when no rule of ours is the reason.
impl From<String> for Refusal {
    fn from(message: String) -> Refusal {
        Refusal::new("wt.failed", message, None)
    }
}

/// The caller of a command: an agent session when the environment names one, else the person.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    pub session: Option<String>,
    /// An agent's shell, whether or not it says which session it is.
    pub agent: bool,
    pub user: String,
}

impl Caller {
    pub fn from_env(env: impl Fn(&str) -> Option<String>) -> Caller {
        let var = |k: &str| env(k).filter(|v| !v.is_empty());
        let session = match var("PI_SESSION_ID") {
            Some(id) => Some(root_session(id, var("PI_SESSION_FILE"))),
            None => var("CLAUDE_CODE_SESSION_ID").or_else(|| var("CODEX_THREAD_ID")),
        };
        let agent = session.is_some()
            || ["OMPCODE", "CLAUDECODE", "CODEX_SANDBOX"]
                .iter()
                .any(|k| var(k).is_some());
        Caller {
            session,
            agent,
            user: var("USER")
                .or_else(|| var("USERNAME"))
                .unwrap_or_else(|| "someone".into()),
        }
    }

    /// `owner=session:<id>` or `human:<user>`; `None` for an agent that does not say which session it is.
    fn owner(&self) -> Option<String> {
        match &self.session {
            Some(s) => Some(format!("owner=session:{s}")),
            None if self.agent => None,
            None => Some(format!("human:{}", self.user)),
        }
    }

    pub fn lock_reason(&self, name: &str) -> Result<String, Refusal> {
        let owner = self.owner().ok_or_else(|| {
            Refusal::new(
                "wt.no_session",
                "this agent's session id is not known, so the worktree cannot be locked for it",
                None,
            )
        })?;
        Ok(format!("{owner} {name}"))
    }

    /// May this caller release a lock with `reason`? Their own; Atlas's own only for a person.
    pub fn may_unlock(&self, reason: &str) -> bool {
        let own = self
            .owner()
            .is_some_and(|o| reason == o || reason.starts_with(&format!("{o} ")));
        own || (!self.agent
            && atlas_core::worktree_lock::owner_of(reason)
                == Some(atlas_core::worktree_lock::APP_OWNER))
    }
}

/// The session that owns what an omp agent creates: for a `task` subagent the root of its chain, so the session that
/// spawned it can remove what it left (`scripts/lib/agent-guard/locks.ts` is the same rule).
fn root_session(own: String, file: Option<String>) -> String {
    let header = |file: &str| -> Option<Value> {
        use std::io::Read;
        let mut head = String::new();
        std::fs::File::open(file)
            .ok()?
            .take(16 * 1024)
            .read_to_string(&mut head)
            .ok()?;
        head.lines()
            .take(3)
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["type"] == "session")
    };
    let Some(mut h) = file.as_deref().and_then(header) else {
        return own;
    };
    let mut id = own.clone();
    for _ in 0..8 {
        if h["forkTrigger"] != "task" {
            return id;
        }
        let Some(parent) = h["parentSession"].as_str().and_then(header) else {
            return own;
        };
        let Some(next) = parent["id"].as_str() else {
            return own;
        };
        id = next.to_string();
        h = parent;
    }
    own
}

/// Runs `gh <args>`.
pub type Gh = Box<dyn Fn(Vec<String>) -> Fut + Send + Sync>;

/// What a command runs with.
pub struct Ctx {
    /// `~/.atlas`.
    pub base: PathBuf,
    pub caller: Caller,
    pub gh: Gh,
}

/// The real `gh`, in `dir`. Absent or offline, every answer it would give is only a proof that is missing.
pub fn gh_in(dir: PathBuf) -> Gh {
    Box::new(move |args| {
        let dir = dir.clone();
        Box::pin(async move {
            let mut argv = vec!["gh"];
            argv.extend(args.iter().map(String::as_str));
            run(&dir, &argv, &BTreeMap::new(), 20_000).await
        })
    })
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
    /// `Some("")`: locked without a reason.
    pub lock: Option<String>,
    pub main: bool,
}

impl Tree {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// A repository on this machine: its primary checkout and every worktree git knows.
#[derive(Debug)]
pub struct Repo {
    pub root: PathBuf,
    pub trees: Vec<Tree>,
}

fn real(p: &Path) -> PathBuf {
    atlas_core::paths::canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

impl Repo {
    /// The repository of `dir` (the primary checkout or any of its worktrees).
    pub async fn open(dir: &Path) -> Result<Repo, Refusal> {
        let list = git(dir, &["worktree", "list", "--porcelain"])
            .await
            .map_err(|e| Refusal::new("wt.not_a_repo", e, None))?;
        let mut trees = Vec::new();
        for (i, block) in list.split("\n\n").enumerate() {
            let mut lines = block.lines();
            let Some(path) = lines.next().and_then(|l| l.strip_prefix("worktree ")) else {
                continue;
            };
            let (mut head, mut branch) = (String::new(), None);
            for line in lines {
                if let Some(h) = line.strip_prefix("HEAD ") {
                    head = h.to_string();
                } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                    branch = Some(b.to_string());
                }
            }
            trees.push(Tree {
                path: real(Path::new(path)),
                head,
                branch,
                lock: atlas_core::worktree_lock::reason_in(block, path),
                main: i == 0,
            });
        }
        let root = trees
            .first()
            .map(|t| t.path.clone())
            .ok_or_else(|| Refusal::new("wt.not_a_repo", "not a git repository", None))?;
        Ok(Repo { root, trees })
    }

    /// The worktree with this branch or folder name (a name without the branch prefix included).
    pub fn find(&self, name: &str) -> Option<&Tree> {
        let slugged = slug(name);
        self.trees
            .iter()
            .find(|t| t.branch.as_deref() == Some(name))
            .or_else(|| {
                self.trees
                    .iter()
                    .find(|t| !t.main && (t.name() == name || t.name() == slugged))
            })
    }

    pub fn get(&self, name: &str) -> Result<&Tree, Refusal> {
        self.find(name).ok_or_else(|| {
            Refusal::new(
                "wt.unknown",
                format!("no worktree has the branch or folder {name}"),
                Some("atlas work ls".into()),
            )
        })
    }

    /// The worktree `dir` is in.
    pub async fn at(&self, dir: &Path) -> Result<&Tree, Refusal> {
        let top = git(dir, &["rev-parse", "--show-toplevel"]).await?;
        let top = real(Path::new(top.trim()));
        self.trees
            .iter()
            .find(|t| t.path == top)
            .ok_or_else(|| Refusal::new("wt.unknown", "not inside a worktree", None))
    }
}

/// The folder `--repo` names: a path, or the folder name or id of a project Atlas knows.
pub fn folder_of(base: &Path, arg: &str) -> Result<PathBuf, Refusal> {
    if Path::new(arg).is_dir() {
        return Ok(PathBuf::from(arg));
    }
    registry::load_at(&registry::path_in(base))?
        .into_iter()
        .filter(|e| e.host.is_none())
        .find(|e| e.id == arg || Path::new(&e.root).file_name().is_some_and(|n| n == arg))
        .map(|e| PathBuf::from(e.root))
        .ok_or_else(|| {
            Refusal::new(
                "wt.not_a_repo",
                format!("no repository at or named {arg}"),
                None,
            )
        })
}

/// The registry entry of the repository at `root`; one Atlas does not know yet is added as hostd and the desktop add it.
pub fn register(base: &Path, root: &Path) -> Result<Entry, String> {
    let path = registry::path_in(base);
    let want = atlas_core::worktree_lock::norm(&root.to_string_lossy());
    let same = |e: &Entry| {
        e.host.is_none() && e.parent.is_none() && atlas_core::worktree_lock::norm(&e.root) == want
    };
    if let Some(e) = registry::load_at(&path)?.into_iter().find(same) {
        return Ok(e);
    }
    registry::edit_at(&path, |entries| {
        if let Some(e) = entries.iter().find(|e| same(e)) {
            return Ok(e.clone());
        }
        let entry = Entry {
            id: registry::id_for(root),
            root: root.to_string_lossy().into_owned(),
            pinned: false,
            added: atlas_core::time::utc_rfc3339_now(),
            parent: None,
            port_offset: 0,
            branch: None,
            host: None,
            identity: None,
            project: false,
            order: None,
        };
        entries.push(entry.clone());
        Ok(entry)
    })
}

/// Every worktree of the repository, primary checkout first, with its git state read live.
pub async fn ls(base: &Path, repo: &Repo) -> Result<Vec<Value>, Refusal> {
    let known = registry::load_at(&registry::path_in(base))?;
    let mut rows = Vec::new();
    for t in &repo.trees {
        let entry = known.iter().find(|e| {
            e.host.is_none()
                && atlas_core::worktree_lock::norm(&e.root)
                    == atlas_core::worktree_lock::norm(&t.path.to_string_lossy())
        });
        // `null` is "could not tell", never "clean".
        let dirty = git(&t.path, &["--no-optional-locks", "status", "--porcelain"])
            .await
            .ok()
            .map(|s| !s.trim().is_empty());
        rows.push(json!({
            "name": t.name(),
            "path": t.path,
            "branch": t.branch,
            "head": t.head,
            "main": t.main,
            "exists": t.path.is_dir(),
            "dirty": dirty,
            "locked": t.lock,
            "known": entry.is_some(),
            "port_offset": entry.map(|e| e.port_offset),
        }));
    }
    Ok(rows)
}
