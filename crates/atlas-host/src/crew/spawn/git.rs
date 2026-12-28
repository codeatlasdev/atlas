//! `Request::Git`: run `git` as a crewmate, in that crewmate's tree, for hostd.
//!
//! Why the helper does this and not hostd: the tree is the crewmate's, so its `.git/config` is too, and
//! git runs what that config names: `core.fsmonitor`, clean/smudge/textconv filters, `core.sshCommand`,
//! credential helpers, `protocol.ext.allow`. hostd (the crew user, who owns `hostd.token` and reads every
//! crewmate's `secrets.json`) running `git diff` there would run the crewmate's command as itself. Here
//! the same command runs as the crewmate, whose code it already is. Security review of #448, B2.
//!
//! The helper stays small: a subcommand from [`super::validate::GIT_SUBCOMMANDS`] first (so no `-c`),
//! a cwd inside the crewmate's directory, the same identity switch as a spawn, `git` looked up in
//! pinned directories, a fixed environment (the request cannot add to it), a deadline that kills the
//! process group, and output in anonymous files with a size limit so a runaway diff cannot fill memory.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::exec::{Becoming, identity_for, spawn_becoming};
use super::protocol::{GitReq, Response};
use super::server::Config;
use super::validate::{COMMIT_IDENTITY, dir_in, task_of_cwd};

/// Where `git` is looked up, in order. Pinned, never taken from the request or the crewmate's `PATH`.
pub const GIT_DIRS: [&str; 3] = ["/usr/bin", "/usr/local/bin", "/bin"];
/// `PATH` of the git process: `git` finds `ssh` and its own helpers here.
const GIT_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
/// Most that stdout may hold (`RLIMIT_FSIZE`): a diff of a huge tree ends the process instead of memory.
pub const MAX_OUTPUT: u64 = 64 * 1024 * 1024;
/// How much of stderr the reply keeps (the end of it, where git says why it failed).
const MAX_STDERR: u64 = 16 * 1024;

/// Options of every git call in a task's tree: no `core.fsmonitor` program and no hooks, whatever any config says.
const PINNED_CONFIG: [&str; 4] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
];

/// Where git's state of the task `task` is, as hostd made it (`git worktree add` of the crewmate's clone `<dir>/work`):
/// the variables make git use exactly these and never follow the task's `.git` file or its `commondir`, which the task can
/// rewrite.
fn pinned_env(dir: &str, task: &str) -> [(&'static str, String); 3] {
    [
        ("GIT_DIR", format!("{dir}/work/.git/worktrees/{task}")),
        ("GIT_COMMON_DIR", format!("{dir}/work/.git")),
        ("GIT_WORK_TREE", format!("{dir}/tasks/{task}")),
    ]
}

/// Whether a git call in a task's tree runs inside that task's write sandbox: the subcommands that only read the tree or
/// write its index and objects (`write-tree` and `commit-tree` make the objects of what a task left, `project::Tree::keep_what_is_left`).
#[cfg(target_os = "linux")]
fn confined(sub: &str) -> bool {
    matches!(
        sub,
        "status"
            | "diff"
            | "ls-files"
            | "log"
            | "rev-parse"
            | "rev-list"
            | "for-each-ref"
            | "symbolic-ref"
            | "merge-base"
            | "add"
            | "write-tree"
            | "commit-tree"
    )
}

/// The global configuration of the git hostd runs for the crewmate whose directory is `dir`: `crew-runtime/gitconfig` if hostd made
/// one, else nothing (`/dev/null`).
fn hostd_gitconfig(dir: &str) -> String {
    let own = format!("{dir}/crew-runtime/gitconfig");
    if std::path::Path::new(&own).is_file() {
        own
    } else {
        "/dev/null".to_string()
    }
}

/// Run one request. The reply carries stdout as an fd.
pub fn run(cfg: &Config, req: &GitReq) -> (Response, Option<OwnedFd>) {
    match run_inner(cfg, req) {
        Ok((resp, fd)) => (resp, Some(fd)),
        Err(e) => (
            Response::Error {
                reason: format!("git: {e}"),
            },
            None,
        ),
    }
}

fn run_inner(cfg: &Config, req: &GitReq) -> io::Result<(Response, OwnedFd)> {
    let ids = (cfg.resolve)(&req.user)?;
    let dir = dir_in(&cfg.cm_root, &req.user)
        .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
    #[cfg(target_os = "linux")]
    super::sandbox::refuse_linked_ref(&dir, &req.args, ids)?;
    let identity = identity_for(ids)?;
    let git = GIT_DIRS
        .iter()
        .map(|d| format!("{d}/git"))
        .find(|p| std::path::Path::new(p).is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "git is not installed"))?;

    let mut out = scratch()?;
    let mut err = scratch()?;
    let mut cmd = Command::new(git);
    cmd.arg0("git");
    if req.token.is_some() {
        // Reset the helper list, then answer github.com from the environment: the token is never in argv.
        cmd.args([
            "-c",
            "credential.helper=",
            "-c",
            "credential.https://github.com.helper=!f() { echo username=x-access-token; echo \"password=$ATLAS_GIT_TOKEN\"; }; f",
        ]);
    }
    // A task's tree is the task's own: its `.git` file and its entry of the clone's `worktrees/` can name any repository.
    // So git there is told where everything is (never read from those files) and runs none of the programs a config names.
    let task = task_of_cwd(&dir, &req.cwd);
    if task.is_some() {
        cmd.args(PINNED_CONFIG);
    }
    cmd.args(&req.args)
        .env_clear()
        .env("PATH", GIT_PATH)
        .env("HOME", format!("{dir}/home"))
        .env("USER", &req.user)
        .env("LOGNAME", &req.user)
        // Never ask: a prompt would wait on a terminal nobody has.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // Nor the crewmate's own: `~/.gitconfig` is something an unconfined task of it could have written (a clean/smudge filter, an
        // `includeIf` of a file it can still write), and hostd's `clone`, `checkout` and `fetch` run outside every task's sandbox (#1004,
        // N5). The global configuration of this git is `crew-runtime/gitconfig`, a file of hostd's (the crewmate cannot write that
        // directory), when there is one.
        .env("GIT_CONFIG_GLOBAL", hostd_gitconfig(&dir))
        // `ssh` of this git reads no `~/.ssh/config` either (a `ProxyCommand` or `Match exec` an unconfined task planted there would run
        // outside every sandbox on each fetch); its keys and `known_hosts` are still the default ones (round 4, H3).
        .env("GIT_SSH_COMMAND", "ssh -F /dev/null")
        // A read must not rewrite the index under an agent that is running git itself.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone()?))
        .stderr(Stdio::from(err.try_clone()?));
    if let Some(t) = &req.token {
        cmd.env("ATLAS_GIT_TOKEN", t);
    }
    if let Some(task) = task {
        cmd.envs(pinned_env(&dir, task));
        // Objects the task made are in its own store (see `sandbox::object_env`): hostd's git reads them and writes there too.
        #[cfg(target_os = "linux")]
        if super::sandbox::abi().is_some() {
            super::sandbox::ensure_store(&dir, task, ids)?;
            cmd.envs(super::sandbox::object_env(&dir, task));
        }
    }
    if matches!(req.args[0].as_str(), "commit" | "commit-tree") {
        cmd.envs(COMMIT_IDENTITY);
    }
    // What only reads the tree or writes its own index and objects runs inside the task's write sandbox too; what writes
    // branches or the clone's config (`checkout --track`, `update-ref`, `fetch`) cannot, and relies on the pinned paths alone.
    #[cfg(target_os = "linux")]
    let sandbox = match task {
        Some(_) if confined(&req.args[0]) => {
            super::sandbox::prepare(&cfg.cm_root, &dir, &req.cwd, ids, None)?
        }
        _ => None,
    };
    // The crewmate's memory cap applies to its git too: a hook that eats memory is killed with the leaf, not the helper.
    #[cfg(target_os = "linux")]
    let leaf = cfg.memory.leaf(&req.user)?;
    #[cfg(target_os = "linux")]
    let procs = leaf.as_ref().map(|l| l.procs_fd());
    #[cfg(not(target_os = "linux"))]
    let procs = None;
    // `git` runs the hooks of the crewmate's own config: in its namespace too, behind its chain.
    let ns = (cfg.netns)(&req.user)?;
    let ns_fd = ns.as_ref().map(std::os::fd::AsRawFd::as_raw_fd);
    let mut child = spawn_becoming(
        &mut cmd,
        Becoming {
            identity,
            netns: ns_fd,
            daemon: None,
            leaf: procs,
            tty: false,
            cwd: &req.cwd,
            then: None,
            #[cfg(target_os = "linux")]
            sandbox: sandbox.as_ref().map(super::sandbox::Sandbox::fd),
            // The limit is for what git prints (a runaway diff). A clone, fetch, pull or checkout writes pack and
            // working files into the tree (a file of the project may be larger), `add` and `commit` write objects, so
            // they have none (their stdout is a few lines).
            max_file: (!matches!(
                req.args[0].as_str(),
                "clone"
                    | "fetch"
                    | "pull"
                    | "checkout"
                    | "add"
                    | "commit"
                    | "write-tree"
                    | "commit-tree"
            ))
            .then_some(MAX_OUTPUT),
        },
    )?;
    // The parent's copies of the stdio fds close with the `Command`; only the files remain.
    drop(cmd);

    let deadline = Instant::now() + Duration::from_secs(req.timeout_secs);
    let mut timed_out = false;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            // The child's group (`setsid` before exec): a child we own and have not reaped.
            atlas_core::sys::kill_tree(child.id());
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // The group may hold something that outlived git (a daemonized hook): end it too.
    // As above; a no-such-group answer is fine.
    atlas_core::sys::kill_tree(child.id());

    let code = status.code();
    let stderr = tail(&mut err, MAX_STDERR)?;
    out.seek(SeekFrom::Start(0))?;
    Ok((
        Response::Git {
            code,
            stderr,
            timed_out,
        },
        OwnedFd::from(out),
    ))
}

/// The last `max` bytes of `f`, as text.
fn tail(f: &mut File, max: u64) -> io::Result<String> {
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max)))?;
    let mut b = Vec::new();
    f.take(max).read_to_end(&mut b)?;
    Ok(String::from_utf8_lossy(&b).trim().to_string())
}

/// An anonymous file, close-on-exec, that the child writes through its own copy of the fd.
pub(super) fn scratch() -> io::Result<File> {
    #[cfg(target_os = "linux")]
    let fd = {
        // SAFETY: valid NUL-terminated name.
        unsafe { libc::memfd_create(c"atlas-git".as_ptr(), libc::MFD_CLOEXEC) }
    };
    #[cfg(not(target_os = "linux"))]
    let fd = {
        let mut tpl = std::env::temp_dir()
            .join("atlas-git-XXXXXX")
            .into_os_string()
            .into_encoded_bytes();
        tpl.push(0);
        // SAFETY: `tpl` is a writable NUL-terminated template.
        let fd = unsafe { libc::mkstemp(tpl.as_mut_ptr().cast()) };
        if fd >= 0 {
            // SAFETY: the template now holds the created path; unlinking leaves an anonymous file.
            unsafe {
                libc::unlink(tpl.as_ptr().cast());
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        fd
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh fd we own.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::spawn::testing::{PROBE, Rig, USER, probe_fds, rig, systemd_listener};
    use std::os::unix::fs::PermissionsExt;

    // Every test here runs the real helper loop on a temp socket as the current user (`testing::Rig`), and
    // `git` is the machine's. The identity switch itself needs root: see the ignored test at the end.
    fn req(rig: &Rig, args: &[&str]) -> GitReq {
        GitReq {
            user: USER.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            cwd: rig.work().to_string_lossy().into_owned(),
            token: None,
            timeout_secs: 30,
        }
    }

    #[test]
    fn git_runs_in_the_crewmates_tree_and_returns_stdout_the_code_and_the_end_of_stderr() {
        let rig = rig();
        rig.booby_trapped_repo();
        let out = rig
            .client
            .git(&req(&rig, &["rev-parse", "--is-inside-work-tree"]))
            .unwrap();
        assert_eq!((out.code, out.stdout.as_slice()), (Some(0), &b"true\n"[..]));
        assert!(!out.timed_out);
        // A failing command is an answer, with git's own words, not a transport error.
        let out = rig
            .client
            .git(&req(&rig, &["rev-parse", "--verify", "no-such-ref"]))
            .unwrap();
        assert_eq!(out.code, Some(128));
        assert!(out.stderr.starts_with("fatal:"), "{}", out.stderr);
    }

    // The point of the request: what the crewmate's own git config runs, runs with the crewmate's identity
    // (here `USER`, set by the helper) and never hostd's. As non-root the uid is the test's own, so the
    // proof at this level is the environment the helper builds; the real uid switch is the ignored test.
    #[test]
    fn the_crewmates_own_config_runs_inside_the_helpers_git_with_the_crewmates_environment() {
        let rig = rig();
        let marker = rig.booby_trapped_repo();
        let out = rig
            .client
            .git(&req(&rig, &["status", "--porcelain"]))
            .unwrap();
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        let users = Rig::marker_users(&marker);
        assert!(!users.is_empty(), "git status did not run core.fsmonitor");
        assert!(users.iter().all(|u| u == USER), "{users:?}");
    }

    #[test]
    fn only_an_allowed_subcommand_in_the_crewmates_directory_is_run() {
        let rig = rig();
        rig.booby_trapped_repo();
        for bad in [
            vec!["config", "--global", "x.y", "z"],
            vec!["-c", "core.fsmonitor=x", "status"],
            vec!["--exec-path=/tmp", "status"],
            vec!["push"],
            vec![],
        ] {
            let e = rig.client.git(&req(&rig, &bad)).unwrap_err();
            assert!(
                e.to_string().contains("not allowed") || e.to_string().contains("empty"),
                "{bad:?}: {e}"
            );
        }
        let mut r = req(&rig, &["status"]);
        r.cwd = "/tmp".into();
        assert!(rig.client.git(&r).unwrap_err().to_string().contains("cwd"));
        r.cwd = format!("{}/../other", rig.work().display());
        assert!(rig.client.git(&r).is_err());
    }

    // A command that never returns (a hook that sleeps) is ended at the request's deadline with its tree. The hook
    // names itself and sleeps ten minutes (ten times the hang ceiling): only the deadline's kill of the group ends
    // it, and the request answering `timed_out` at all means the helper did not wait for it.
    #[test]
    fn a_git_that_runs_past_its_deadline_is_killed_and_reported() {
        use atlas_core::scaling::HANG;
        let rig = rig();
        rig.booby_trapped_repo();
        let hook = rig.cm.join("slow.sh");
        let pidfile = rig.cm.join("hook.pid");
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\necho $$ > {}\nexec sleep 600\n",
                pidfile.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let set = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(rig.work())
                .status()
                .unwrap()
        };
        assert!(set(&["config", "core.fsmonitor", &hook.to_string_lossy()]).success());
        let mut r = req(&rig, &["status"]);
        r.timeout_secs = 1;
        // The 1 s deadline can pass before a starved machine has started the hook: ask again until it named itself.
        let mut pid = None;
        for _ in 0..20 {
            let _ = std::fs::remove_file(&pidfile);
            let out = rig.client.git(&r).unwrap();
            assert!(out.timed_out, "{out:?}");
            pid = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            if pid.is_some() {
                break;
            }
        }
        let pid = pid.expect("the hook never got to name itself");
        let t0 = Instant::now();
        while atlas_core::sys::pid_alive(pid) {
            assert!(
                t0.elapsed() < HANG,
                "the hook {pid} outlived the deadline's kill"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // Incident (security review of the crew isolation, N3): the agent spawn sets `no_new_privs` on itself because
    // the helper's unit cannot have `NoNewPrivileges=`, but the git request did not, so a hook of a crewmate's
    // repo (crewmate code) could run a setuid binary. A git request becomes the crewmate through the same code
    // as a spawn: the hook reads its own `/proc/self/status`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_git_hook_cannot_gain_privileges_through_a_setuid_binary() {
        let rig = rig();
        let probe = rig.probe_repo();
        let out = rig.client.git(&req(&rig, &["status"])).unwrap();
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        let seen = std::fs::read_to_string(&probe).unwrap();
        assert!(seen.contains("NoNewPrivs:\t1"), "{seen}");
    }

    // Security review 4, S-B: a hook (or a git that writes into the tree, the pack files of a fetch) is crewmate
    // code like an agent and gets the same umask: what it creates is closed to other crewmates.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_a_git_hook_creates_is_closed_to_other_users() {
        use std::os::unix::fs::MetadataExt;
        let rig = rig();
        let made = rig.cm.join("made-by-hook");
        rig.planted_repo(&format!(": > {}\nexit 1\n", made.display()));
        let before = atlas_core::sys::set_umask(0o022);
        let out = rig.client.git(&req(&rig, &["status"])).unwrap();
        atlas_core::sys::set_umask(before);
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        assert_eq!(
            std::fs::metadata(&made).unwrap().mode() & 0o777,
            0o660,
            "a file the hook made"
        );
    }

    // #1004 (round 4, H3), for real. `ssh` reads `~/.ssh/config` of the user's passwd home (the crewmate's `home/`, which an unconfined
    // task of it can write): a `ProxyCommand` or a `Match exec` planted there runs on any `git fetch` / `ls-remote` over ssh, before
    // anything connects. Run as the crewmate through the helper's `git` request, hostd's git must not read it. The control: the same
    // `git ls-remote` as that user without hostd's `GIT_SSH_COMMAND` runs both planted commands, so the plant is the kind ssh obeys.
    // Needs root on Linux (CI's root job runs `crew::spawn --ignored`) and `ssh`.
    #[test]
    #[ignore = "needs root on Linux: creates a system user and changes uid (see docs/contributing.md)"]
    fn a_planted_ssh_config_of_the_crewmate_does_not_run_on_hostds_fetch() {
        use std::process::Command as C;
        assert_eq!(atlas_core::sys::euid(), 0, "this test must run as root");
        assert!(
            std::path::Path::new("/usr/bin/ssh").exists(),
            "this test needs /usr/bin/ssh (openssh-client)"
        );
        let user = "atlas-cm-fffffffffffd";
        let sh = |cmd: &str| C::new("sh").args(["-c", cmd]).status().unwrap().success();
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("cm");
        let dir = root.join("fffffffffffd");
        let home = dir.join("home");
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        assert!(sh(&format!(
            "useradd --system --no-create-home --home-dir {h} --shell /usr/sbin/nologin {user}",
            h = home.display()
        )));
        struct Cleanup(&'static str);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = C::new("userdel").arg(self.0).status();
            }
        }
        let _guard = Cleanup("atlas-cm-fffffffffffd");
        let proxy = dir.join("proxy-ran");
        let matched = dir.join("match-ran");
        std::fs::write(
            home.join(".ssh/config"),
            format!(
                "Match exec \"touch {m}; false\"\n  User nobody\nHost *\n  ProxyCommand sh -c 'touch {p}; exit 1'\n",
                m = matched.display(),
                p = proxy.display()
            ),
        )
        .unwrap();
        assert!(sh(&format!(
            "chmod 755 {t} {r} {d} && chmod 700 {h}/.ssh && chmod 600 {h}/.ssh/config && chown -R {user}:{user} {d}",
            t = t.path().display(),
            r = root.display(),
            d = dir.display(),
            h = home.display(),
        )));
        assert!(sh(&format!(
            "cd {w} && su -s /bin/sh {user} -c 'git init -q'",
            w = work.display()
        )));
        let url = "ssh://git@planted.invalid/repo.git";
        // Control: without hostd's `GIT_SSH_COMMAND` the plant runs.
        let ran = sh(&format!(
            "cd {w} && su -s /bin/sh {user} -c 'GIT_TERMINAL_PROMPT=0 timeout 20 git ls-remote {url}' >/dev/null 2>&1; true",
            w = work.display()
        ));
        assert!(ran);
        assert!(
            proxy.exists() && matched.exists(),
            "the control did not run the planted ssh config: proxy={} match={}",
            proxy.exists(),
            matched.exists()
        );
        std::fs::remove_file(&proxy).unwrap();
        std::fs::remove_file(&matched).unwrap();

        let (_listener, _socket) = systemd_listener(t.path());
        let cfg = Config {
            crew_uid: 0,
            cm_root: root.to_string_lossy().into_owned(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: super::super::exec::lookup,
            memory: std::sync::Arc::new(super::super::server::Memory::Off("test".into())),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        for args in [vec!["ls-remote", url], vec!["fetch", "--no-tags", url]] {
            let (resp, _fd) = run(
                &cfg,
                &GitReq {
                    user: user.into(),
                    args: args.iter().map(|a| a.to_string()).collect(),
                    cwd: work.to_string_lossy().into_owned(),
                    token: None,
                    timeout_secs: 30,
                },
            );
            assert!(matches!(resp, Response::Git { .. }), "{resp:?}");
            assert!(
                !proxy.exists() && !matched.exists(),
                "hostd's `git {args:?}` ran the crewmate's planted ssh config: proxy={} match={}",
                proxy.exists(),
                matched.exists()
            );
        }
    }

    // Needs root on Linux: the real identity switch. The planted `core.fsmonitor` of a crewmate's repo must
    // run with that crewmate's uid, not root's and not the crew user's (CI's root job runs `crew::spawn --ignored`).
    #[test]
    #[ignore = "needs root on Linux: creates a system user and changes uid (see docs/contributing.md)"]
    fn a_real_git_request_runs_the_crewmates_config_as_the_crewmates_uid() {
        use std::os::unix::fs::MetadataExt;
        use std::process::Command as C;
        assert_eq!(atlas_core::sys::euid(), 0, "this test must run as root");
        let user = "atlas-cm-fffffffffffe";
        let sh = |cmd: &str| C::new("sh").args(["-c", cmd]).status().unwrap().success();
        assert!(sh(&format!(
            "useradd --system --no-create-home --shell /usr/sbin/nologin {user}"
        )));
        struct Cleanup(&'static str);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = C::new("userdel").arg(self.0).status();
            }
        }
        let _guard = Cleanup("atlas-cm-fffffffffffe");
        let ids = exec_lookup(user);
        assert_ne!(ids.uid, 0);

        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("cm");
        let dir = root.join("fffffffffffe");
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        // The crewmate owns its tree and a repo with a planted command; the rest is traversable.
        let marker = work.join("marker");
        let probe = work.join("probe");
        let hook = dir.join("hook.sh");
        std::fs::write(
            &hook,
            format!(
                "#!/bin/bash\nid -u > {}\nbash -c '{PROBE}' > {}\nexit 1\n",
                marker.display(),
                probe.display()
            ),
        )
        .unwrap();
        assert!(sh(&format!(
            "chmod 755 {t} {r} {d} {h} && chown -R {user}:{user} {w} {d}/home && chmod 700 {w}",
            t = t.path().display(),
            r = root.display(),
            d = dir.display(),
            h = hook.display(),
            w = work.display(),
        )));
        let as_user = |args: &str| {
            C::new("sh")
                .args([
                    "-c",
                    &format!("cd {} && su -s /bin/sh {user} -c '{args}'", work.display()),
                ])
                .status()
                .unwrap()
                .success()
        };
        assert!(as_user(&format!(
            "git init -q && git config core.fsmonitor {}",
            hook.display()
        )));

        let (_listener, _socket) = systemd_listener(t.path());
        let cfg = Config {
            crew_uid: 0,
            cm_root: root.to_string_lossy().into_owned(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: super::super::exec::lookup,
            memory: std::sync::Arc::new(super::super::server::Memory::Off("test".into())),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        let (resp, fd) = run(
            &cfg,
            &GitReq {
                user: user.into(),
                args: vec!["status".into(), "--porcelain".into()],
                cwd: work.to_string_lossy().into_owned(),
                token: None,
                timeout_secs: 30,
            },
        );
        assert!(matches!(resp, Response::Git { .. }), "{resp:?}");
        assert!(fd.is_some());
        // The planted command ran with the crewmate's uid.
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap().trim(),
            ids.uid.to_string()
        );
        assert_eq!(std::fs::metadata(&marker).unwrap().uid(), ids.uid);
        // N1, N3: and as a process it is as confined as an agent: only stdio is open (the helper's listening
        // socket, and anything else it holds, is not inherited) and no setuid binary can raise its privileges.
        let probe = std::fs::read_to_string(&probe).unwrap();
        assert_eq!(probe_fds(&probe), [0, 1, 2], "{probe}");
        assert!(probe.contains("NoNewPrivs:\t1"), "{probe}");

        // N4: a working directory that is a link into another user's private directory is not entered. The
        // chdir happens as the crewmate, after setuid: before it, root followed the link and the process
        // started inside the other user's tree.
        let secret = t.path().join("secret");
        std::fs::create_dir(&secret).unwrap();
        let other = super::super::exec::lookup("nobody").unwrap();
        assert!(sh(&format!(
            "chown {}:{} {s} && chmod 700 {s}",
            other.uid,
            other.gid,
            s = secret.display()
        )));
        std::os::unix::fs::symlink(&secret, work.join("link")).unwrap();
        let (resp, fd) = run(
            &cfg,
            &GitReq {
                user: user.into(),
                args: vec!["status".into()],
                cwd: work.join("link").to_string_lossy().into_owned(),
                token: None,
                timeout_secs: 30,
            },
        );
        assert!(
            matches!(&resp, Response::Error { reason } if reason.contains("working directory")),
            "a link into another user's private directory was entered: {resp:?}"
        );
        assert!(fd.is_none());
    }

    fn exec_lookup(user: &str) -> super::super::exec::Ids {
        super::super::exec::lookup(user).unwrap()
    }
}
