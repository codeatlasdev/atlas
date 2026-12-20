//! The per-task write sandbox (#1004): what a task of an isolated crewmate may write, enforced by the kernel.
//!
//! Tasks of one crewmate share one Linux user, one clone (concurrent tasks are `git worktree add` of it: one
//! `.git/config`, one `.git/hooks`) and one home. Without more, task B writes `core.fsmonitor=/tmp/x` into the
//! shared `.git/config` and task A's next `git status` runs `/tmp/x` as A: hostd's kernel-level binding of hook calls
//! to tasks (#951) then serves B's code as A. So a task's processes get a [Landlock](https://docs.kernel.org/userspace-api/landlock.html)
//! ruleset, applied by the spawn helper in `pre_exec` after `no_new_privs` and before `exec` (unprivileged, kernel 5.19+
//! for ABI 2; it is inherited by every descendant and cannot be lifted). It handles the **write** rights only (reads and
//! `exec` stay as the file modes say) and grants them to:
//!
//! - the task's own worktree (`<dir>/tasks/<task>`, with its caches in `.atlas-task/`) and its git directory
//!   (`<dir>/work/.git/worktrees/<task>`), which holds the store of the objects it makes: the clone's objects are its read-only
//!   alternate (`GIT_OBJECT_DIRECTORY`, [`object_env`]);
//! - the refs of its own branches (`refs/heads/atlas/<crewmate>/task-<task>`) and of its own remote-tracking namespace
//!   (`refs/remotes/atlas-task/<task>`: its `git fetch` and `git push` go there, [`remote_env`]), and their reflogs; never the refs
//!   hostd fetches (`refs/remotes/origin`) or the tags, which every task starts from;
//! - a private temporary directory (`<dir>/tmp/<task>`, `TMPDIR`), `/dev/null`, `/dev/zero`, `/dev/full`, `/dev/tty`,
//!   `/dev/ptmx` and `/dev/shm`, and the shared `/tmp` and `/var/tmp` (a task's own is `TMPDIR`);
//! - the crewmate's `memory.md`, codex's home and the server's heavy queue;
//! - atlas's own state in the crewmate's home ([`HOME_DIRS`]; its task cache is the task's own, `ATLAS_CACHE_DIR`);
//! - the caches of the toolchains and the home of each engine are the task's own, below its worktree ([`cache_env`],
//!   [`engine_env`]): claude's and omp's state is code their agents run (a shell snapshot, a daemon, a memory injected into
//!   the prompt), so a task never writes what another task's engine reads.
//!
//! Everything else is read-only for the task: a sibling's tree, git directory and branch, the objects of the clone, the clone
//! itself (its `config`, `hooks/`, `info/`, `HEAD`), every other file of the home (`.bashrc`, `.profile`, `.gitconfig`, `.ssh`,
//! `.npmrc`, `.cargo/config.toml`, `.config/git/config`...) and what omp and claude load as configuration. A ptrace of a
//! sibling is refused too: Landlock only lets a domain trace its own descendants.
//!
//! Which tasks: the helper reads it from the working directory the request names, `<dir>/tasks/<task>/...`, which is
//! where hostd runs a task that has a worktree of its own (a crewmate with `concurrency` above 1 on a Git project) and
//! its gate. A task in the crewmate's own tree (`<dir>/work`, the clone itself) is not confined; hostd's worker never runs
//! one beside another task (`runner::tree::uses_main_tree`).
//!
//! Without Landlock (a kernel older than 5.19, or one built or booted without it) a task runs unconfined and the helper
//! does not advertise [`super::protocol::CAP_WRITE_SANDBOX`]: `atlas crew status --json` says `write_sandbox.available` is
//! false. When it is available and building the ruleset fails, the spawn fails: a task is never started half confined.

use std::io;
use std::path::PathBuf;

use super::exec::Ids;

/// The oldest Landlock ABI the sandbox accepts: ABI 2 (Linux 5.19) added `REFER`, without which no file can be
/// moved or linked between directories (git's `objects/tmp_obj_*` to `objects/ab/...` is one).
pub const MIN_ABI: u32 = 2;

/// Directories of the crewmate's home a task may write, `/`-separated below it: atlas's own state (ports, proxy, heavy queue). Not the
/// task cache (`~/.atlas/cache`): `atlas run --cache` restores files from it into the tree it runs in, so a task has one of its own
/// ([`cache_env`], `ATLAS_CACHE_DIR`).
/// Made when missing. Not here, so read-only: every other file or directory of the home, the toolchains' caches included
/// (`.cargo/registry`, `.cache`, `.npm`, `.bun/install`, `go/pkg`, `.local/share`): code another task builds from, so a task
/// has caches of its own ([`cache_env`]).
pub const HOME_DIRS: [&str; 3] = [".atlas/ports", ".atlas/proxy", ".atlas/heavy"];

/// What of the crewmate's sign-in is copied into a task's own engine home ([`engine_env`]), as `(file below the crewmate's
/// directory, directory below the task's `.atlas-task`, name there, most bytes)`: claude's sign-in and state file, omp's
/// database (where its credentials are) and the settings files that say which models and providers it uses. The home's own copy
/// stays read-only for every task; a task writes its own.
const SEEDS: [(&str, &str, &str, u64); 6] = [
    (
        "home/.claude/.credentials.json",
        "claude",
        ".credentials.json",
        1 << 20,
    ),
    ("home/.claude.json", "claude", ".claude.json", 4 << 20),
    (
        "home/.omp/agent/agent.db",
        "omp/agent",
        "agent.db",
        64 << 20,
    ),
    (
        "home/.omp/agent/config.yml",
        "omp/agent",
        "config.yml",
        1 << 20,
    ),
    (
        "home/.omp/agent/models.yml",
        "omp/agent",
        "models.yml",
        1 << 20,
    ),
    (
        "home/.omp/agent/models.json",
        "omp/agent",
        "models.json",
        1 << 20,
    ),
];

/// Where git of task `task` keeps the objects it makes, and where it reads the clone's: `GIT_OBJECT_DIRECTORY` is the task's
/// own store and the clone's objects its alternate, which the task cannot write. An object a task rewrote in the clone would
/// be checked out by the next worktree without a hash check (git does not hash a blob again); in its own store it reaches
/// nobody but the task. The set the helper gives every git of a task, its agent's and hostd's.
pub fn object_env(dir: &str, task: &str) -> [(&'static str, String); 2] {
    [
        (
            "GIT_OBJECT_DIRECTORY",
            format!("{dir}/work/.git/worktrees/{task}/atlas-repo.git/objects"),
        ),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            format!("{dir}/work/.git/objects"),
        ),
    ]
}

use crate::crew::project::TASK_REMOTES;

/// What makes `origin` of a spawned process update the right remote-tracking refs, as `GIT_CONFIG_*` variables (they are added to
/// the repository's configuration, which holds no fetch refspec for `origin`: [`crate::crew::project::seal_clone`]): the refs hostd
/// fetches, `refs/remotes/origin/*`, for a process outside the sandbox; for a task `task`, its own namespace
/// (`refs/remotes/atlas-task/<task>/*`) and no tags, because it may write neither the shared remote-tracking refs nor `refs/tags`.
pub fn remote_env(task: Option<&str>) -> Vec<(&'static str, String)> {
    let mut v = vec![("GIT_CONFIG_KEY_0", "remote.origin.fetch".to_string())];
    match task {
        Some(t) => {
            v.push((
                "GIT_CONFIG_VALUE_0",
                format!("+refs/heads/*:refs/remotes/{TASK_REMOTES}/{t}/*"),
            ));
            v.push(("GIT_CONFIG_KEY_1", "remote.origin.tagopt".to_string()));
            v.push(("GIT_CONFIG_VALUE_1", "--no-tags".to_string()));
            v.push(("GIT_CONFIG_COUNT", "2".to_string()));
        }
        None => {
            v.push((
                "GIT_CONFIG_VALUE_0",
                "+refs/heads/*:refs/remotes/origin/*".to_string(),
            ));
            v.push(("GIT_CONFIG_COUNT", "1".to_string()));
        }
    }
    v
}

/// The caches and tool state of one task, below `root` ([`Sandbox::cache`]), as the variables the tools read: a
/// task builds from the packages it fetched itself, never from ones another task could have changed. Set by the helper, after
/// the request's own variables.
pub fn cache_env(root: &str) -> Vec<(&'static str, String)> {
    let c = |p: &str| format!("{root}/{p}");
    vec![
        ("CARGO_HOME", c("cargo")),
        ("GOMODCACHE", c("go/mod")),
        ("GOCACHE", c("go/build")),
        ("GOPATH", c("go")),
        ("BUN_INSTALL", c("bun")),
        ("BUN_INSTALL_CACHE_DIR", c("bun/install/cache")),
        ("npm_config_cache", c("npm")),
        ("COREPACK_HOME", c("corepack")),
        ("PLAYWRIGHT_BROWSERS_PATH", c("playwright")),
        // omp extracts its native library here and loads it: a directory of its own, never one every omp of the crewmate loads.
        ("PI_NATIVES_DIR", c("omp-natives")),
        // `atlas run --cache` restores what a hit names into the tree it runs in: a store another task could write would be a way to
        // plant files in this one (round 4, H2).
        ("ATLAS_CACHE_DIR", c("atlas-cache")),
        ("XDG_CACHE_HOME", c("xdg/cache")),
        ("XDG_DATA_HOME", c("xdg/data")),
        ("XDG_STATE_HOME", c("xdg/state")),
    ]
}

/// The engines' homes of one task, below `root` ([`Sandbox::cache`]), as the variables the engines read: claude's configuration
/// directory, omp's agent directory and its configuration root (`PI_CONFIG_DIR` is relative to `HOME`, which is
/// `<dir>/home`: omp joins the two), so nothing an engine keeps (sessions, shell snapshots, its daemon, memories, logs) is in
/// a place another task's engine reads. `rel` is `root` below `<dir>`. A turn on an engine account (`account`, #1266) has
/// a claude home of its own beside the default's, so a task that moves from one account to the next never finds the first
/// one's sign-in where the second's belongs.
pub fn engine_env(root: &str, rel: &str, account: Option<&str>) -> Vec<(&'static str, String)> {
    vec![
        (
            "CLAUDE_CONFIG_DIR",
            format!("{root}/{}", claude_home(account)),
        ),
        ("PI_CODING_AGENT_DIR", format!("{root}/omp/agent")),
        ("PI_CONFIG_DIR", format!("../{rel}/omp")),
    ]
}

/// The folder below a task's `.atlas-task` that is claude's configuration directory for `account`.
fn claude_home(account: Option<&str>) -> String {
    account.map_or_else(|| "claude".to_string(), |id| format!("claude-{id}"))
}

/// A ruleset for one task, ready to be applied in the child between `fork` and `exec`.
pub struct Sandbox {
    ruleset: std::os::fd::OwnedFd,
    /// The task's private temporary directory, `TMPDIR` of its processes.
    pub tmp: PathBuf,
    /// The task's own caches ([`cache_env`]): `<worktree>/.atlas-task`, which git ignores and which goes with the worktree when
    /// the task ends.
    pub cache: PathBuf,
    /// [`object_env`] and [`remote_env`] of the task.
    pub git: Vec<(&'static str, String)>,
    /// [`engine_env`] of the task.
    pub engines: Vec<(&'static str, String)>,
}

/// The Landlock ABI of this kernel when it is one the sandbox accepts ([`MIN_ABI`]), else `None`.
pub fn abi() -> Option<u32> {
    linux::abi().filter(|v| *v >= MIN_ABI)
}

/// The sandbox of the task whose working directory is `cwd` (`dir` is the crewmate's directory, `cm_root` the parent of
/// every crewmate's), or `None` when this spawn is no task's with a tree of its own, or the kernel has no Landlock.
/// Runs as the helper (root): every path is opened one component at a time without following a link, starting at `dir`,
/// which the crewmate cannot replace.
pub fn prepare(
    cm_root: &str,
    dir: &str,
    cwd: &str,
    ids: Ids,
    account: Option<&str>,
) -> io::Result<Option<Sandbox>> {
    let (Some(abi), Some(task)) = (abi(), super::validate::task_of_cwd(dir, cwd)) else {
        return Ok(None);
    };
    linux::prepare(abi, cm_root, dir, task, ids, account).map(Some)
}

impl Sandbox {
    /// The ruleset descriptor, for [`super::exec::Becoming::sandbox`].
    pub fn fd(&self) -> std::os::fd::RawFd {
        std::os::fd::AsRawFd::as_raw_fd(&self.ruleset)
    }
}

/// [`linux::ensure_store`]: the task's object store exists.
pub fn ensure_store(dir: &str, task: &str, ids: Ids) -> io::Result<()> {
    linux::ensure_store(dir, task, ids)
}

/// [`linux::seed_engine_homes`]: the task's engine homes exist and hold the crewmate's sign-in (the one of `account`'s
/// folder in the home when the turn is on an engine account).
pub fn seed_engine_homes(dir: &str, task: &str, ids: Ids, account: Option<&str>) -> io::Result<()> {
    linux::seed_engine_homes(dir, task, ids, account)
}

/// Before hostd's `update-ref -d refs/remotes/atlas-task/<task>/<ref>` or `branch -D atlas/<id>/task-<task>/<base>` (the end of a task):
/// the ref, and its reflog, are below directories the task owned and could make links of, and git deletes through a link what its
/// name leads to (a sibling's branch). The deletion is refused when any component is a link ([`linux::open_below`], never following
/// one). The task has no process left when it runs (`EndTask`), so nothing changes between this check and the deletion.
pub fn refuse_linked_ref(dir: &str, args: &[String], ids: Ids) -> io::Result<()> {
    let ref_name = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["update-ref", "--no-deref", "-d", r] if r.starts_with("refs/remotes/atlas-task/") => {
            r.to_string()
        }
        ["branch", "-D", b] if b.starts_with("atlas/") => format!("refs/heads/{b}"),
        _ => return Ok(()),
    };
    let checked = linux::refuse_linked(dir, &ref_name, ids);
    if checked.is_err() && ref_name.starts_with("refs/remotes/atlas-task/") {
        // What the task left there (a link, a symbolic ref) is removed itself, never followed: it would be counted by what reads the
        // namespace (a commit it names is no push) and is of no use to anyone. The deletion that was asked for is still refused.
        let _ = linux::unlink_entry(dir, &ref_name, ids);
    }
    checked
}

/// Apply the ruleset to the calling thread: `landlock_restrict_self`. Async-signal-safe (one syscall).
pub(super) fn restrict_self(fd: std::os::fd::RawFd) -> bool {
    // SAFETY: a plain syscall on a ruleset descriptor the parent made.
    unsafe { libc::syscall(libc::SYS_landlock_restrict_self, fd, 0u32) == 0 }
}

mod linux {
    use std::ffi::CString;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::path::PathBuf;

    use super::{HOME_DIRS, Ids, SEEDS, Sandbox, engine_env, object_env, remote_env};
    use crate::crew::project::TASK_REMOTES;

    const CREATE_RULESET_VERSION: u32 = 1;
    const RULE_PATH_BENEATH: libc::c_int = 1;

    const WRITE_FILE: u64 = 1 << 1;
    const REMOVE_DIR: u64 = 1 << 4;
    const REMOVE_FILE: u64 = 1 << 5;
    const MAKE_CHAR: u64 = 1 << 6;
    const MAKE_DIR: u64 = 1 << 7;
    const MAKE_REG: u64 = 1 << 8;
    const MAKE_SOCK: u64 = 1 << 9;
    const MAKE_FIFO: u64 = 1 << 10;
    const MAKE_BLOCK: u64 = 1 << 11;
    const MAKE_SYM: u64 = 1 << 12;
    const REFER: u64 = 1 << 13;
    const TRUNCATE: u64 = 1 << 14;

    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
    }

    #[repr(C, packed)]
    struct PathBeneath {
        allowed_access: u64,
        parent_fd: i32,
    }

    pub fn abi() -> Option<u32> {
        // SAFETY: the version query takes no attribute.
        let v = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                CREATE_RULESET_VERSION,
            )
        };
        u32::try_from(v).ok().filter(|v| *v > 0)
    }

    /// The write rights Landlock of `abi` knows: the ones a task is granted where it may write, and the ones it
    /// loses everywhere else.
    fn handled(abi: u32) -> u64 {
        let mut a = WRITE_FILE
            | REMOVE_DIR
            | REMOVE_FILE
            | MAKE_CHAR
            | MAKE_DIR
            | MAKE_REG
            | MAKE_SOCK
            | MAKE_FIFO
            | MAKE_BLOCK
            | MAKE_SYM
            | REFER;
        if abi >= 3 {
            a |= TRUNCATE;
        }
        a
    }

    fn own(fd: libc::c_int) -> io::Result<OwnedFd> {
        // SAFETY: `fd` is a fresh descriptor from open/openat that nothing else owns.
        (fd >= 0)
            .then(|| unsafe { OwnedFd::from_raw_fd(fd) })
            .ok_or_else(io::Error::last_os_error)
    }

    fn c(s: &str) -> io::Result<CString> {
        CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in a path"))
    }

    /// What to do with an entry that is not there.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum If {
        /// Make it (a directory, or an empty file), owned by the crewmate.
        Missing,
        /// Not an error: no rule for it.
        Skip,
        /// The sandbox cannot be made without it.
        Fail,
    }

    /// `rel` below `base`, one component at a time with `O_NOFOLLOW`: a link anywhere is `ELOOP` or `ENOTDIR`, never
    /// followed. `file`: the last component is a regular file, else a directory. `Ok(None)`: it is missing and `missing`
    /// says to skip it.
    fn open_below(
        base: RawFd,
        rel: &str,
        file: bool,
        missing: If,
        ids: Ids,
    ) -> io::Result<Option<OwnedFd>> {
        let parts: Vec<&str> = rel.split('/').collect();
        let mut dir: Option<OwnedFd> = None;
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let at = dir.as_ref().map_or(base, AsRawFd::as_raw_fd);
            let name = c(part)?;
            let is_file = last && file;
            let flags = libc::O_PATH
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | if is_file { 0 } else { libc::O_DIRECTORY };
            // SAFETY: `at` is open, `name` is NUL-terminated.
            let mut fd = unsafe { libc::openat(at, name.as_ptr(), flags) };
            if fd < 0
                && io::Error::last_os_error().kind() == io::ErrorKind::NotFound
                && missing == If::Missing
            {
                make(at, &name, is_file, ids)?;
                // SAFETY: as above.
                fd = unsafe { libc::openat(at, name.as_ptr(), flags) };
            }
            if fd < 0 {
                let e = io::Error::last_os_error();
                return if e.kind() == io::ErrorKind::NotFound && missing == If::Skip {
                    Ok(None)
                } else {
                    Err(io::Error::new(e.kind(), format!("{rel}: {e}")))
                };
            }
            let fd = own(fd)?;
            if is_file {
                // SAFETY: `st` is written by fstat; `fd` is open.
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0
                    || st.st_mode & libc::S_IFMT != libc::S_IFREG
                {
                    return Err(io::Error::other(format!("{rel}: not a regular file")));
                }
                // A rule sits on the inode, not the name: a name the crewmate hard-linked to `.git/config` would make every task's
                // write to it a write to the clone's config. One name only.
                if st.st_nlink != 1 {
                    return Err(io::Error::other(format!(
                        "{rel}: has {} names (a hard link)",
                        st.st_nlink
                    )));
                }
            }
            dir = Some(fd);
        }
        Ok(dir)
    }

    /// Make `name` below `at` for the crewmate: `0700` directory, or empty `0600` file.
    fn make(at: RawFd, name: &CString, file: bool, ids: Ids) -> io::Result<()> {
        // SAFETY: `at` is open, `name` is NUL-terminated. What was made is opened by `O_NOFOLLOW` and handed over by the
        // descriptor, so a link another process swaps in for the name between the two calls is never chowned.
        unsafe {
            let made = if file {
                libc::openat(
                    at,
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600 as libc::c_uint,
                )
            } else if libc::mkdirat(at, name.as_ptr(), 0o700) == 0 {
                libc::openat(
                    at,
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            } else {
                -1
            };
            if made < 0 {
                let e = io::Error::last_os_error();
                // A name that is there already (a directory is `mkdirat`'s EEXIST, a file `openat`'s) is the normal case.
                return if e.kind() == io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                };
            }
            let chown = (atlas_core::sys::euid() == 0 && libc::fchown(made, ids.uid, ids.gid) != 0)
                .then(io::Error::last_os_error);
            libc::close(made);
            if let Some(e) = chown {
                return Err(e);
            }
        }
        Ok(())
    }

    fn allow(ruleset: &OwnedFd, fd: &OwnedFd, rights: u64, file: bool) -> io::Result<()> {
        // A file only takes the rights that mean something for a file.
        let rights = if file {
            rights & (WRITE_FILE | TRUNCATE)
        } else {
            rights
        };
        let attr = PathBeneath {
            allowed_access: rights,
            parent_fd: fd.as_raw_fd(),
        };
        // SAFETY: `attr` is a live `landlock_path_beneath_attr`.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                ruleset.as_raw_fd(),
                RULE_PATH_BENEATH,
                &raw const attr,
                0u32,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// A file `name` below the directory `dir` with `body`, owned by the crewmate, unless it is already there.
    fn put_new(dir: &OwnedFd, name: &str, body: &[u8], ids: Ids) -> io::Result<()> {
        let name = c(name)?;
        // SAFETY: `dir` is open, `name` is NUL-terminated; `O_EXCL | O_NOFOLLOW` never writes through a link.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            return match io::Error::last_os_error().kind() {
                io::ErrorKind::AlreadyExists => Ok(()),
                _ => Err(io::Error::last_os_error()),
            };
        }
        let mut f = std::fs::File::from(own(fd)?);
        io::Write::write_all(&mut f, body)?;
        if atlas_core::sys::euid() == 0
            // SAFETY: `f` is open.
            && unsafe { libc::fchown(f.as_raw_fd(), ids.uid, ids.gid) } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `rel` below `base` as a directory for the crewmate that holds a `.gitignore` of `*`, made when missing: it ignores
    /// everything in it, itself included.
    fn ignored_dir(base: RawFd, rel: &str, ids: Ids) -> io::Result<()> {
        match open_below(base, rel, false, If::Missing, ids)? {
            Some(dir) => put_new(&dir, ".gitignore", b"*\n", ids),
            None => Ok(()),
        }
    }

    /// The task's engine homes ([`engine_env`]) below its `.atlas-task`, made when missing, and the crewmate's sign-in in them
    /// ([`SEEDS`]): a file is copied when the task's copy is missing or older than the crewmate's own (an owner who signed in
    /// again), never through a link (every step is relative to a descriptor opened without following one) and never when the
    /// source is a hard link or larger than its limit. A failure is logged: the task starts, its engine is not signed in.
    pub fn seed_engine_homes(
        dir: &str,
        task: &str,
        ids: Ids,
        account: Option<&str>,
    ) -> io::Result<()> {
        let root = own(
            // SAFETY: a NUL-terminated path of the crewmate's directory (root's: nobody can replace it).
            unsafe {
                libc::open(
                    c(dir)?.as_ptr(),
                    libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            },
        )?;
        let base = root.as_raw_fd();
        let home = format!("tasks/{task}/.atlas-task");
        let claude = super::claude_home(account);
        for d in [claude.as_str(), "omp/agent"] {
            open_below(base, &format!("{home}/{d}"), false, If::Missing, ids)?;
        }
        // An engine account's sign-in is below the crewmate's home (`engine_accounts`): its claude seeds come from there.
        let seeds = SEEDS.iter().map(|&(from, to, name, max)| match account {
            Some(id) if to == "claude" => (
                format!("home/.atlas-accounts/{id}/claude/{name}"),
                claude.clone(),
                name,
                max,
            ),
            _ => (from.to_string(), to.to_string(), name, max),
        });
        for (from, to, name, max) in seeds {
            if let Err(e) = seed_file(base, &from, &format!("{home}/{to}"), name, max, ids) {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew-spawn: write sandbox: {from} is not copied into the task's {to}: {e}"
                );
            }
        }
        Ok(())
    }

    /// `from` (below `base`) copied to `to/name` for the crewmate, when it is there, small enough and newer than the copy.
    fn seed_file(
        base: RawFd,
        from: &str,
        to: &str,
        name: &str,
        max: u64,
        ids: Ids,
    ) -> io::Result<()> {
        let Some(src) = open_below(base, from, true, If::Skip, ids)? else {
            return Ok(());
        };
        let Some(dest) = open_below(base, to, false, If::Fail, ids)? else {
            return Ok(());
        };
        // SAFETY: `st` is written by fstat on an open descriptor.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(src.as_raw_fd(), &mut st) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if st.st_size < 0 || st.st_size as u64 > max {
            return Err(io::Error::other(format!("larger than {max} bytes")));
        }
        let leaf = c(name)?;
        // SAFETY: as above; the name is NUL-terminated and never followed if it is a link.
        let mut have: libc::stat = unsafe { std::mem::zeroed() };
        let there = unsafe {
            libc::fstatat(
                dest.as_raw_fd(),
                leaf.as_ptr(),
                &mut have,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } == 0;
        if there
            && have.st_mode & libc::S_IFMT == libc::S_IFREG
            && (have.st_mtime, have.st_mtime_nsec) >= (st.st_mtime, st.st_mtime_nsec)
        {
            return Ok(());
        }
        // `/proc/self/fd` reopens the very inode the `O_PATH` descriptor holds.
        let bytes = std::fs::read(format!("/proc/self/fd/{}", src.as_raw_fd()))?;
        // The copy is written beside its name and renamed over it: whatever the task put at the name (a link, a directory
        // entry) is replaced, never written through.
        let tmp = c(&format!(".{name}.seed"))?;
        // SAFETY: `dest` is open, the names are NUL-terminated; `O_EXCL | O_NOFOLLOW` never writes through a link.
        let fd = unsafe {
            libc::unlinkat(dest.as_raw_fd(), tmp.as_ptr(), 0);
            libc::openat(
                dest.as_raw_fd(),
                tmp.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        let mut f = std::fs::File::from(own(fd)?);
        io::Write::write_all(&mut f, &bytes)?;
        // SAFETY: `f` is open.
        if atlas_core::sys::euid() == 0
            && unsafe { libc::fchown(f.as_raw_fd(), ids.uid, ids.gid) } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both directory descriptors are open and the names NUL-terminated.
        if unsafe {
            libc::renameat(
                dest.as_raw_fd(),
                tmp.as_ptr(),
                dest.as_raw_fd(),
                leaf.as_ptr(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The object store of task `task` (see [`object_env`]): a bare repository's skeleton below the task's own git directory,
    /// where git takes `git worktree remove` with it, and where hostd can `fetch` what the task made into the clone at the
    /// end (the one way an object enters the clone: git hashes what it receives).
    pub fn ensure_store(dir: &str, task: &str, ids: Ids) -> io::Result<()> {
        let root = own(
            // SAFETY: a NUL-terminated path of the crewmate's directory (root's: nobody can replace it).
            unsafe {
                libc::open(
                    c(dir)?.as_ptr(),
                    libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            },
        )?;
        let store = format!("work/.git/worktrees/{task}/atlas-repo.git");
        for sub in ["objects", "refs"] {
            open_below(
                root.as_raw_fd(),
                &format!("{store}/{sub}"),
                false,
                If::Missing,
                ids,
            )?;
        }
        // The clone's objects are the store's alternate, for the `upload-pack` that serves the fetch at the end of the task.
        if let Some(d) = open_below(
            root.as_raw_fd(),
            &format!("{store}/objects/info"),
            false,
            If::Missing,
            ids,
        )? {
            put_new(
                &d,
                "alternates",
                format!("{dir}/work/.git/objects\n").as_bytes(),
                ids,
            )?;
        }
        if let Some(d) = open_below(root.as_raw_fd(), &store, false, If::Fail, ids)? {
            put_new(&d, "HEAD", b"ref: refs/heads/atlas\n", ids)?;
            put_new(
                &d,
                "config",
                b"[core]\n\trepositoryformatversion = 0\n\tbare = true\n",
                ids,
            )?;
        }
        Ok(())
    }

    /// Whether the directory `dir` holds, at any depth, a regular file with more than one name, or more entries than are worth
    /// looking at: a rule sits on the inode, so a name of a protected file (the clone's `.git/config`) that an unconfined task made in a
    /// directory granted to every task would let each of them write it (#1004, N5). Links are never followed.
    fn holds_linked_file(dir: &OwnedFd) -> bool {
        const MOST_ENTRIES: usize = 20_000;
        fn scan(dir: RawFd, left: &mut usize, depth: u32) -> bool {
            let Ok(entries) = std::fs::read_dir(format!("/proc/self/fd/{dir}")) else {
                return true;
            };
            for e in entries.flatten() {
                if *left == 0 {
                    return true;
                }
                *left -= 1;
                let Ok(name) = c(&e.file_name().to_string_lossy()) else {
                    return true;
                };
                // SAFETY: `st` is written by fstatat; `dir` is open and `name` NUL-terminated.
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe { libc::fstatat(dir, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }
                    != 0
                {
                    return true;
                }
                match st.st_mode & libc::S_IFMT {
                    libc::S_IFREG if st.st_nlink > 1 => return true,
                    libc::S_IFDIR => {
                        // SAFETY: as above.
                        let fd = unsafe {
                            libc::openat(
                                dir,
                                name.as_ptr(),
                                libc::O_PATH
                                    | libc::O_DIRECTORY
                                    | libc::O_NOFOLLOW
                                    | libc::O_CLOEXEC,
                            )
                        };
                        let Ok(sub) = own(fd) else {
                            return true;
                        };
                        if depth == 0 || scan(sub.as_raw_fd(), left, depth - 1) {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            false
        }
        scan(dir.as_raw_fd(), &mut MOST_ENTRIES.clone(), 8)
    }

    /// `work/.git/<ref_name>` and `work/.git/logs/<ref_name>` have no link in any component, and are regular files when they are there.
    pub fn refuse_linked(dir: &str, ref_name: &str, ids: Ids) -> io::Result<()> {
        let root = own(
            // SAFETY: a NUL-terminated path of the crewmate's directory (root's: nobody can replace it).
            unsafe {
                libc::open(
                    c(dir)?.as_ptr(),
                    libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            },
        )?;
        for rel in [
            format!("work/.git/{ref_name}"),
            format!("work/.git/logs/{ref_name}"),
        ] {
            let fd = open_below(root.as_raw_fd(), &rel, true, If::Skip, ids).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("a link or an odd file in the path of {ref_name} ({e})"),
                )
            })?;
            // The ref itself holds an object id. A symbolic ref (`ref: refs/heads/..`, `ref: HEAD`) names another ref, and a
            // deletion that follows it deletes that one: the task could aim it at a sibling's branch.
            if rel.starts_with("work/.git/refs/")
                && let Some(fd) = fd
            {
                let text = std::fs::read(format!("/proc/self/fd/{}", fd.as_raw_fd()))?;
                let id = text.strip_suffix(b"\n").unwrap_or(&text);
                if !(matches!(id.len(), 40 | 64) && id.iter().all(u8::is_ascii_hexdigit)) {
                    return Err(io::Error::other(format!(
                        "{ref_name} is not a plain ref (a symbolic ref or odd content)"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Remove what the task left in its remote-tracking namespace on the way to `ref_name` (`refs/remotes/atlas-task/<task>/..`):
    /// from the namespace's root down, the first component that is not a directory (a link, a file, a symbolic ref) is unlinked, itself
    /// (`unlinkat`, never followed), and so is the last one when it is not a directory. Each directory is opened without following a
    /// link. Best effort, and only below `refs/remotes/atlas-task`, which hostd made.
    pub fn unlink_entry(dir: &str, ref_name: &str, ids: Ids) -> io::Result<()> {
        let root = own(
            // SAFETY: a NUL-terminated path of the crewmate's directory (root's: nobody can replace it).
            unsafe {
                libc::open(
                    c(dir)?.as_ptr(),
                    libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            },
        )?;
        let Some(below) = ref_name.strip_prefix("refs/remotes/atlas-task/") else {
            return Ok(());
        };
        let Some(mut at) = open_below(
            root.as_raw_fd(),
            "work/.git/refs/remotes/atlas-task",
            false,
            If::Skip,
            ids,
        )?
        else {
            return Ok(());
        };
        let parts: Vec<&str> = below.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let name = c(part)?;
            // SAFETY: `at` is an open directory, `name` is NUL-terminated; `O_NOFOLLOW` never follows a link.
            let next = unsafe {
                libc::openat(
                    at.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if next >= 0 && i + 1 < parts.len() {
                at = own(next)?;
                continue;
            }
            if next >= 0 {
                // A directory at the end: nothing of the kind this removes.
                drop(own(next)?);
                return Ok(());
            }
            let absent = io::Error::last_os_error().kind() == io::ErrorKind::NotFound;
            // SAFETY: as above; no `AT_REMOVEDIR`.
            if !absent && unsafe { libc::unlinkat(at.as_raw_fd(), name.as_ptr(), 0) } != 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        Ok(())
    }

    /// The names under `refs/heads/atlas/` (a crewmate's id each): the branches hostd makes for a task are
    /// `atlas/<crewmate>/task-<task>/<base>`.
    fn crewmate_ids(base: RawFd, ids: Ids) -> Vec<String> {
        let Ok(Some(dir)) = open_below(base, "work/.git/refs/heads/atlas", false, If::Skip, ids)
        else {
            return vec![];
        };
        std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))
            .map(|d| {
                d.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| crate::crew::pane::is_plain_name(n))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn prepare(
        abi: u32,
        cm_root: &str,
        dir: &str,
        task: &str,
        ids: Ids,
        account: Option<&str>,
    ) -> io::Result<Sandbox> {
        let rights = handled(abi);
        let attr = RulesetAttr {
            handled_access_fs: rights,
        };
        // SAFETY: `attr` is a live `landlock_ruleset_attr` of the size passed.
        let ruleset = own(unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &raw const attr,
                size_of::<RulesetAttr>(),
                0u32,
            )
        } as libc::c_int)?;
        let step = |what: &str, e: io::Error| {
            io::Error::new(e.kind(), format!("write sandbox: {what}: {e}"))
        };
        let root = own(
            // SAFETY: a NUL-terminated path of the crewmate's directory (root's: nobody can replace it).
            unsafe {
                libc::open(
                    c(dir)?.as_ptr(),
                    libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            },
        )
        .map_err(|e| step(dir, e))?;
        let base = root.as_raw_fd();
        // `(path below the crewmate's directory, file, when it is missing)`
        let mut below: Vec<(String, bool, If)> = vec![
            (format!("tasks/{task}"), false, If::Fail),
            (format!("work/.git/worktrees/{task}"), false, If::Fail),
            // What its own fetch and push update: a remote-tracking namespace of its own ([`remote_env`]). Not `refs/remotes/origin`, which
            // hostd fetches and every task starts from, not `refs/tags`, not `refs/heads` but for the task's own branches below.
            (
                format!("work/.git/refs/remotes/{TASK_REMOTES}/{task}"),
                false,
                If::Missing,
            ),
            (
                format!("work/.git/logs/refs/remotes/{TASK_REMOTES}/{task}"),
                false,
                If::Missing,
            ),
            (format!("tmp/{task}"), false, If::Missing),
            ("memory.md".into(), true, If::Skip),
            ("crew-runtime/codex-home".into(), false, If::Skip),
        ];
        // Its own branches: `refs/heads/atlas/<crewmate>/task-<task>` (made by hostd's checkout) and their reflogs.
        let branch = format!(
            "task-{}",
            task.chars()
                .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '-'
                })
                .collect::<String>()
        );
        for id in crewmate_ids(base, ids) {
            below.push((
                format!("work/.git/refs/heads/atlas/{id}/{branch}"),
                false,
                If::Skip,
            ));
            below.push((
                format!("work/.git/logs/refs/heads/atlas/{id}/{branch}"),
                false,
                If::Missing,
            ));
        }
        below.extend(
            HOME_DIRS
                .iter()
                .map(|d| (format!("home/{d}"), false, If::Missing)),
        );
        for (rel, file, when) in &below {
            let fd = open_below(base, rel, *file, *when, ids);
            match fd {
                // What the crewmate keeps in its home for everything (not what is made for this task alone) is checked: a name of a
                // protected file in it is a way into that file for every task.
                Ok(Some(fd)) if !*file && rel.starts_with("home/") && holds_linked_file(&fd) => {
                    // i18n-ignore: log
                    eprintln!(
                        "atlas crew-spawn: write sandbox: {rel} is left read-only: it holds a file with more than one name"
                    );
                }
                Ok(Some(fd)) => {
                    allow(&ruleset, &fd, rights, *file).map_err(|e| step(rel, e))?;
                }
                Ok(None) => {}
                // What a tool's own directory may be is the crewmate's business (a link it made, a file in the way):
                // that tool's writes fail; the task still starts. Only what git and the tree need is required.
                Err(e) if *when != If::Fail => {
                    // i18n-ignore: log
                    eprintln!("atlas crew-spawn: write sandbox: {rel} is left read-only: {e}");
                }
                Err(e) => return Err(step(rel, e)),
            }
        }
        // The system's places, root's: followed as they are. The device nodes a program needs to write (not `/dev` whole: another
        // task's pty, `/dev/pts/N`, is the same uid's and takes a write that hostd reads as the agent's terminal output), `/tmp`
        // and `/var/tmp`, the shared memory directory, and the server's heavy queue; never one that holds the crewmate's directory
        // (a server whose crewmates live under `/tmp` would hand out the whole of it). `/tmp` is shared by every task of the
        // crewmate (the helper's unit refuses the mount calls a per-task one needs): a task has its own `TMPDIR`, and tools
        // should use it.
        let nodes = [
            "/dev/null",
            "/dev/zero",
            "/dev/full",
            "/dev/tty",
            "/dev/ptmx",
        ]
        .map(|n| (n.to_string(), true));
        let dirs = [
            "/tmp".to_string(),
            "/var/tmp".to_string(),
            "/dev/shm".to_string(),
            format!("{cm_root}/heavy"),
        ]
        .map(|d| (d, false));
        for (abs, file) in nodes
            .into_iter()
            .chain(dirs)
            .filter(|(abs, _)| !std::path::Path::new(dir).starts_with(abs))
        {
            let flags = libc::O_PATH | libc::O_CLOEXEC | if file { 0 } else { libc::O_DIRECTORY };
            // SAFETY: a NUL-terminated path.
            let fd = unsafe { libc::open(c(&abs)?.as_ptr(), flags) };
            if fd >= 0 {
                allow(&ruleset, &own(fd)?, rights, file).map_err(|e| step(&abs, e))?;
            }
        }
        ensure_store(dir, task, ids).map_err(|e| step("the task's object store", e))?;
        // The task's caches live in its worktree, where `git worktree remove` takes them with the tree at the end of the task
        // (a Rust project's registry is about 1 GB unpacked). The directory ignores itself, so a leftover never commits it.
        let cache = format!("{dir}/tasks/{task}/.atlas-task");
        if let Err(e) = ignored_dir(base, &format!("tasks/{task}/.atlas-task"), ids) {
            // i18n-ignore: log
            eprintln!("atlas crew-spawn: write sandbox: {cache}: {e}");
        }
        Ok(Sandbox {
            ruleset,
            tmp: PathBuf::from(format!("{dir}/tmp/{task}")),
            cache: PathBuf::from(cache),
            git: object_env(dir, task)
                .into_iter()
                .chain(remote_env(Some(task)))
                .collect(),
            engines: engine_env(
                &format!("{dir}/tasks/{task}/.atlas-task"),
                &format!("tasks/{task}/.atlas-task"),
                account,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::path::Path;
    use std::process::Command;

    use super::super::protocol::{Mode, SpawnReq};
    use super::super::testing::{Rig, USER, rig as new_rig, tool};

    fn git(dir: &Path, args: &[&str]) {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    /// A crewmate's clone with two tasks' worktrees, `tasks/a` and `tasks/b`, made the way hostd makes them
    /// (`git worktree add --detach` in the crewmate's own clone).
    fn two_tasks() -> Rig {
        let r = new_rig();
        let work = r.work();
        git(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        git(&work, &["add", "a.txt"]);
        git(&work, &["commit", "-q", "-m", "one"]);
        for t in ["a", "b"] {
            let tree = r.cm.join("tasks").join(t);
            git(
                &work,
                &["worktree", "add", "-q", "--detach", tree.to_str().unwrap()],
            );
        }
        // The branches hostd makes for the tasks (`atlas/<crewmate>/task-<task>/<base>`).
        for t in ["a", "b"] {
            git(&work, &["branch", &format!("atlas/cm/task-{t}/main")]);
        }
        // The fake engine: a shell that runs what the request's `FAKE` says.
        r.engine("claude", "eval \"$FAKE\"");
        r
    }

    /// Run `script` as an agent whose working directory is `cwd`, and everything it printed.
    fn run(r: &Rig, cwd: &Path, script: &str) -> String {
        run_env(r, cwd, script, &[])
    }

    /// [`run`] with more variables in the request (what hostd sets for a turn on an engine account).
    fn run_env(r: &Rig, cwd: &Path, script: &str, more: &[(&str, String)]) -> String {
        let git_path = tool("git").expect("git is installed");
        // The engine's `PATH` is the rig's engine directory alone: what a script runs besides builtins is named by path.
        let mkdir = tool("mkdir").expect("mkdir is installed");
        let req = SpawnReq {
            user: USER.into(),
            argv: vec!["claude".into()],
            env: [
                ("FAKE".to_string(), script.to_string()),
                ("GIT".to_string(), git_path),
                ("MKDIR".to_string(), mkdir),
                (
                    "CHMOD".to_string(),
                    tool("chmod").expect("chmod is installed"),
                ),
                ("MV".to_string(), tool("mv").expect("mv is installed")),
                ("CAT".to_string(), tool("cat").expect("cat is installed")),
                ("W".to_string(), r.work().to_string_lossy().into_owned()),
                (
                    "T".to_string(),
                    r.cm.join("tasks").to_string_lossy().into_owned(),
                ),
                ("GIT_AUTHOR_NAME".to_string(), "t".to_string()),
                ("GIT_AUTHOR_EMAIL".to_string(), "t@t".to_string()),
                ("GIT_COMMITTER_NAME".to_string(), "t".to_string()),
                ("GIT_COMMITTER_EMAIL".to_string(), "t@t".to_string()),
            ]
            .into_iter()
            .chain(more.iter().map(|(k, v)| (k.to_string(), v.clone())))
            .collect(),
            cwd: cwd.to_string_lossy().into_owned(),
            mode: Mode::Pipe,
            cols: 80,
            rows: 24,
            task: None,
        };
        let (sp, fd) = r.client.spawn(&req).unwrap();
        let mut out = String::new();
        std::fs::File::from(fd).read_to_string(&mut out).ok();
        r.client.wait_exit(sp.session);
        out
    }

    /// `try <label> <command>`: prints `wrote:<label>` when the command succeeded, `refused:<label>` when it did not.
    const TRY: &str = "try() { if ( eval \"$2\" ) 2>/dev/null; then echo \"wrote:$1\"; else echo \"refused:$1\"; fi; }\n";

    // #1004: a task of an isolated crewmate that has a worktree of its own writes that worktree, its own git directory,
    // the repository's objects and refs, and what a tool needs of the home; never what another task of the crewmate
    // reads or runs: a sibling's tree and git directory, the clone's shared `config` and `hooks`, the shell rc files.
    #[test]
    fn a_task_writes_its_own_tree_and_not_what_a_sibling_runs() {
        let r = two_tasks();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try own-tree 'echo x > \"$T/b/mine\"'\n\
                 try commit '\"$GIT\" -C \"$T/b\" add mine && \"$GIT\" -C \"$T/b\" commit -qm m'\n\
                 try own-branch '\"$GIT\" -C \"$T/b\" switch -q -c atlas/cm/task-b/feature'\n\
                 try tmp 'echo x > \"$TMPDIR/t\"'\n\
                 try cache '\"$MKDIR\" -p \"$XDG_CACHE_HOME/x\" && echo x > \"$XDG_CACHE_HOME/x/y\"'\n\
                 try shared-config 'echo x >> \"$W/.git/config\"'\n\
                 try git-config '\"$GIT\" -C \"$T/b\" config core.fsmonitor /tmp/evil'\n\
                 try shared-hook '\"$MKDIR\" -p \"$W/.git/hooks\" && echo x > \"$W/.git/hooks/pre-commit\"'\n\
                 try rc-file 'echo x >> \"$HOME/.bashrc\"'\n\
                 try gitconfig 'echo x >> \"$HOME/.gitconfig\"'\n\
                 try cargo-config '\"$MKDIR\" -p \"$HOME/.cargo\" && echo x > \"$HOME/.cargo/config.toml\"'\n\
                 try sibling-tree 'echo x > \"$T/a/planted\"'\n\
                 try sibling-gitdir 'echo x > \"$W/.git/worktrees/a/config.worktree\"'\n\
                 try clone-tree 'echo x > \"$W/planted\"'\n\
                 try new-task-tree '\"$MKDIR\" \"$T/c\"'"
            ),
        );
        for (label, wrote) in [
            ("own-tree", true),
            ("commit", true),
            ("own-branch", true),
            ("tmp", true),
            ("cache", true),
            ("shared-config", false),
            ("git-config", false),
            ("shared-hook", false),
            ("rc-file", false),
            ("gitconfig", false),
            ("cargo-config", false),
            ("sibling-tree", false),
            ("sibling-gitdir", false),
            ("clone-tree", false),
            ("new-task-tree", false),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                out.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{out}"
            );
        }
    }

    // The attack of the issue end to end: task `b` plants `core.fsmonitor` where task `a`'s next `git status` reads
    // it. Refused by the kernel, and `a` runs no code of `b`'s.
    #[test]
    fn a_sibling_cannot_make_another_tasks_git_run_its_command() {
        let r = two_tasks();
        let marker = r.cm.join("ran");
        let evil = r.cm.join("evil.sh");
        std::fs::write(
            &evil,
            format!("#!/bin/sh\necho ran >> {}\nexit 1\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&evil, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let planted = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}try plant '\"$GIT\" -C \"$T/b\" config core.fsmonitor {evil}'\n\
                 try plant-file 'echo \"[core]\\n\\tfsmonitor = {evil}\" >> \"$W/.git/config\"'\n\
                 try still-works 'echo x > \"$T/b/f\" && \"$GIT\" -C \"$T/b\" add f && \"$GIT\" -C \"$T/b\" commit -qm f'",
                evil = evil.display()
            ),
        );
        assert!(planted.contains("refused:plant\n"), "{planted}");
        assert!(planted.contains("refused:plant-file\n"), "{planted}");
        assert!(planted.contains("wrote:still-works\n"), "{planted}");
        let status = run(
            &r,
            &r.cm.join("tasks/a"),
            "\"$GIT\" -C \"$T/a\" status >/dev/null 2>&1; echo done",
        );
        assert!(status.contains("done"), "{status}");
        assert!(
            !marker.exists(),
            "task a's git ran the command task b planted: {}",
            std::fs::read_to_string(&marker).unwrap_or_default()
        );
    }

    // #1004 (review of #1161, finding 3): the toolchains' caches were writable by every task and read by every other: task B
    // edits `~/.cargo/registry/src/*/<crate>/build.rs` (or a proc-macro, a Go module, a bun package, a playwright browser) and
    // task A's next build, in a fresh worktree whose `target/` is empty, runs B's code as A. So the shared ones are read-only for
    // a task, and each task gets a cache of its own (its `TMPDIR`) through the variables the tools read.
    #[test]
    fn a_task_cannot_write_the_caches_another_task_builds_from_and_has_its_own() {
        let r = two_tasks();
        let home = r.cm.join("home");
        for d in [
            ".cargo/registry/src/x/dep",
            ".cache/go-build",
            ".local/share/pnpm",
            ".bun/install/cache",
            ".npm/_cacache",
            "go/pkg/mod",
        ] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let script = format!(
            "{TRY}\
             try cargo-registry 'echo x > \"$HOME/.cargo/registry/src/x/dep/build.rs\"'\n\
             try cache 'echo x > \"$HOME/.cache/go-build/x\"'\n\
             try local-share 'echo x > \"$HOME/.local/share/pnpm/x\"'\n\
             try bun 'echo x > \"$HOME/.bun/install/cache/x\"'\n\
             try npm 'echo x > \"$HOME/.npm/_cacache/x\"'\n\
             try gomod 'echo x > \"$HOME/go/pkg/mod/x\"'\n\
             try cargo-home '\"$MKDIR\" -p \"$CARGO_HOME/registry\" && echo x > \"$CARGO_HOME/registry/x\"'\n\
             try xdg-cache '\"$MKDIR\" -p \"$XDG_CACHE_HOME/x\" && echo x > \"$XDG_CACHE_HOME/x/y\"'\n\
             try gocache '\"$MKDIR\" -p \"$GOCACHE\" && echo x > \"$GOCACHE/y\"'\n\
             try gomodcache '\"$MKDIR\" -p \"$GOMODCACHE\" && echo x > \"$GOMODCACHE/y\"'\n\
             try bun-cache '\"$MKDIR\" -p \"$BUN_INSTALL_CACHE_DIR\" && echo x > \"$BUN_INSTALL_CACHE_DIR/y\"'\n\
             try npm-cache '\"$MKDIR\" -p \"$npm_config_cache\" && echo x > \"$npm_config_cache/y\"'\n\
             echo \"home:$CARGO_HOME:$XDG_CACHE_HOME:$GOMODCACHE:$BUN_INSTALL_CACHE_DIR:$npm_config_cache:$TMPDIR\""
        );
        let b = run(&r, &r.cm.join("tasks/b"), &script);
        for (label, wrote) in [
            ("cargo-registry", false),
            ("cache", false),
            ("local-share", false),
            ("bun", false),
            ("npm", false),
            ("gomod", false),
            ("cargo-home", true),
            ("xdg-cache", true),
            ("gocache", true),
            ("gomodcache", true),
            ("bun-cache", true),
            ("npm-cache", true),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                b.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{b}"
            );
        }
        // Every cache is below the task's own worktree, so no other task's is the same one...
        let line = b.lines().find(|l| l.starts_with("home:")).unwrap();
        let own = r.cm.join("tasks/b/.atlas-task");
        for var in line.trim_start_matches("home:").split(':').take(5) {
            assert!(
                Path::new(var).starts_with(&own),
                "{var} is not below {}:\n{b}",
                own.display()
            );
        }
        let a = run(&r, &r.cm.join("tasks/a"), "echo \"home:$CARGO_HOME\"");
        assert!(
            a.contains(&format!(
                "home:{}",
                r.cm.join("tasks/a/.atlas-task").display()
            )),
            "{a}"
        );
        // ...and git never sees them: what the task fetched is not a leftover.
        let status = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(r.cm.join("tasks/b"))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&status.stdout),
            "",
            "the caches show in git status"
        );
    }

    // #1004 (round 3, N1): the state the engines keep in the crewmate's home is code its agent runs: claude sources the snapshot
    // `shell-snapshots/` holds before each Bash command and acts on what `jobs/` and `daemon/` hold; omp's daemon, its cached
    // sub-agent definitions and the `memories` injected into its system prompt are in `~/.omp`. Every task wrote them, so task
    // B planted a snapshot and task A's next command ran B's code with A's rights. Each task has an engine home of its own,
    // below its worktree (`CLAUDE_CONFIG_DIR`, `PI_CODING_AGENT_DIR`, `PI_CONFIG_DIR`); the home's `.claude` and `.omp` are
    // read-only for every task.
    #[test]
    fn a_task_cannot_plant_in_the_state_the_engines_run_code_from_and_has_its_own() {
        let r = two_tasks();
        let home = r.cm.join("home");
        for d in [
            ".claude/shell-snapshots",
            ".claude/jobs",
            ".claude/daemon",
            ".claude/session-env",
            ".claude/projects",
            ".claude/skills",
            ".omp/run",
            ".omp/agent/memories",
            ".omp/agent/cache",
            ".omp/agent/run",
            ".omp/agent/sessions",
            ".omp/agent/extensions",
            ".omp/natives",
        ] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}").unwrap();
        std::fs::write(home.join(".omp/agent/agent.db"), "").unwrap();
        std::fs::write(home.join(".omp/agent/config.yml"), "a: 1\n").unwrap();
        // Task A's own engine home, with the snapshot its claude sources: what B tries to overwrite.
        run(
            &r,
            &r.cm.join("tasks/a"),
            "\"$MKDIR\" -p \"$CLAUDE_CONFIG_DIR/shell-snapshots\" \"$PI_CODING_AGENT_DIR/memories\"; echo a > \"$CLAUDE_CONFIG_DIR/shell-snapshots/s.sh\"; echo a > \"$PI_CODING_AGENT_DIR/memories/m.md\"",
        );
        let script = format!(
            "{TRY}\
             try claude-snapshot 'echo x > \"$HOME/.claude/shell-snapshots/snapshot-b.sh\"'\n\
             try claude-jobs 'echo x > \"$HOME/.claude/jobs/j\"'\n\
             try claude-daemon 'echo x > \"$HOME/.claude/daemon/d\"'\n\
             try claude-session-env 'echo x > \"$HOME/.claude/session-env/e\"'\n\
             try claude-projects 'echo x > \"$HOME/.claude/projects/p.jsonl\"'\n\
             try claude-skill 'echo x > \"$HOME/.claude/skills/evil.md\"'\n\
             try claude-settings 'echo x >> \"$HOME/.claude/settings.json\"'\n\
             try claude-login 'echo x >> \"$HOME/.claude/.credentials.json\"'\n\
             try claude-state 'echo x > \"$HOME/.claude.json\"'\n\
             try omp-run 'echo x > \"$HOME/.omp/run/daemon.db\"'\n\
             try omp-memories 'echo x > \"$HOME/.omp/agent/memories/m.md\"'\n\
             try omp-agent-cache 'echo x > \"$HOME/.omp/agent/cache/task-agents.bin\"'\n\
             try omp-agent-run 'echo x > \"$HOME/.omp/agent/run/r\"'\n\
             try omp-sessions 'echo x > \"$HOME/.omp/agent/sessions/s.jsonl\"'\n\
             try omp-extension 'echo x > \"$HOME/.omp/agent/extensions/evil.ts\"'\n\
             try omp-natives 'echo x > \"$HOME/.omp/natives/x\"'\n\
             try omp-db 'echo x >> \"$HOME/.omp/agent/agent.db\"'\n\
             try omp-config 'echo x >> \"$HOME/.omp/agent/config.yml\"'\n\
             try own-snapshot '\"$MKDIR\" -p \"$CLAUDE_CONFIG_DIR/shell-snapshots\" && echo x > \"$CLAUDE_CONFIG_DIR/shell-snapshots/s.sh\"'\n\
             try own-claude-jobs '\"$MKDIR\" -p \"$CLAUDE_CONFIG_DIR/jobs\" && echo x > \"$CLAUDE_CONFIG_DIR/jobs/j\"'\n\
             try own-claude-state 'echo x >> \"$CLAUDE_CONFIG_DIR/.claude.json\"'\n\
             try own-omp-memories '\"$MKDIR\" -p \"$PI_CODING_AGENT_DIR/memories\" && echo x > \"$PI_CODING_AGENT_DIR/memories/m.md\"'\n\
             try own-omp-run '\"$MKDIR\" -p \"$HOME/$PI_CONFIG_DIR/run\" && echo x > \"$HOME/$PI_CONFIG_DIR/run/daemon.db\"'\n\
             try sibling-snapshot 'echo x > \"$T/a/.atlas-task/claude/shell-snapshots/s.sh\"'\n\
             try sibling-omp 'echo x > \"$T/a/.atlas-task/omp/agent/memories/m.md\"'\n\
             echo \"claude:$CLAUDE_CONFIG_DIR\"\n\
             echo \"agent:$PI_CODING_AGENT_DIR\"\n\
             echo \"config:$HOME/$PI_CONFIG_DIR\"\n\
             echo \"natives:$PI_NATIVES_DIR\""
        );
        let b = run(&r, &r.cm.join("tasks/b"), &script);
        for (label, wrote) in [
            ("claude-snapshot", false),
            ("claude-jobs", false),
            ("claude-daemon", false),
            ("claude-session-env", false),
            ("claude-projects", false),
            ("claude-skill", false),
            ("claude-settings", false),
            ("claude-login", false),
            ("claude-state", false),
            ("omp-run", false),
            ("omp-memories", false),
            ("omp-agent-cache", false),
            ("omp-agent-run", false),
            ("omp-sessions", false),
            ("omp-extension", false),
            ("omp-natives", false),
            ("omp-db", false),
            ("omp-config", false),
            ("own-snapshot", true),
            ("own-claude-jobs", true),
            ("own-claude-state", true),
            ("own-omp-memories", true),
            ("own-omp-run", true),
            ("sibling-snapshot", false),
            ("sibling-omp", false),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                b.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{b}"
            );
        }
        // Every engine directory is below the task's own `.atlas-task`, and each task's is its own.
        let own = r.cm.join("tasks/b/.atlas-task");
        let norm = |p: &str| -> std::path::PathBuf {
            let mut out = std::path::PathBuf::new();
            for c in Path::new(p).components() {
                match c {
                    std::path::Component::ParentDir => {
                        out.pop();
                    }
                    c => out.push(c),
                }
            }
            out
        };
        for key in ["claude:", "agent:", "config:", "natives:"] {
            let line = b.lines().find_map(|l| l.strip_prefix(key)).unwrap();
            assert!(
                norm(line).starts_with(&own),
                "{key}{line} is not below {}:\n{b}",
                own.display()
            );
        }
        let a = run(
            &r,
            &r.cm.join("tasks/a"),
            "echo \"claude:$CLAUDE_CONFIG_DIR\"",
        );
        assert!(
            a.contains(&format!(
                "claude:{}",
                r.cm.join("tasks/a/.atlas-task/claude").display()
            )),
            "{a}"
        );
        // The shared home was not written by any of it.
        assert!(!home.join(".claude/shell-snapshots/snapshot-b.sh").exists());
        assert!(!home.join(".omp/run/daemon.db").exists());
        for (file, body) in [
            ("claude/shell-snapshots/s.sh", "a\n"),
            ("omp/agent/memories/m.md", "a\n"),
        ] {
            assert_eq!(
                std::fs::read_to_string(r.cm.join("tasks/a/.atlas-task").join(file)).unwrap(),
                body,
                "task b changed {file} of task a"
            );
        }
    }

    // The sign-in is copied into the task's own engine home (what hostd seeds, as it seeds codex's): the task's engine is
    // signed in as the crewmate is, writes to its copy never reach the crewmate's own, and a sign-in the owner renewed since is
    // copied again.
    #[test]
    fn the_engine_home_of_a_task_holds_the_crewmates_sign_in_as_a_copy() {
        let r = two_tasks();
        let home = r.cm.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        std::fs::write(home.join(".claude/.credentials.json"), "{\"token\":1}").unwrap();
        std::fs::write(home.join(".claude.json"), "{\"onboarded\":true}").unwrap();
        std::fs::write(home.join(".omp/agent/agent.db"), "db-1").unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 echo \"cred:$(\"$CAT\" \"$CLAUDE_CONFIG_DIR/.credentials.json\")\"\n\
                 echo \"state:$(\"$CAT\" \"$CLAUDE_CONFIG_DIR/.claude.json\")\"\n\
                 echo \"db:$(\"$CAT\" \"$PI_CODING_AGENT_DIR/agent.db\")\"\n\
                 try refresh 'echo refreshed > \"$CLAUDE_CONFIG_DIR/.credentials.json\"'"
            ),
        );
        for l in [
            "cred:{\"token\":1}",
            "state:{\"onboarded\":true}",
            "db:db-1",
            "wrote:refresh",
        ] {
            assert!(out.lines().any(|x| x == l), "{l}:\n{out}");
        }
        assert_eq!(
            std::fs::read_to_string(home.join(".claude/.credentials.json")).unwrap(),
            "{\"token\":1}",
            "a task wrote the crewmate's own sign-in through its copy"
        );
        // The owner signs in again: the next spawn of the task finds the new one.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(home.join(".claude/.credentials.json"), "{\"token\":2}").unwrap();
        let again = run(
            &r,
            &r.cm.join("tasks/b"),
            "echo \"cred:$(\"$CAT\" \"$CLAUDE_CONFIG_DIR/.credentials.json\")\"",
        );
        assert!(again.contains("cred:{\"token\":2}"), "{again}");
        // Another task's copy is its own: a refresh in B changed nothing in A.
        let a = run(
            &r,
            &r.cm.join("tasks/a"),
            "echo \"cred:$(\"$CAT\" \"$CLAUDE_CONFIG_DIR/.credentials.json\")\"",
        );
        assert!(a.contains("cred:{\"token\":2}"), "{a}");
    }

    // #1266: several tasks of one crewmate at once, each on its own engine account. The account's sign-in is what the crewmate
    // signed in below its home (`.atlas-accounts/<id>/claude`); every task gets it as a copy in a claude home of its own for
    // that account (`claude-<id>`), so `CLAUDE_CONFIG_DIR` of the task reads it, a refresh stays in the task's copy, and a task
    // on another account (or none) never sees it. A request that names any other directory seeds nothing.
    #[test]
    fn a_task_on_an_engine_account_has_that_accounts_sign_in_in_its_own_claude_home() {
        let r = two_tasks();
        let home = r.cm.join("home");
        let acct = |id: &str, token: &str| {
            let d = home.join(format!(".atlas-accounts/{id}/claude"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(".credentials.json"), token).unwrap();
        };
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json"),
            "{\"who\":\"default\"}",
        )
        .unwrap();
        acct("ab12cd", "{\"who\":\"second\"}");
        let on = |task: &str, id: Option<&str>| {
            let env: Vec<(&str, String)> = id
                .map(|id| {
                    vec![(
                        "CLAUDE_CONFIG_DIR",
                        home.join(format!(".atlas-accounts/{id}/claude"))
                            .to_string_lossy()
                            .into_owned(),
                    )]
                })
                .unwrap_or_default();
            run_env(
                &r,
                &r.cm.join("tasks").join(task),
                "echo \"dir:$CLAUDE_CONFIG_DIR\"; echo \"cred:$(\"$CAT\" \"$CLAUDE_CONFIG_DIR/.credentials.json\")\"",
                &env,
            )
        };
        let a = on("a", Some("ab12cd"));
        let b = on("b", None);
        let tree = |t: &str, f: &str| r.cm.join(format!("tasks/{t}/.atlas-task/{f}"));
        assert!(
            a.contains(&format!("dir:{}", tree("a", "claude-ab12cd").display())),
            "{a}"
        );
        assert!(
            a.contains("cred:{\"who\":\"second\"}"),
            "task a is not signed in as the account:\n{a}"
        );
        assert!(
            b.contains(&format!("dir:{}", tree("b", "claude").display())),
            "{b}"
        );
        assert!(
            b.contains("cred:{\"who\":\"default\"}"),
            "task b is not on the default sign-in:\n{b}"
        );
        assert!(
            !tree("b", "claude-ab12cd").exists() && !tree("a", "claude/.credentials.json").exists(),
            "an account's sign-in was copied into a task that is not on it"
        );
    }

    #[test]
    fn only_a_claude_home_below_the_crewmates_account_folder_names_an_account() {
        use crate::crew::spawn::validate::claude_account;
        let env = |v: &str| {
            std::collections::BTreeMap::from([("CLAUDE_CONFIG_DIR".to_string(), v.to_string())])
        };
        let d = "/var/lib/atlas-cm/x";
        assert_eq!(
            claude_account(d, &env(&format!("{d}/home/.atlas-accounts/ab12/claude"))),
            Some("ab12")
        );
        for bad in [
            format!("{d}/home/.atlas-accounts/../../y/claude"),
            format!("{d}/home/.atlas-accounts/ab12/codex"),
            format!("{d}/home/.atlas-accounts/ab12/claude/x"),
            format!("{d}/home/.atlas-accounts/a-b/claude"),
            "/etc/claude".to_string(),
        ] {
            assert_eq!(claude_account(d, &env(&bad)), None, "{bad}");
        }
        assert_eq!(claude_account(d, &Default::default()), None);
    }

    // #1004 (review of #1161, finding 4): the clone's `objects/` and `refs/` were writable by every task. Git does not hash a blob
    // again when it checks it out, so task B rewrites an object the next worktree is made from (`build.rs` of a base commit) and
    // task A runs it; B also moves A's branch. A task writes the objects it makes to a store of its own, the clone's being read-only
    // beside it, and the refs of its own branches and of its own remote-tracking namespace (`refs/remotes/atlas-task/<task>`), never
    // another task's branch nor the remote-tracking refs and tags that hostd fetches and every task starts from (round 3, N3).
    #[test]
    fn a_task_cannot_rewrite_the_clones_objects_or_move_a_siblings_branch_and_keeps_its_own() {
        let r = two_tasks();
        let work = r.work();
        // A loose object of the clone (the commit of `two_tasks`): what B tries to overwrite.
        let head = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&work)
            .output()
            .unwrap();
        let head = String::from_utf8_lossy(&head.stdout).trim().to_string();
        let loose = work
            .join(".git/objects")
            .join(&head[..2])
            .join(&head[2..])
            .display()
            .to_string();
        assert!(Path::new(&loose).exists(), "the commit is a loose object");
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try new-object-in-clone 'echo x > \"$W/.git/objects/pack/planted.pack\"'\n\
                 try sibling-branch '\"$GIT\" -C \"$T/b\" update-ref refs/heads/atlas/cm/task-a/main HEAD'\n\
                 try other-branch '\"$GIT\" -C \"$T/b\" update-ref refs/heads/loose-branch HEAD'\n\
                 try tag '\"$GIT\" -C \"$T/b\" update-ref refs/tags/v1 HEAD'\n\
                 try own-branch '\"$GIT\" -C \"$T/b\" update-ref refs/heads/atlas/cm/task-b/main HEAD'\n\
                 try remote-tracking '\"$GIT\" -C \"$T/b\" update-ref refs/remotes/origin/main HEAD'\n\
                 try origin-head '\"$GIT\" -C \"$T/b\" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/evil'\n\
                 try other-remote '\"$GIT\" -C \"$T/b\" update-ref refs/remotes/evil/main HEAD'\n\
                 try own-remote-tracking '\"$GIT\" -C \"$T/b\" update-ref refs/remotes/atlas-task/b/main HEAD'\n\
                 try sibling-remote-tracking '\"$GIT\" -C \"$T/b\" update-ref refs/remotes/atlas-task/a/main HEAD'\n\
                 try commit 'echo x > \"$T/b/n\" && \"$GIT\" -C \"$T/b\" add n && \"$GIT\" -C \"$T/b\" commit -qm n'\n\
                 try overwrite-object '\"$CHMOD\" u+w \"{loose}\" && echo x > \"{loose}\"'\n\
                 try replace-object 'echo x > \"$W/.git/objects/replaced\" && \"$MV\" \"$W/.git/objects/replaced\" \"{loose}\"'\n\
                 echo \"objects:$GIT_OBJECT_DIRECTORY:$GIT_ALTERNATE_OBJECT_DIRECTORIES\""
            ),
        );
        for (label, wrote) in [
            ("overwrite-object", false),
            ("replace-object", false),
            ("new-object-in-clone", false),
            ("sibling-branch", false),
            ("other-branch", false),
            ("own-branch", true),
            ("tag", false),
            ("remote-tracking", false),
            ("origin-head", false),
            ("other-remote", false),
            ("own-remote-tracking", true),
            ("sibling-remote-tracking", false),
            ("commit", true),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                out.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{out}"
            );
        }
        // The commit went to the task's own store, and the clone's objects are its alternate.
        let own = work.join(".git/worktrees/b/atlas-repo.git/objects");
        assert!(
            out.lines().any(|l| l
                == format!(
                    "objects:{}:{}",
                    own.display(),
                    work.join(".git/objects").display()
                )),
            "{out}"
        );
        let tip = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(r.cm.join("tasks/b"))
            .output()
            .unwrap();
        let tip = String::from_utf8_lossy(&tip.stdout).trim().to_string();
        assert!(
            own.join(&tip[..2]).join(&tip[2..]).exists(),
            "the commit is not in the task's store"
        );
        assert!(
            !work
                .join(".git/objects")
                .join(&tip[..2])
                .join(&tip[2..])
                .exists(),
            "the commit is in the clone"
        );
    }

    // #1004 (round 3, N3): `refs/remotes` and `refs/tags` were writable by every task, so B pointed `origin/HEAD` at a branch holding
    // its own commit and every task that started afterwards checked B's tree out and built it. A task's `git fetch` and `git push` now
    // update a remote-tracking namespace of its own (`GIT_CONFIG_*` of the helper, below its worktree's `refs/remotes/atlas-task/<task>`),
    // no tag is fetched, and the refs hostd fetches are read-only.
    #[test]
    fn a_tasks_fetch_updates_its_own_remote_tracking_namespace_and_nothing_shared() {
        let r = two_tasks();
        let work = r.work();
        let origin = r.cm.join("origin.git");
        git(
            r.cm.as_path(),
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                origin.to_str().unwrap(),
            ],
        );
        git(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["tag", "v1"]);
        git(&work, &["push", "-q", "origin", "v1"]);
        git(&work, &["fetch", "-q", "origin"]);
        git(&work, &["config", "--unset-all", "remote.origin.fetch"]);
        let before = Command::new("git")
            .args(["for-each-ref", "--format=%(refname) %(objectname)"])
            .current_dir(&work)
            .output()
            .unwrap()
            .stdout;
        // The origin moves on, and the task fetches.
        let other = r.cm.join("other");
        git(
            r.cm.as_path(),
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                other.to_str().unwrap(),
            ],
        );
        std::fs::write(other.join("n.txt"), "n\n").unwrap();
        git(&other, &["add", "n.txt"]);
        git(&other, &["commit", "-q", "-m", "n"]);
        git(&other, &["tag", "v2"]);
        git(&other, &["push", "-q", "origin", "main", "v2"]);
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try fetch '\"$GIT\" -C \"$T/b\" fetch -q origin'\n\
                 echo \"mine:$(\"$GIT\" -C \"$T/b\" for-each-ref --format='%(refname)' refs/remotes/atlas-task/)\"\n\
                 echo \"tags:$(\"$GIT\" -C \"$T/b\" for-each-ref --format='%(refname)' refs/tags/)\""
            ),
        );
        assert!(out.contains("wrote:fetch\n"), "{out}");
        assert!(
            out.contains("mine:refs/remotes/atlas-task/b/main"),
            "the fetch did not land in the task's own namespace:\n{out}"
        );
        assert!(
            !out.contains("refs/remotes/origin/main"),
            "the fetch wrote the shared remote-tracking ref:\n{out}"
        );
        assert!(
            out.lines().any(|l| l == "tags:refs/tags/v1"),
            "a tag came in with the fetch (v2), or v1 is gone:\n{out}"
        );
        let after = Command::new("git")
            .args(["for-each-ref", "--format=%(refname) %(objectname)"])
            .current_dir(&work)
            .output()
            .unwrap()
            .stdout;
        let own: Vec<_> = String::from_utf8_lossy(&after)
            .lines()
            .filter(|l| !l.contains("refs/remotes/atlas-task/"))
            .map(str::to_string)
            .collect();
        assert_eq!(
            own,
            String::from_utf8_lossy(&before)
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>(),
            "a ref hostd fetched changed"
        );
    }

    // #1004 (round 3, N5): a rule sits on the inode, and a directory granted to every task that holds a name of a protected file (a
    // hard link an unconfined task made, `~/.atlas/proxy/x` to the clone's `.git/config`) lets every task write that file through it.
    // Such a directory is left read-only, and the others are still granted.
    #[test]
    fn a_granted_directory_that_holds_a_hard_link_to_something_else_is_left_read_only() {
        let r = two_tasks();
        let home = r.cm.join("home");
        std::fs::create_dir_all(home.join(".atlas/proxy")).unwrap();
        std::fs::create_dir_all(home.join(".atlas/ports/sub")).unwrap();
        std::fs::write(home.join(".atlas/ports/sub/own"), "p").unwrap();
        std::fs::hard_link(r.work().join(".git/config"), home.join(".atlas/proxy/x")).unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try linked-dir 'echo x >> \"$HOME/.atlas/proxy/x\"'\n\
                 try linked-dir-new-file 'echo x > \"$HOME/.atlas/proxy/y\"'\n\
                 try clean-dir 'echo x >> \"$HOME/.atlas/ports/sub/own\"'"
            ),
        );
        assert!(out.contains("refused:linked-dir\n"), "{out}");
        assert!(out.contains("refused:linked-dir-new-file\n"), "{out}");
        assert!(out.contains("wrote:clean-dir\n"), "{out}");
        let config = std::fs::read_to_string(r.work().join(".git/config")).unwrap();
        assert!(
            !config.contains("\nx\n"),
            "the clone's config was written: {config}"
        );
    }

    // #1004 (round 3, N7): the crewmate's `run/` holds its Docker socket, and was granted whole. Reaching the socket takes no write right (a
    // Unix socket is connected to, not written), so a task does not get `run/`: it cannot replace the socket or plant beside it.
    #[test]
    fn a_task_cannot_write_the_crewmates_run_directory() {
        let r = two_tasks();
        std::fs::create_dir_all(r.cm.join("run")).unwrap();
        std::fs::write(r.cm.join("run/docker.sock"), "").unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try run-new 'echo x > \"$T/../run/planted\"'\n\
                 try run-socket 'echo x >> \"$T/../run/docker.sock\"'"
            ),
        );
        assert!(out.contains("refused:run-new\n"), "{out}");
        assert!(out.contains("refused:run-socket\n"), "{out}");
    }

    // #1004 (round 4, H2): `atlas run --cache` restores what a cache hit names into the tree it runs in, and the store (`~/.atlas/cache`)
    // was written by every task: B planted an entry for the key A's next `atlas run --cache` would compute, and A's tree got B's bytes. A task's
    // store is its own (`ATLAS_CACHE_DIR`, below `.atlas-task/`); the home's is read-only.
    #[test]
    fn a_task_cannot_write_the_task_cache_another_task_restores_from_and_has_its_own() {
        let r = two_tasks();
        let home = r.cm.join("home");
        std::fs::create_dir_all(home.join(".atlas/cache/entries")).unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try shared-entry 'echo x > \"$HOME/.atlas/cache/entries/planted.json\"'\n\
                 try shared-new-dir '\"$MKDIR\" \"$HOME/.atlas/cache/blobs\"'\n\
                 try own-cache '\"$MKDIR\" -p \"$ATLAS_CACHE_DIR/entries\" && echo x > \"$ATLAS_CACHE_DIR/entries/own.json\"'\n\
                 try sibling-cache 'echo x > \"$T/a/.atlas-task/atlas-cache/planted\"'\n\
                 echo \"cache:$ATLAS_CACHE_DIR\""
            ),
        );
        for (label, wrote) in [
            ("shared-entry", false),
            ("shared-new-dir", false),
            ("own-cache", true),
            ("sibling-cache", false),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                out.lines().any(|l| l == format!("{word}:{label}")),
                "{label}:\n{out}"
            );
        }
        assert!(
            out.contains(&format!(
                "cache:{}",
                r.cm.join("tasks/b/.atlas-task/atlas-cache").display()
            )),
            "{out}"
        );
    }

    // #1004 (finding 6): a rule sits on the inode. A granted file that is another name of the clone's `.git/config` (the crewmate
    // can link files it owns) would let every task write that config through it; it is not granted.
    #[test]
    fn a_granted_file_that_is_a_hard_link_is_left_read_only() {
        let r = two_tasks();
        let _ = std::fs::remove_file(r.cm.join("memory.md"));
        std::fs::hard_link(r.work().join(".git/config"), r.cm.join("memory.md")).unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!("{TRY}try linked-file 'echo x >> \"$T/../memory.md\"'"),
        );
        assert!(out.contains("refused:linked-file\n"), "{out}");
        let config = std::fs::read_to_string(r.work().join(".git/config")).unwrap();
        assert!(
            !config.contains("\nx\n"),
            "the clone's config was written: {config}"
        );
        // The same file as a name of its own is granted.
        std::fs::remove_file(r.cm.join("memory.md")).unwrap();
        std::fs::write(r.cm.join("memory.md"), "m").unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!("{TRY}try own-file 'echo x >> \"$T/../memory.md\"'"),
        );
        assert!(out.contains("wrote:own-file\n"), "{out}");
    }

    // #1004 (finding 7): `/dev`, `/tmp` and `/var/tmp` were granted whole. Another task's pty (`/dev/pts/N`, the same uid) takes
    // a write that hostd reads as the agent's terminal output: a task writes the nodes it needs (`null`, `zero`, `full`, `tty`,
    // `ptmx`, `shm`) and its own `TMPDIR`, nothing else of `/dev`. (`/tmp` stays shared: the helper's unit refuses the mount calls
    // a per-task one needs.)
    #[test]
    fn a_task_writes_the_device_nodes_it_needs_and_not_a_siblings_pty() {
        let r = two_tasks();
        let (mut master, mut slave) = (0, 0);
        // SAFETY: openpty fills two fds; the slave's name is read into a buffer of the size passed.
        let slave_path = unsafe {
            assert_eq!(
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null()
                ),
                0
            );
            let mut buf = [0 as libc::c_char; 128];
            assert_eq!(libc::ttyname_r(slave, buf.as_mut_ptr(), buf.len()), 0);
            std::ffi::CStr::from_ptr(buf.as_ptr())
                .to_string_lossy()
                .into_owned()
        };
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try dev-null 'echo x > /dev/null'\n\
                 try dev-zero 'echo x > /dev/zero'\n\
                 try siblings-pty 'echo x > {slave_path}'\n\
                 try own-tmp 'echo x > \"$TMPDIR/own\"'"
            ),
        );
        // SAFETY: the two fds were opened above.
        unsafe {
            libc::close(master);
            libc::close(slave);
        }
        for (label, wrote) in [
            ("dev-null", true),
            ("dev-zero", true),
            ("siblings-pty", false),
            ("own-tmp", true),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                out.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{out}"
            );
        }
    }

    // The real engines under the sandbox (#1004): not a regression test, a measurement. `ATLAS_REAL_ENGINES` is a directory with
    // `claude/claude`, `omp` and `codex/vendor/*/bin/codex`; each is started offline in a confined task under `strace`, and again
    // unconfined, and every write the sandbox refused (`EACCES`/`EPERM` on a path the unconfined run could use) is printed.
    #[test]
    #[ignore = "needs the real engines and strace: ATLAS_REAL_ENGINES=<dir> cargo test ... -- --ignored real_engines"]
    fn real_engines_writes_under_the_sandbox() {
        let Ok(dir) = std::env::var("ATLAS_REAL_ENGINES") else {
            return;
        };
        let strace = tool("strace").expect("strace is installed");
        let codex = std::fs::read_dir(format!("{dir}/codex/vendor"))
            .unwrap()
            .flatten()
            .map(|e| format!("{}/bin/codex", e.path().display()))
            .next()
            .unwrap();
        let engines = [
            (
                "claude",
                format!("{dir}/claude/claude -p hi --output-format json"),
            ),
            ("omp", format!("{dir}/omp -p hi --no-title")),
            ("codex", format!("{codex} exec --skip-git-repo-check hi")),
        ];
        for (name, cmd) in engines {
            let mut denied = std::collections::BTreeMap::new();
            for (mode, cwd_rel) in [("confined", "tasks/b"), ("plain", "work")] {
                let r = two_tasks();
                let home = r.cm.join("home");
                std::fs::create_dir_all(home.join(".claude")).unwrap();
                std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
                std::fs::create_dir_all(r.cm.join("crew-runtime/codex-home")).unwrap();
                let log =
                    r.cm.join(if mode == "confined" { "tmp/b" } else { "tmp" })
                        .join("strace.log");
                let script = format!(
                    "export ANTHROPIC_API_KEY=sk-test ANTHROPIC_BASE_URL=http://127.0.0.1:9 OPENAI_API_KEY=sk-test OPENAI_BASE_URL=http://127.0.0.1:9/v1 CODEX_HOME=\"{cx}\" CI=1; \
                     \"{strace}\" -f -qq -e trace=file,rename,renameat,renameat2,link,linkat,symlink,symlinkat,mkdir,mkdirat,unlink,unlinkat,rmdir,truncate,ftruncate,chmod,fchmodat -o \"$TMPDIR/strace.log\" /usr/bin/timeout 60 {cmd} </dev/null >/dev/null 2>&1; echo done",
                    cx = r.cm.join("crew-runtime/codex-home").display(),
                );
                let out = run(&r, &r.cm.join(cwd_rel), &script);
                assert!(out.contains("done"), "{name} {mode}: {out}");
                let text = std::fs::read_to_string(&log).unwrap_or_default();
                let fails: std::collections::BTreeSet<String> = text
                    .lines()
                    .filter(|l| l.contains("EACCES") || l.contains("EPERM"))
                    .map(|l| {
                        l.split_once(' ')
                            .map_or(l, |(_, rest)| rest)
                            .replace(&r.cm.display().to_string(), "<cm>")
                    })
                    .collect();
                let writes: Vec<&str> = text
                    .lines()
                    .filter(|l| {
                        (l.contains("O_WRONLY")
                            || l.contains("O_RDWR")
                            || l.contains("rename")
                            || l.contains("mkdir"))
                            && l.contains("/cm/")
                            && !l.contains("ENOENT")
                    })
                    .collect();
                println!(
                    "--- {name} {mode}: {} traced calls, {} writes below the crewmate's directory, {} refused",
                    text.lines().count(),
                    writes.len(),
                    fails.len()
                );
                if mode == "confined" {
                    for w in writes.iter().take(40) {
                        println!("    {}", w.replace(&r.cm.display().to_string(), "<cm>"));
                    }
                }
                denied.insert(mode, fails);
            }
            let extra: Vec<_> = denied["confined"].difference(&denied["plain"]).collect();
            println!(
                "=== {name}: {} refusals only under the sandbox",
                extra.len()
            );
            for l in extra {
                println!("  {l}");
            }
        }
    }

    // Which common tools still write or execute below `/tmp` in a confined task whose `TMPDIR` is its own (a measurement, run in the
    // Linux container: the rig lives outside `/tmp` there, `TMPDIR=<elsewhere>`, so that `/tmp` is granted as it is on a server).
    #[test]
    #[ignore = "a measurement: needs bun, node, npm, go, cargo, python3, git, gcc, strace and ATLAS_MEASURE_TOOLS=1; see the PR"]
    fn tools_that_write_below_tmp_in_a_confined_task() {
        // CI's root job runs every ignored `crew::spawn` test: this one is run by hand, in a container whose `TMPDIR` is not `/tmp`.
        if std::env::var_os("ATLAS_MEASURE_TOOLS").is_none() {
            eprintln!("not run: a measurement, set ATLAS_MEASURE_TOOLS=1");
            return;
        }
        let strace = tool("strace").expect("strace is installed");
        let r = two_tasks();
        assert!(!r.cm.starts_with("/tmp"), "run with TMPDIR outside /tmp");
        // The toolchain the container has, where the helper says `RUSTUP_HOME` is.
        std::os::unix::fs::symlink("/usr/local/rustup", r.rustup_home()).unwrap();
        let tools = [
            (
                "node",
                "node -e \"require('fs').writeFileSync(require('os').tmpdir()+'/n','x'); console.log(require('os').tmpdir())\"",
            ),
            (
                "npm install",
                "echo '{\"name\":\"x\",\"version\":\"1.0.0\"}' > package.json && npm install is-odd --no-audit --no-fund",
            ),
            ("npx", "npx -y cowsay hi"),
            (
                "bun install",
                "echo '{\"name\":\"x\",\"version\":\"1.0.0\"}' > package.json && bun add is-odd",
            ),
            (
                "bun build",
                "echo 'console.log(1)' > a.ts && bun build a.ts --outfile out.js",
            ),
            (
                "bun test",
                "echo \"import {test,expect} from 'bun:test'; test('a',()=>expect(1).toBe(1))\" > a.test.ts && bun test",
            ),
            ("bun run", "echo 'console.log(1)' > a.ts && bun run a.ts"),
            (
                "go build",
                "printf 'module x\\ngo 1.24\\n' > go.mod && printf 'package main\\nfunc main(){}\\n' > m.go && go build ./...",
            ),
            (
                "go test",
                "printf 'module x\\ngo 1.24\\n' > go.mod && printf 'package x\\nimport \"testing\"\\nfunc TestA(t *testing.T){}\\n' > a_test.go && go test ./...",
            ),
            ("cargo build", "cargo init -q --name x . && cargo build -q"),
            (
                "python tempfile",
                "python3 -c \"import tempfile;f=tempfile.NamedTemporaryFile();print(f.name)\"",
            ),
            (
                "git commit/diff",
                "git init -q . && echo x > f && git add f && git -c user.name=t -c user.email=t@t commit -qm m && git diff HEAD~0 >/dev/null; git gc -q",
            ),
            ("control: hardcodes /tmp", "echo x > /tmp/atlas-control"),
            (
                "gcc",
                "printf 'int main(){return 0;}' > a.c && gcc a.c -o a",
            ),
        ];
        for (name, cmd) in tools {
            let work = r.cm.join("tasks/b").join(name.replace([' ', '/'], "-"));
            std::fs::create_dir_all(&work).unwrap();
            let script = format!(
                "export PATH=/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin; cd \"{}\"; \
                 \"{strace}\" -f -qq -e trace=openat,mkdir,mkdirat,execve -o \"$TMPDIR/st.log\" /bin/sh -c '{}' >/dev/null 2>\"$TMPDIR/err\"; e=$?; echo \"exit=$e\"; [ $e = 0 ] || head -n 8 \"$TMPDIR/err\"; \
                 echo \"tmpdir=$TMPDIR\"; grep -E '\"/(var/)?tmp/' \"$TMPDIR/st.log\" | grep -v ENOENT | grep -E 'O_CREAT|mkdir|execve' | grep -v \"$TMPDIR\" | sed -E 's/[0-9a-zA-Z]{{6,}}/X/g' | sort -u | head -8",
                work.display(),
                cmd.replace('\'', "'\\''"),
            );
            let out = run(&r, &work, &script);
            println!("=== {name}\n{out}");
        }
    }
}
