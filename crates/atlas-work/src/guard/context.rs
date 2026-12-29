//! What the guard knows about the machine: the checkout the session is in, the other checkouts and their locks, the
//! folders anyone may write and the maintainer's override.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

use atlas_core::sys::CommandExt as _;

use super::paths::{self, physical};
use super::{Action, Refusal, Verdict};

/// The environment variable a maintainer sets, before launching the agent, to lift a guard. Agents never set it.
pub const OVERRIDE_ENV: &str = "ATLAS_MAINTAINER_OK";

/// The same actions granted to every session on this machine. Only the global config counts (a repository's own config
/// travels with worktrees agents write), and agents cannot set it.
pub const GRANT_KEY: &str = "atlas.maintainerOk";

#[derive(Debug)]
pub struct Tree {
    /// Top level of the checkout.
    pub root: PathBuf,
    /// The repository's primary checkout (the one that owns `.git/`), not a linked worktree.
    pub primary: bool,
    /// Top levels of every checkout of this repository, the primary one and this one included.
    pub all: Vec<PathBuf>,
    /// The primary checkout (the first entry of `git worktree list`).
    pub main: PathBuf,
    /// `git config atlas.agentWrites deny` in the primary checkout: the maintainer asked to keep agents out of it.
    pub deny_primary: bool,
    /// Locked worktrees to their lock reason (`""`: locked without one).
    pub locks: HashMap<PathBuf, String>,
}

pub struct Ctx {
    /// Where the session started.
    pub cwd: PathBuf,
    pub home: PathBuf,
    /// Directories agents may always write: temp dirs and the harnesses' own state.
    pub scratch: Vec<PathBuf>,
    pub temp: PathBuf,
    /// What the environment lifts, and what the machine grants. The grant is read only when something is about to be
    /// refused: an allowed call does not pay for it.
    lifted: Lifted,
    granted: OnceCell<Lifted>,
    /// The agent session this process serves, when the harness says.
    pub session: Option<String>,
    /// The session runs inside a job that holds a heavy slot: nothing more to queue.
    pub heavy_job: bool,
    /// Override names that are not actions (they lift nothing), for the caller to say.
    warnings: RefCell<Vec<String>>,
    env: HashMap<String, String>,
    trees: RefCell<HashMap<PathBuf, Option<Rc<Tree>>>>,
    strict: RefCell<HashMap<PathBuf, bool>>,
}

#[derive(Default)]
struct Lifted {
    actions: Vec<Action>,
    all: bool,
}

impl Ctx {
    /// Read the real machine. `env` is the environment of the session (`HOME`, the override, `ATLAS_HEAVY_JOB`).
    pub fn read(cwd: &Path, env: HashMap<String, String>, session: Option<&str>) -> Ctx {
        let home = env
            .get("HOME")
            .or_else(|| env.get("USERPROFILE"))
            .map_or_else(atlas_core::paths::home_dir, PathBuf::from);
        let temp = std::env::temp_dir();
        let cwd_abs = physical(&cwd.to_string_lossy(), cwd, &home);
        let own = [".claude", ".codex", ".omp", ".atlas", ".agents"].map(|d| home.join(d));
        let scratch = [temp.clone(), "/tmp".into(), "/var/tmp".into()]
            .into_iter()
            .chain(own)
            .map(|d| physical(&d.to_string_lossy(), &cwd_abs, &home))
            .collect();
        let mut ctx = Ctx {
            cwd: cwd_abs,
            home,
            scratch,
            temp,
            lifted: Lifted::default(),
            granted: OnceCell::new(),
            session: session.filter(|s| !s.is_empty()).map(str::to_string),
            heavy_job: env
                .get(atlas_core::heavy::ENV_JOB)
                .is_some_and(|v| !v.is_empty()),
            warnings: RefCell::default(),
            env,
            trees: RefCell::default(),
            strict: RefCell::default(),
        };
        ctx.lifted = ctx.parse_lifted(OVERRIDE_ENV, ctx.env.get(OVERRIDE_ENV).map(String::as_str));
        ctx
    }

    fn parse_lifted(&self, source: &str, raw: Option<&str>) -> Lifted {
        let mut lifted = Lifted::default();
        for name in raw
            .unwrap_or_default()
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|n| !n.is_empty())
        {
            if name == "all" {
                lifted.all = true;
            } else if let Some(a) = Action::LIFTABLE.into_iter().find(|a| a.name() == name) {
                lifted.actions.push(a);
            } else {
                let valid = Action::LIFTABLE.map(Action::name).join(", ");
                self.warnings.borrow_mut().push(format!(
                    "{source}: unknown action '{name}' ignored; valid: {valid}, all"
                ));
            }
        }
        lifted
    }

    pub fn lifted(&self, action: Action) -> bool {
        let has = |l: &Lifted| l.all || l.actions.contains(&action);
        // Read on every call that would be refused, so a maintainer gives or takes it back without relaunching.
        has(&self.lifted)
            || has(self.granted.get_or_init(|| {
                let granted = self.git(None, &["config", "--global", "--get", GRANT_KEY]);
                self.parse_lifted(GRANT_KEY, granted.as_deref())
            }))
    }

    /// The override names said so far that lift nothing.
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.borrow().clone()
    }

    /// A refusal naming `action`, unless the maintainer's override lifts it.
    pub(super) fn deny(&self, action: Action, message: String) -> Verdict {
        (!self.lifted(action)).then(|| Refusal {
            action,
            message: format!(
                "{message}\nMaintainer override, set before the session starts (never by the agent): {OVERRIDE_ENV}={}",
                action.name()
            ),
        })
    }

    /// `git <args>` in `dir`: its trimmed stdout when it succeeds.
    pub(super) fn git(&self, dir: Option<&Path>, args: &[&str]) -> Option<String> {
        stdout_of(self.command(dir, args).output().ok()?)
    }

    fn command(&self, dir: Option<&Path>, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .envs(&self.env)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .no_window();
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        cmd
    }

    pub(super) fn physical(&self, p: &str, base: &Path) -> PathBuf {
        physical(p, base, &self.home)
    }

    /// The checkout the session runs in. `None` outside git: only the rules about checkouts apply.
    pub fn tree(&self) -> Option<Rc<Tree>> {
        self.tree_at(&self.cwd)
    }

    /// The checkout containing `dir` (which may not exist yet), of any repository.
    pub(super) fn tree_at(&self, dir: &Path) -> Option<Rc<Tree>> {
        let at = paths::existing_dir(&self.physical(&dir.to_string_lossy(), &self.cwd));
        if let Some(t) = self.trees.borrow().get(&at) {
            return t.clone();
        }
        let tree = self.read_tree(&at).map(Rc::new);
        self.trees.borrow_mut().insert(at, tree.clone());
        tree
    }

    fn read_tree(&self, cwd: &Path) -> Option<Tree> {
        // `-z` keeps a path with a newline in one piece; git before 2.36 has no `-z` for this command. It runs beside
        // `rev-parse`: in a repository with dozens of worktrees it is the slow one.
        let listing = self
            .command(Some(cwd), &["worktree", "list", "--porcelain", "-z"])
            .spawn()
            .ok();
        let out = self.git(
            Some(cwd),
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
                "--absolute-git-dir",
            ],
        );
        let listed = listing
            .and_then(|c| c.wait_with_output().ok())
            .and_then(stdout_of);
        let out = out?;
        let mut lines = out.lines();
        let (top, common, git_dir) = (lines.next()?, lines.next()?, lines.next()?);
        let real = |p: &str| self.physical(p, cwd);
        let root = real(top);
        let (list, sep) = match listed {
            Some(z) => (z, '\0'),
            None => (
                self.git(Some(cwd), &["worktree", "list", "--porcelain"])
                    .unwrap_or_default(),
                '\n',
            ),
        };
        let mut all = Vec::new();
        let mut locks = HashMap::new();
        for line in list.split(sep) {
            if let Some(p) = line.strip_prefix("worktree ") {
                all.push(real(p));
            } else if (line == "locked" || line.starts_with("locked "))
                && let Some(last) = all.last()
            {
                let reason = line.strip_prefix("locked ").unwrap_or_default();
                locks.insert(last.clone(), reason.to_string());
            }
        }
        if !all.contains(&root) {
            all.push(root.clone());
        }
        let primary = real(common) == real(git_dir);
        Some(Tree {
            primary,
            main: all.first().unwrap_or(&root).clone(),
            all,
            deny_primary: primary
                && self
                    .git(Some(cwd), &["config", "--get", "atlas.agentWrites"])
                    .as_deref()
                    == Some("deny"),
            locks,
            root,
        })
    }

    /// Branch checked out in the checkout containing `dir`.
    pub(super) fn branch(&self, dir: &Path) -> Option<String> {
        self.git(Some(dir), &["symbolic-ref", "--short", "-q", "HEAD"])
            .filter(|b| !b.is_empty())
    }

    /// Does the checkout hold work a discard would lose? One that cannot be read counts as holding some.
    pub(super) fn dirty(&self, root: &Path) -> bool {
        self.git(Some(root), &["status", "--porcelain"])
            .is_none_or(|s| !s.is_empty())
    }

    /// Is `ancestor` reachable from `descendant`? An object this clone does not have counts as "no".
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> bool {
        self.git(
            Some(&self.cwd),
            &["merge-base", "--is-ancestor", ancestor, descendant],
        )
        .is_some()
    }

    /// Does the session's project, or the one `at` is in, ask for the strict rules?
    pub(super) fn strict(&self, at: &Path) -> bool {
        self.strict_project(&self.cwd) || self.strict_project(at)
    }

    /// `agents.guard: strict` in the atlas.yaml of the checkout containing `dir`, or of its primary checkout: an agent
    /// that edits the copy in its own worktree does not lift it. With no level in the primary checkout's atlas.yaml,
    /// the local git config that trusts the repository's own guard means strict too.
    fn strict_project(&self, dir: &Path) -> bool {
        if let Some(s) = self.strict.borrow().get(dir) {
            return *s;
        }
        let main = self.tree_at(dir).map(|t| t.main.clone());
        let declared = main.as_deref().and_then(declared_strict);
        let strict = declared_strict(&paths::existing_dir(dir)) == Some(true)
            || declared.unwrap_or_else(|| main.is_some_and(|m| trusts_own_guard(&m)));
        self.strict.borrow_mut().insert(dir.to_path_buf(), strict);
        strict
    }
}

/// `atlas.agentGuard = true`, or the hooks path `scripts/setup.ts` sets in a checkout that carries the guard. Only the
/// repository's own config file counts: no clone carries it, and a global or included value says nothing here. The file
/// is read directly: a git process costs a fifth of the call's budget, and these two keys are written by `git config`.
fn trusts_own_guard(main: &Path) -> bool {
    let Ok(config) = std::fs::read_to_string(main.join(".git").join("config")) else {
        return false;
    };
    let (mut section, mut opted, mut hooks) = (String::new(), None, None);
    for line in config.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            section = header.trim_end_matches(']').to_ascii_lowercase();
        } else if let Some((key, value)) = line.split_once('=') {
            let value = value.trim().trim_matches('"');
            match (section.as_str(), key.trim().to_ascii_lowercase().as_str()) {
                ("atlas", "agentguard") => opted = Some(value == "true"),
                ("core", "hookspath") => hooks = Some(value == "scripts/git-hooks"),
                _ => {}
            }
        }
    }
    let carries = || {
        main.join("scripts/agent-guard.ts").is_file()
            && main.join("scripts/lib/agent-guard/decide.ts").is_file()
    };
    opted == Some(true) || (hooks == Some(true) && carries())
}

fn stdout_of(out: std::process::Output) -> Option<String> {
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The level `atlas.yaml` writes for `dir`: `Some(true)` strict, `Some(false)` default, `None` not said. Only this key
/// is read, so a config that is invalid elsewhere keeps the level it declares.
fn declared_strict(dir: &Path) -> Option<bool> {
    let root = atlas_config::find_root(dir)?;
    let text = std::fs::read_to_string(root.join("atlas.yaml")).ok()?;
    let config: serde_norway::Value = serde_norway::from_str(&text).ok()?;
    match config.get("agents")?.get("guard")?.as_str()? {
        "strict" => Some(true),
        "default" => Some(false),
        _ => None,
    }
}
