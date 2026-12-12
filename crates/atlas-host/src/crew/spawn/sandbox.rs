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
//! - the task's own worktree (`<dir>/tasks/<task>`) and its git directory (`<dir>/work/.git/worktrees/<task>`);
//! - the repository's `objects`, `refs` and `logs` (git's shared, content-addressed or ref state: a commit needs them);
//! - a private temporary directory (`<dir>/tmp/<task>`, `TMPDIR`), `/tmp`, `/var/tmp` and `/dev`;
//! - the crewmate's `run` directory, `memory.md`, codex's home and the server's heavy queue;
//! - the state and cache directories of the tools ([`HOME_DIRS`]) in the crewmate's home.
//!
//! Everything else is read-only for the task: a sibling's tree and git directory, the clone itself (its `config`,
//! `hooks/`, `info/`, `HEAD`), and every other file of the home (`.bashrc`, `.profile`, `.gitconfig`, `.ssh`, `.npmrc`,
//! `.cargo/config.toml`, `.config/git/config`...). A ptrace of a sibling is refused too: Landlock only lets a domain
//! trace its own descendants.
//!
//! Which tasks: the helper reads it from the working directory the request names, `<dir>/tasks/<task>/...`, which is
//! where hostd runs a task that has a worktree of its own (a crewmate with `concurrency` above 1 on a Git project) and
//! its gate. A task in the crewmate's own tree (`<dir>/work`, `concurrency` 1) has no sibling and is not confined.
//!
//! Without Landlock (a kernel older than 5.19, or one built or booted without it) a task runs unconfined and the helper
//! does not advertise [`super::protocol::CAP_WRITE_SANDBOX`]: `atlas crew status --json` says `write_sandbox.active` is
//! false. When it is available and building the ruleset fails, the spawn fails: a task is never started half confined.

use std::io;
use std::path::PathBuf;

use super::exec::Ids;

/// The oldest Landlock ABI the sandbox accepts: ABI 2 (Linux 5.19) added `REFER`, without which no file can be
/// moved or linked between directories (git's `objects/tmp_obj_*` to `objects/ab/...` is one).
pub const MIN_ABI: u32 = 2;

/// Directories of the crewmate's home a task may write, `/`-separated below it. Caches and state that tools write
/// as they work and that no other tool reads as configuration or runs. Made when missing, so a tool's first run
/// works. Not here, so read-only: every other file or directory of the home.
pub const HOME_DIRS: [&str; 14] = [
    ".cache",
    ".npm",
    ".claude",
    ".omp",
    ".local/share",
    ".local/state",
    ".cargo/registry",
    ".cargo/git",
    ".bun/install",
    ".atlas/cache",
    ".atlas/ports",
    ".atlas/proxy",
    ".atlas/heavy",
    "go/pkg",
];

/// Files of the home a task may write: cargo's lock files (it refuses to run without them), and claude's state file.
const HOME_FILES: [&str; 3] = [
    ".cargo/.package-cache",
    ".cargo/.package-cache-mutate",
    ".claude.json",
];

/// The task a spawn with working directory `cwd` works for: `<dir>/tasks/<task>[/...]`, where `task` is one plain
/// path component. The request's `cwd` was checked to be inside `dir` ([`super::validate`]).
pub fn task_of_cwd<'a>(dir: &str, cwd: &'a str) -> Option<&'a str> {
    let rest = std::path::Path::new(cwd).strip_prefix(dir).ok()?;
    let mut parts = rest.components();
    match (parts.next()?, parts.next()?) {
        (std::path::Component::Normal(t), std::path::Component::Normal(task)) if t == "tasks" => {
            let task = task.to_str()?;
            crate::crew::pane::is_plain_name(task).then_some(task)
        }
        _ => None,
    }
}

/// A ruleset for one task, ready to be applied in the child between `fork` and `exec`.
pub struct Sandbox {
    ruleset: std::os::fd::OwnedFd,
    /// The task's private temporary directory, `TMPDIR` of its processes.
    pub tmp: PathBuf,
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
    let (Some(abi), Some(task)) = (abi(), task_of_cwd(dir, cwd)) else {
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

    use super::{HOME_DIRS, HOME_FILES, Ids, Sandbox};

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
            ("work/.git/objects".into(), false, If::Fail),
            ("work/.git/refs".into(), false, If::Fail),
            ("work/.git/logs".into(), false, If::Missing),
            (format!("tmp/{task}"), false, If::Missing),
            ("run".into(), false, If::Skip),
            ("memory.md".into(), true, If::Skip),
            ("crew-runtime/codex-home".into(), false, If::Skip),
        ];
        below.extend(
            HOME_DIRS
                .iter()
                .map(|d| (format!("home/{d}"), false, If::Missing)),
        );
        below.extend(HOME_FILES.iter().map(|f| {
            let when = if f.starts_with(".cargo/") {
                If::Missing
            } else {
                If::Skip
            };
            (format!("home/{f}"), true, when)
        }));
        for (rel, file, when) in &below {
            let fd = open_below(base, rel, *file, *when, ids);
            match fd {
                Ok(Some(fd)) => allow(&ruleset, &fd, rights, *file).map_err(|e| step(rel, e))?,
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
        // The system's scratch places, root's: followed as they are. Never one that holds the crewmate's directory (a
        // server whose crewmates live under `/tmp` would hand out the whole of it).
        for abs in [
            "/tmp".to_string(),
            "/var/tmp".to_string(),
            "/dev".to_string(),
            format!("{cm_root}/heavy"),
        ]
        .into_iter()
        .filter(|abs| !std::path::Path::new(dir).starts_with(abs))
        {
            // SAFETY: a NUL-terminated path.
            let fd = unsafe {
                libc::open(
                    c(&abs)?.as_ptr(),
                    libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if fd >= 0 {
                allow(&ruleset, &own(fd)?, rights, false).map_err(|e| step(&abs, e))?;
            }
        }
        Ok(Sandbox {
            ruleset,
            tmp: PathBuf::from(format!("{dir}/tmp/{task}")),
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
                 try own-branch '\"$GIT\" -C \"$T/b\" switch -q -c feature'\n\
                 try tmp 'echo x > \"$TMPDIR/t\"'\n\
                 try cache '\"$MKDIR\" -p \"$HOME/.cache/x\" && echo x > \"$HOME/.cache/x/y\"'\n\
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

    // A task that works in the crewmate's own tree (`concurrency` 1, no sibling) is not confined: its tree is the clone.
    #[test]
    fn a_task_in_the_crewmates_own_tree_is_not_sandboxed() {
        let r = two_tasks();
        let out = run(
            &r,
            &r.work(),
            &format!("{TRY}try config 'echo x >> \"$W/.git/config\"'"),
        );
        assert!(out.contains("wrote:config\n"), "{out}");
    }
}
