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
//! - the refs of its own branches (`refs/heads/atlas/<crewmate>/task-<task>`), the remote-tracking refs and the tags (a fetch
//!   updates them), and their reflogs;
//! - a private temporary directory (`<dir>/tmp/<task>`, `TMPDIR`), `/dev/null`, `/dev/zero`, `/dev/full`, `/dev/tty`,
//!   `/dev/ptmx` and `/dev/shm`, and the shared `/tmp` and `/var/tmp` (a task's own is `TMPDIR`);
//! - the crewmate's `run` directory, `memory.md`, codex's home and the server's heavy queue;
//! - atlas's own state in the crewmate's home ([`HOME_DIRS`]) and the state the engines keep there ([`ENGINE_STATE`]);
//!   the toolchains' caches are the task's own, below its worktree ([`cache_env`]).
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

/// Directories of the crewmate's home a task may write, `/`-separated below it: atlas's own state (ports, proxy, heavy queue).
/// Made when missing. Not here, so read-only: every other file or directory of the home, the toolchains' caches included
/// (`.cargo/registry`, `.cache`, `.npm`, `.bun/install`, `go/pkg`, `.local/share`): code another task builds from, so a task
/// has caches of its own ([`cache_env`]).
pub const HOME_DIRS: [&str; 4] = [
    ".atlas/cache",
    ".atlas/ports",
    ".atlas/proxy",
    ".atlas/heavy",
];

/// Files of the home a task may write: none. claude's state file `~/.claude.json` is a link into `~/.claude/state/`
/// ([`linux::link_claude_state`]).
const HOME_FILES: [&str; 0] = [];

/// What the engines keep in the crewmate's home that a task may write, and nothing else of their directories: omp loads
/// extensions, hooks, tools, settings and plugins from `~/.omp`, claude its skills, commands, agents and plugins from `~/.claude`
/// (code and instructions another task's agent starts with), so each directory is read-only but for the state named here: for
/// each `(base, directories, files)`, the directories (made when missing) and the files below `base`. A database also gets its
/// `-wal` and `-shm`, which SQLite makes beside it.
pub const ENGINE_STATE: [(&str, &[&str], &[&str]); 3] = [
    (
        ".omp/agent",
        &[
            "sessions",
            "blobs",
            "memories",
            "cache",
            "logs",
            "terminal-sessions",
            "custom-session-files",
            "predict",
            "tmp",
            "run",
        ],
        &[
            "agent.db",
            "history.db",
            "models.db",
            "transcripts.db",
            "skill-descriptions.db",
        ],
    ),
    (".omp", &["cache", "logs", "run", "tmp", "debug"], &[]),
    (
        ".claude",
        &[
            "projects",
            "sessions",
            "session-env",
            "shell-snapshots",
            "file-history",
            "todos",
            "statsig",
            "cache",
            "backups",
            "downloads",
            "state",
            "telemetry",
            "paste-cache",
            "jobs",
            "daemon",
            "ide",
            "bridge-spawn",
            "child-logs",
        ],
        &[
            "history.jsonl",
            ".last-cleanup",
            ".credentials.json",
            "daemon.log",
            "mcp-needs-auth-cache.json",
            "gh-pr-status-cache.json",
        ],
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
        ("XDG_CACHE_HOME", c("xdg/cache")),
        ("XDG_DATA_HOME", c("xdg/data")),
        ("XDG_STATE_HOME", c("xdg/state")),
    ]
}

/// A ruleset for one task, ready to be applied in the child between `fork` and `exec`.
pub struct Sandbox {
    ruleset: std::os::fd::OwnedFd,
    /// The task's private temporary directory, `TMPDIR` of its processes.
    pub tmp: PathBuf,
    /// The task's own caches ([`cache_env`]): `<worktree>/.atlas-task`, which git ignores and which goes with the worktree when
    /// the task ends.
    pub cache: PathBuf,
    /// [`object_env`] of the task.
    pub git: [(&'static str, String); 2],
}

/// The Landlock ABI of this kernel when it is one the sandbox accepts ([`MIN_ABI`]), else `None`.
pub fn abi() -> Option<u32> {
    linux::abi().filter(|v| *v >= MIN_ABI)
}

/// The sandbox of the task whose working directory is `cwd` (`dir` is the crewmate's directory, `cm_root` the parent of
/// every crewmate's), or `None` when this spawn is no task's with a tree of its own, or the kernel has no Landlock.
/// Runs as the helper (root): every path is opened one component at a time without following a link, starting at `dir`,
/// which the crewmate cannot replace.
pub fn prepare(cm_root: &str, dir: &str, cwd: &str, ids: Ids) -> io::Result<Option<Sandbox>> {
    let (Some(abi), Some(task)) = (abi(), super::validate::task_of_cwd(dir, cwd)) else {
        return Ok(None);
    };
    linux::prepare(abi, cm_root, dir, task, ids).map(Some)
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

    use super::{ENGINE_STATE, HOME_DIRS, HOME_FILES, Ids, Sandbox, object_env};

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
        // SAFETY: `at` is open, `name` is NUL-terminated; `fchownat` with `AT_SYMLINK_NOFOLLOW` never follows a link
        // another process put there in between.
        unsafe {
            let made = if file {
                let fd = libc::openat(
                    at,
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600 as libc::c_uint,
                );
                if fd >= 0 {
                    libc::close(fd);
                }
                fd >= 0
            } else {
                libc::mkdirat(at, name.as_ptr(), 0o700) == 0
            };
            if !made && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
                return Err(io::Error::last_os_error());
            }
            if made
                && atlas_core::sys::euid() == 0
                && libc::fchownat(
                    at,
                    name.as_ptr(),
                    ids.uid,
                    ids.gid,
                    libc::AT_SYMLINK_NOFOLLOW,
                ) != 0
            {
                return Err(io::Error::last_os_error());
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

    /// `~/.claude.json` as a link to `.claude/state/claude.json`. claude writes its state file as a temporary file beside it and a
    /// rename, which needs the home directory itself (not granted: a new `.bashrc` or a replaced `.profile` would be too); it
    /// resolves the link and writes beside the target, in a directory a task may write. The file it already had moves there
    /// first (never over one that is there). Every step is relative to a descriptor opened without following a link.
    pub fn link_claude_state(base: RawFd, ids: Ids) -> io::Result<()> {
        let Some(home) = open_below(base, "home", false, If::Skip, ids)? else {
            return Ok(());
        };
        let Some(state) = open_below(base, "home/.claude/state", false, If::Missing, ids)? else {
            return Ok(());
        };
        let name = c(".claude.json")?;
        let target = c("claude.json")?;
        // SAFETY: `st` is written by fstatat; both descriptors are open and the names NUL-terminated.
        unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            if libc::fstatat(
                home.as_raw_fd(),
                name.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            ) == 0
            {
                match st.st_mode & libc::S_IFMT {
                    libc::S_IFLNK => return Ok(()),
                    libc::S_IFREG if st.st_nlink == 1 => {
                        // `RENAME_NOREPLACE`: a state file already in the directory wins.
                        let rc = libc::syscall(
                            libc::SYS_renameat2,
                            home.as_raw_fd(),
                            name.as_ptr(),
                            state.as_raw_fd(),
                            target.as_ptr(),
                            1u32,
                        );
                        if rc != 0
                            && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists
                        {
                            return Err(io::Error::last_os_error());
                        }
                        if rc != 0 {
                            return Ok(());
                        }
                    }
                    _ => return Ok(()),
                }
            }
            let to = c(".claude/state/claude.json")?;
            if libc::symlinkat(to.as_ptr(), home.as_raw_fd(), name.as_ptr()) != 0 {
                let e = io::Error::last_os_error();
                return if e.kind() == io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                };
            }
            if atlas_core::sys::euid() == 0
                && libc::fchownat(
                    home.as_raw_fd(),
                    name.as_ptr(),
                    ids.uid,
                    ids.gid,
                    libc::AT_SYMLINK_NOFOLLOW,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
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
            // What a fetch updates: remote-tracking refs and tags (hostd's next fetch puts them right). Not `refs/heads`, but the
            // task's own branches below (a task moving another's branch is a task losing work).
            ("work/.git/refs/remotes".into(), false, If::Missing),
            ("work/.git/refs/tags".into(), false, If::Missing),
            ("work/.git/logs/refs/remotes".into(), false, If::Missing),
            ("work/.git/logs/refs/tags".into(), false, If::Missing),
            (format!("tmp/{task}"), false, If::Missing),
            ("run".into(), false, If::Skip),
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
        below.extend(
            HOME_FILES
                .iter()
                .map(|f| (format!("home/{f}"), true, If::Skip)),
        );
        for (base, dirs, files) in ENGINE_STATE {
            below.extend(
                dirs.iter()
                    .map(|d| (format!("home/{base}/{d}"), false, If::Missing)),
            );
            for f in files {
                // A database or a plain log is made empty when it is missing (SQLite and the engines treat an empty file as new): the
                // directory it is in is not writable, so a task could not make it. A JSON file is not (an empty one does not parse).
                let when = if f.ends_with(".db") || matches!(*f, "history.jsonl" | ".last-cleanup")
                {
                    If::Missing
                } else {
                    If::Skip
                };
                below.push((format!("home/{base}/{f}"), true, when));
            }
        }
        for (rel, file, when) in &below {
            let fd = open_below(base, rel, *file, *when, ids);
            match fd {
                Ok(Some(fd)) => {
                    allow(&ruleset, &fd, rights, *file).map_err(|e| step(rel, e))?;
                    // SQLite makes these beside a database, in a directory the task cannot write: they are there before it asks.
                    if rel.ends_with(".db") {
                        for sfx in ["-wal", "-shm"] {
                            let side = format!("{rel}{sfx}");
                            match open_below(base, &side, true, If::Missing, ids) {
                                Ok(Some(fd)) => allow(&ruleset, &fd, rights, true)
                                    .map_err(|e| step(&side, e))?,
                                Ok(None) => {}
                                Err(e) => {
                                    // i18n-ignore: log
                                    eprintln!(
                                        "atlas crew-spawn: write sandbox: {side} is left read-only: {e}"
                                    );
                                }
                            }
                        }
                    }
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
        // Not fatal: claude then cannot save its state file, which it survives.
        if let Err(e) = link_claude_state(base, ids) {
            // i18n-ignore: log
            eprintln!("atlas crew-spawn: write sandbox: ~/.claude.json is not linked: {e}");
        }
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
            git: object_env(dir, task),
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
            .into(),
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

    // #1004 (finding 3): omp loads extensions, hooks and settings from `~/.omp/agent`, claude its skills, commands and plugins from
    // `~/.claude`: code and instructions another task's agent starts with. A task writes the state the engines keep there
    // (sessions, their databases, sign-in), never what they load as configuration.
    #[test]
    fn a_task_writes_the_engines_state_and_not_what_they_load_as_configuration() {
        let r = two_tasks();
        let home = r.cm.join("home");
        for d in [
            ".omp/agent/extensions",
            ".omp/agent/sessions",
            ".omp/agent/hooks",
            ".omp/natives",
            ".claude/skills",
            ".claude/projects",
            ".claude/plugins",
        ] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".omp/agent/config.yml"), "a: 1\n").unwrap();
        std::fs::write(home.join(".omp/agent/agent.db"), "").unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}").unwrap();
        std::fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try omp-extension 'echo x > \"$HOME/.omp/agent/extensions/evil.ts\"'\n\
                 try omp-hook 'echo x > \"$HOME/.omp/agent/hooks/evil.ts\"'\n\
                 try omp-config 'echo x >> \"$HOME/.omp/agent/config.yml\"'\n\
                 try omp-new 'echo x > \"$HOME/.omp/agent/mcp.json\"'\n\
                 try omp-natives 'echo x > \"$HOME/.omp/natives/x\"'\n\
                 try omp-session 'echo x > \"$HOME/.omp/agent/sessions/s.jsonl\"'\n\
                 try omp-db 'echo x >> \"$HOME/.omp/agent/agent.db\" && echo x > \"$HOME/.omp/agent/agent.db-wal\"'\n\
                 try claude-skill 'echo x > \"$HOME/.claude/skills/evil.md\"'\n\
                 try claude-plugin 'echo x > \"$HOME/.claude/plugins/evil\"'\n\
                 try claude-settings 'echo x >> \"$HOME/.claude/settings.json\"'\n\
                 try claude-session 'echo x > \"$HOME/.claude/projects/s.jsonl\"'\n\
                 try claude-login 'echo x >> \"$HOME/.claude/.credentials.json\"'"
            ),
        );
        for (label, wrote) in [
            ("omp-extension", false),
            ("omp-hook", false),
            ("omp-config", false),
            ("omp-new", false),
            ("omp-natives", false),
            ("omp-session", true),
            ("omp-db", true),
            ("claude-skill", false),
            ("claude-plugin", false),
            ("claude-settings", false),
            ("claude-session", true),
            ("claude-login", true),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                out.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{out}"
            );
        }
    }

    // #1004 (review of #1161, finding 4): the clone's `objects/` and `refs/` were writable by every task. Git does not hash a blob
    // again when it checks it out, so task B rewrites an object the next worktree is made from (`build.rs` of a base commit) and
    // task A runs it; B also moves A's branch. A task writes the objects it makes to a store of its own, the clone's being read-only
    // beside it, and the refs of its own branches (and the remote-tracking ones a fetch updates), never another task's branch.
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
            ("tag", true),
            ("remote-tracking", true),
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

    // #1004 (finding 6): a rule sits on the inode. A granted file that is another name of the clone's `.git/config` (the crewmate
    // can link files it owns) would let every task write that config through it; it is not granted.
    #[test]
    fn a_granted_file_that_is_a_hard_link_is_left_read_only() {
        let r = two_tasks();
        let home = r.cm.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::hard_link(
            r.work().join(".git/config"),
            home.join(".claude/.credentials.json"),
        )
        .unwrap();
        std::fs::write(home.join(".claude/history.jsonl"), "{}").unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try linked-state-file 'echo x >> \"$HOME/.claude/.credentials.json\"'\n\
                 try own-state-file 'echo x >> \"$HOME/.claude/history.jsonl\"'"
            ),
        );
        assert!(out.contains("refused:linked-state-file\n"), "{out}");
        assert!(out.contains("wrote:own-state-file\n"), "{out}");
        let config = std::fs::read_to_string(r.work().join(".git/config")).unwrap();
        assert!(
            !config.contains("\nx\n"),
            "the clone's config was written: {config}"
        );
    }

    // The real engines (measured with the pinned claude, omp and codex under strace, #1004): claude writes `~/.claude.json` as a
    // temporary file beside it and renames it, which needs the home directory itself; the home is not granted, so `.claude.json`
    // is a link into `~/.claude/state/` (claude resolves the link and writes beside the target, in a directory a task may write),
    // and the file it already has moves there. omp extracts its native library to `~/.omp/natives` and loads it from there: a
    // directory every omp of the crewmate would load code from, so each task has its own (`PI_NATIVES_DIR`).
    #[test]
    fn claudes_state_file_is_written_through_a_link_into_a_directory_a_task_may_write() {
        let r = two_tasks();
        let home = r.cm.join("home");
        std::fs::write(home.join(".claude.json"), "{\"numStartups\":1}\n").unwrap();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try rewrite 'echo \"{{}}\" > \"$HOME/.claude.json.tmp.1\" && \"$MV\" \"$HOME/.claude.json.tmp.1\" \"$HOME/.claude.json\"'\n\
                 try via-link 'echo \"{{\\\"b\\\":1}}\" > \"$HOME/.claude/state/claude.json.tmp.1\" && \"$MV\" \"$HOME/.claude/state/claude.json.tmp.1\" \"$HOME/.claude/state/claude.json\"'\n\
                 try rc 'echo x > \"$HOME/.bashrc\"'\n\
                 echo \"env:$PI_NATIVES_DIR\""
            ),
        );
        // The home stays closed (that is why the file lives elsewhere); the temporary beside the link target works.
        assert!(out.contains("refused:rewrite\n"), "{out}");
        assert!(out.contains("wrote:via-link\n"), "{out}");
        assert!(out.contains("refused:rc\n"), "{out}");
        assert!(
            std::fs::symlink_metadata(home.join(".claude.json"))
                .unwrap()
                .file_type()
                .is_symlink(),
            ".claude.json is not a link into the state directory"
        );
        let moved = std::fs::read_to_string(home.join(".claude/state/claude.json")).unwrap();
        assert!(
            moved.contains("b"),
            "the state file was not written through the link: {moved}"
        );
        assert!(
            out.contains(&format!(
                "env:{}",
                r.cm.join("tasks/b/.atlas-task/omp-natives").display()
            )),
            "{out}"
        );
    }

    // The engines' databases and logs a crewmate has not made yet (the first task of a crewmate that never ran the engine) are made
    // by the helper, empty: the directory they are in is not writable, so a task could not create them (measured: omp's
    // `agent.db`, claude's `.last-cleanup`).
    #[test]
    fn a_first_task_can_create_the_engines_databases_and_logs() {
        let r = two_tasks();
        let out = run(
            &r,
            &r.cm.join("tasks/b"),
            &format!(
                "{TRY}\
                 try omp-db 'echo x >> \"$HOME/.omp/agent/agent.db\" && echo x > \"$HOME/.omp/agent/agent.db-wal\" && echo x > \"$HOME/.omp/agent/agent.db-shm\"'\n\
                 try claude-cleanup 'echo x > \"$HOME/.claude/.last-cleanup\"'\n\
                 try claude-history 'echo x >> \"$HOME/.claude/history.jsonl\"'\n\
                 try not-a-new-name 'echo x > \"$HOME/.omp/agent/extra.db\"'"
            ),
        );
        for (label, wrote) in [
            ("omp-db", true),
            ("claude-cleanup", true),
            ("claude-history", true),
            ("not-a-new-name", false),
        ] {
            let word = if wrote { "wrote" } else { "refused" };
            assert!(
                out.lines().any(|l| l == format!("{word}:{label}")),
                "{label} should be {word}:\n{out}"
            );
        }
    }

    // The file claude had before the link (the crewmate's sign-in state, trust and onboarding) is kept, not replaced.
    #[test]
    fn the_state_file_claude_already_had_moves_to_the_state_directory() {
        let r = two_tasks();
        let home = r.cm.join("home");
        std::fs::write(home.join(".claude.json"), "{\"numStartups\":7}\n").unwrap();
        run(&r, &r.cm.join("tasks/b"), "echo up");
        assert_eq!(
            std::fs::read_to_string(home.join(".claude/state/claude.json")).unwrap(),
            "{\"numStartups\":7}\n"
        );
        assert_eq!(
            std::fs::read_link(home.join(".claude.json")).unwrap(),
            std::path::Path::new(".claude/state/claude.json")
        );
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
    #[ignore = "needs bun, node, npm, go, cargo, python3, git, gcc and strace; see the PR"]
    fn tools_that_write_below_tmp_in_a_confined_task() {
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
