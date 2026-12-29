//! Starting a child: a real PTY, or plain pipes for line protocols.

use crate::crew::engine::launch::start_dir;
#[cfg(unix)]
use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

#[cfg(unix)]
use super::isolation::{IsoRef, Isolation};
use super::master::{Master, Waiter};
use super::{Buf, Init, Io, Meta, Session, bin_path, now_ms, now_s, open_append};
use crate::protocol::{Mode, PtyCreate};

/// The default terminal command: the account's login shell, started as a login shell.
#[cfg(unix)]
fn default_argv() -> Vec<String> {
    vec![login_shell(), "-l".into()]
}

/// The default terminal command on Windows: PowerShell 7 (`pwsh`) when installed, else Windows
/// PowerShell, else `cmd.exe` (`%ComSpec%`).
#[cfg(windows)]
fn default_argv() -> Vec<String> {
    for ps in ["pwsh", "powershell"] {
        if let Some(p) = atlas_core::paths::which(ps) {
            return vec![p.to_string_lossy().into_owned(), "-NoLogo".into()];
        }
    }
    vec![std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into())]
}

/// The shell a terminal tab starts: the one the environment probe resolved (override, the account's login
/// shell, `$SHELL`), so a tab and a service see the same PATH. Read from the cached probe: no passwd
/// lookup or `stat` per tab.
#[cfg(unix)]
fn login_shell() -> String {
    atlas_core::login_env::shell()
}

/// A started child, before it becomes a [`Session`].
struct Child {
    reader: Box<dyn Read + Send>,
    writer: super::input::Writer,
    /// `None` in pipe mode.
    master: Option<Master>,
    pid: Option<u32>,
    wait: Waiter,
}

/// Who a terminal is, set per terminal by hostd (or by the launcher in the request). Never
/// inherited: a hostd started from inside an Atlas terminal carried that terminal's pane key and
/// hook endpoint, and every terminal it opened reported its agent as that other pane.
const TERMINAL_IDENTITY: [&str; 6] = [
    "ATLAS_CHAT_ID",
    "ATLAS_PANE_KEY",
    "ATLAS_HOOK_ENDPOINT",
    "ATLAS_PTY_ID",
    "ATLAS_TAB_ID",
    "ATLAS_WORKTREE_ID",
];

/// Line protocols (omp --mode rpc-ui): stdin/stdout pipes, stderr dropped so it
/// can't corrupt the JSONL stream.
fn spawn_pipe(argv: &[String], cwd: &str, env: Vec<(String, String)>) -> Result<Child> {
    let mut cmd = match atlas_core::sys::shell_script(argv) {
        Some(script) => atlas_core::sys::shell(script),
        None => {
            // `new_session` below sets `DETACHED`, which has `CREATE_NO_WINDOW` and would replace a `no_window()` here.
            // ast-grep-ignore: child-without-no-window
            let mut c = std::process::Command::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
    };
    for k in TERMINAL_IDENTITY {
        cmd.env_remove(k);
    }
    cmd.current_dir(cwd)
        .envs(
            atlas_core::login_env::vars()
                .into_iter()
                .filter(|(k, _)| !TERMINAL_IDENTITY.contains(&k.as_str())),
        )
        .envs(env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    // Own session, like a PTY child.
    crate::exec::new_session(&mut cmd);
    // i18n-ignore: context of an error chain (the program being started), read in logs and after the coded message
    let mut child = cmd.spawn().with_context(|| format!("spawn {}", argv[0]))?;
    // i18n-ignore: context of an error chain (a pipe of the child), read in logs
    let stdout = child.stdout.take().context("stdout")?;
    // i18n-ignore: context of an error chain (a pipe of the child), read in logs
    let stdin = child.stdin.take().context("stdin")?;
    let pid = Some(child.id());
    Ok(Child {
        reader: Box::new(stdout),
        #[cfg(unix)]
        writer: std::os::fd::OwnedFd::from(stdin).into(),
        #[cfg(windows)]
        writer: Box::new(stdin),
        master: None,
        pid,
        wait: Box::new(move || child.wait().ok().and_then(|s| s.code())),
    })
}

/// Windows: ConPTY takes one command line, quoted by MSVC rules that cmd does not read. A
/// shell-form argv ([`atlas_core::sys::shell_argv`]) runs its script from a batch file next to the
/// scrollback instead (removed with it).
#[cfg(windows)]
fn batch_for_shell_form(argv: &[String], dir: &Path, id: &str) -> Result<Vec<String>> {
    let Some(script) = atlas_core::sys::shell_script(argv) else {
        return Ok(argv.to_vec());
    };
    std::fs::create_dir_all(dir)?;
    let file = super::batch_path(dir, id);
    std::fs::write(&file, format!("@echo off\r\n{script}\r\n"))?;
    Ok(vec![
        argv[0].clone(),
        "/d".into(),
        "/c".into(),
        file.to_string_lossy().into_owned(),
    ])
}

/// Windows: the program's file, found on `PATH` with its executable extension (`claude` →
/// `claude.cmd`). ConPTY would otherwise take the first file named exactly `claude`, which for an
/// npm package is the POSIX shell script beside the `.cmd`.
#[cfg(windows)]
fn resolve_program(argv: &mut [String], env: &[(String, String)]) {
    let Some(first) = argv.first_mut() else {
        return;
    };
    if first.contains(['/', '\\']) {
        return;
    }
    let path = env
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| std::ffi::OsString::from(v))
        .or_else(|| std::env::var_os("PATH"));
    if let Some(p) = path.and_then(|p| atlas_core::paths::which_in(first, &p)) {
        *first = p.to_string_lossy().into_owned();
    }
}

fn spawn_pty(
    argv: &[String],
    cwd: &str,
    cols: u16,
    rows: u16,
    env: Vec<(String, String)>,
) -> Result<Child> {
    #[cfg(windows)]
    let argv = &{
        let mut a = argv.to_vec();
        resolve_program(&mut a, &env);
        a
    };
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        // i18n-ignore: context of an error chain (the syscall that failed), read in logs
        .context("openpty")?;
    let mut cmd = CommandBuilder::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.cwd(cwd);
    for k in TERMINAL_IDENTITY {
        cmd.env_remove(k);
    }
    let inherited = atlas_core::login_env::vars()
        .into_iter()
        .filter(|(k, _)| !TERMINAL_IDENTITY.contains(&k.as_str()));
    // The request's own values come last: hostd's per-terminal identity always wins.
    for (k, v) in inherited.chain(env) {
        cmd.env(k, v);
    }
    let mut child = pair
        .slave
        .spawn_command(cmd)
        // i18n-ignore: context of an error chain (the program being started), read in logs and after the coded message
        .with_context(|| format!("spawn {}", argv[0]))?;
    drop(pair.slave);
    let pid = child.process_id();
    // i18n-ignore: context of an error chain (the syscall that failed), read in logs
    let reader = pair.master.try_clone_reader().context("pty reader")?;
    // i18n-ignore: context of an error chain (the syscall that failed), read in logs
    #[cfg(windows)]
    // i18n-ignore: error context of a failed `pty_create`: clients show it as the cause, nothing parses it
    let writer = pair.master.take_writer().context("pty writer")?;
    let master = Master::Pty(pair.master);
    // Not `take_writer`: dropping its writer types an end-of-file, and waits for room to do so.
    // i18n-ignore: context of an error chain (the syscall that failed), read in logs
    #[cfg(unix)]
    // i18n-ignore: error context of a failed `pty_create`: clients show it as the cause, nothing parses it
    let writer = master.dup_file().context("pty writer")?;
    Ok(Child {
        reader,
        writer,
        master: Some(master),
        pid,
        wait: Box::new(move || {
            child.wait().ok().map(|st| {
                if let (Some(pid), Some(signal)) = (pid, st.signal()) {
                    crate::close::note_signal(pid, signal);
                }
                st.exit_code() as i32
            })
        }),
    })
}

/// Start `req` as a crewmate's own user through the spawn helper: the helper forks, drops to the
/// user and execs; hostd gets the pty master back as a bare fd (`Master::Fd`, the same type an
/// adopted session has). Every variable of the request goes through the helper's validator, so the
/// environment here is only what the agent needs: no hostd login environment is inherited (it holds
/// the crew user's secrets, and the helper refuses `PATH`/`HOME` anyway).
#[cfg(unix)]
fn spawn_isolated(
    client: &crate::crew::spawn::client::Client,
    user: &str,
    argv: &[String],
    req: &PtyCreate,
    env: Vec<(String, String)>,
) -> Result<(Child, Isolation)> {
    use crate::crew::spawn::protocol::{Mode as WireMode, SpawnReq};
    let mut env: std::collections::BTreeMap<String, String> = env.into_iter().collect();
    // The helper sets TERM itself.
    env.remove("TERM");
    let task = crate::crew::pane::task_of_env(&env);
    let wire = SpawnReq {
        user: user.to_string(),
        argv: argv.to_vec(),
        env,
        cwd: req.cwd.clone(),
        mode: WireMode::Pty,
        cols: req.cols.max(1),
        rows: req.rows.max(1),
        task,
    };
    let (sp, fd) = client
        .spawn(&wire)
        // i18n-ignore: context of an error chain (the program and user being started), read in logs and after the coded message
        .with_context(|| format!("spawn {} as {user}", argv[0]))?;
    let reader = fd
        .try_clone()
        // i18n-ignore: context of an error chain (the syscall that failed), read in logs
        .context("pty reader")
        .map(std::fs::File::from)?;
    let writer = fd
        .try_clone()
        // i18n-ignore: context of an error chain (the syscall that failed), read in logs
        .context("pty writer")
        .map(std::fs::File::from)?;
    let iso = Isolation {
        client: client.clone(),
        iso: IsoRef {
            user: user.to_string(),
            session: sp.session,
        },
        pid: sp.pid,
    };
    Ok((
        Child {
            reader: Box::new(reader),
            writer,
            master: Some(Master::Fd(fd)),
            pid: Some(sp.pid),
            wait: iso.waiter(),
        },
        iso,
    ))
}

/// Record the terminal's root process under hostd's ownership: if hostd dies, the registry still
/// names the tree and the next sweep reaps it (best effort: a full disk must not stop a terminal).
///
/// `keeper`: the pid of the keeper that holds it, which then owns the tree instead: it runs on.
fn register(scroll_dir: &Path, id: &str, pid: u32, req: &PtyCreate, keeper: Option<u32>) {
    let root = atlas_core::hygiene::Root {
        session: id.to_string(),
        owner: super::lifecycle::owner(keeper),
        pid,
        start: atlas_core::procs::start_time(pid).unwrap_or(0),
        kind: atlas_core::hygiene::Kind::Terminal,
        label: req.argv.first().cloned().unwrap_or_else(|| "shell".into()),
        project: Some(req.cwd.clone()),
        started_at: now_s(),
    };
    let reg = atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(scroll_dir));
    let _ = reg.add_root(root);
    // The shell's first children are recorded right away, off the spawn path (a process-table
    // read must not delay the terminal: a client attaching after the spawn would miss output);
    // the daemon's periodic `track` catches what it starts later, before it can daemonize out of
    // the parent chain (macOS cannot read tags).
    std::thread::spawn(move || {
        let _ = reg.track();
    });
}

/// Ask the keeper to start the program, so that it holds the terminal from the first instant. `None`: no keeper
/// answers (hostd starts it itself) or the program could not be started (hostd's own attempt says why).
#[cfg(unix)]
fn spawn_kept(
    scroll_dir: &Path,
    id: &str,
    argv: &[String],
    cwd: &str,
    size: (u16, u16),
    env: &[(String, String)],
) -> Option<(Child, u32)> {
    use crate::keeper::{self, Keeper};
    let base = crate::paths::hygiene_base(scroll_dir);
    // macOS: a keeper left from before an app update answers to nobody, so it must not start programs. hostd starts
    // this one itself and gives the keeper a copy.
    if !keeper::socket(&base).exists() || !keeper::same_identity(&base) {
        return None;
    }
    let k = Keeper::at(&base);
    // The same environment `spawn_pty` gives: this process's, the login shell's, the request's.
    let mut all: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for name in TERMINAL_IDENTITY {
        all.remove(std::ffi::OsStr::new(name));
    }
    let login = atlas_core::login_env::vars()
        .into_iter()
        .filter(|(name, _)| !TERMINAL_IDENTITY.contains(&name.as_str()));
    all.extend(
        login
            .chain(env.iter().cloned())
            .map(|(n, v)| (n.into(), v.into())),
    );
    let all: Vec<_> = all.into_iter().collect();
    let started = k.spawn(&keeper::Spawn {
        id,
        argv,
        cwd,
        env: &all,
        cols: size.0,
        rows: size.1,
        umask: umask(),
        pipes: false,
    });
    let started = match started {
        Ok(s) => s,
        Err(e) => {
            // i18n-ignore: log
            log_line!("atlas hostd: keeper: {e}: starting {id} without it");
            return None;
        }
    };
    let keeper::Stdio::Pty(master) = started.io else {
        return None;
    };
    let dup = || master.try_clone().map(std::fs::File::from).ok();
    let (reader, writer) = (dup()?, dup()?);
    let pid = started.pid;
    Some((
        Child {
            reader: Box::new(reader),
            writer,
            master: Some(Master::Fd(master)),
            pid: Some(pid),
            wait: super::lifecycle::waiter(&base, id, Some(pid)),
        },
        started.keeper,
    ))
}

/// This process's umask, read once (reading it means setting it, so not on every spawn).
#[cfg(unix)]
pub(crate) fn umask() -> u32 {
    static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MASK.get_or_init(|| {
        let m = atlas_core::sys::set_umask(0o022);
        atlas_core::sys::set_umask(m);
        m
    })
}

/// A terminal of hostd's own user: in a pipe, started by the keeper (whose pid comes back), or here.
fn spawn_own(
    req: &PtyCreate,
    argv: &[String],
    env: Vec<(String, String)>,
    scroll_dir: &Path,
    id: &str,
) -> Result<(Child, Option<u32>)> {
    let cwd = start_dir(&req.env, &req.cwd);
    if req.mode == Mode::Pipe {
        return Ok((spawn_pipe(argv, cwd, env)?, None));
    }
    #[cfg(unix)]
    if let Some((c, k)) = spawn_kept(scroll_dir, id, argv, cwd, (req.cols, req.rows), &env) {
        return Ok((c, Some(k)));
    }
    #[cfg(windows)]
    let run = batch_for_shell_form(argv, scroll_dir, id)?;
    #[cfg(unix)]
    let run = {
        let _ = (scroll_dir, id);
        argv.to_vec()
    };
    Ok((spawn_pty(&run, cwd, req.cols, req.rows, env)?, None))
}

/// Give the keeper a copy of the master of a program started without it.
#[cfg(unix)]
fn hold(scroll_dir: &Path, id: &str, child: &Child) {
    let base = crate::paths::hygiene_base(scroll_dir);
    if let (Some(pid), Some(fd)) = (child.pid, child.master.as_ref().and_then(Master::raw_fd))
        && crate::keeper::socket(&base).exists()
    {
        // A failure here is put right by the watcher.
        if crate::keeper::Keeper::at(&base)
            .park(id, pid, &[fd])
            .is_ok()
        {
            let reg = atlas_core::hygiene::Registry::in_existing(&base);
            let owner = super::lifecycle::owner(crate::keeper::pid(&base));
            let _ = reg.set_owner(&[id.to_string()], owner);
        }
    }
}

/// The screen a session starts with: the one of the terminal it brings back.
fn screen(lost: Option<&Session>, file: Option<std::fs::File>) -> Buf {
    match lost {
        Some(l) => {
            let b = l.buf.lock();
            Buf::new(b.ring.clone(), file, b.file_len)
        }
        None => Buf::new(Default::default(), file, 0),
    }
}

/// Whether this is a person's terminal: not a task's (its recovery is the crew's) and not a line protocol.
fn comes_back(req: &PtyCreate, terminal: bool) -> bool {
    terminal
        && req.mode != Mode::Pipe
        && !req
            .scope
            .pane_key
            .as_deref()
            .is_some_and(crate::crew::pane::is_crewmate_pane)
}

/// The session's files, written before the program starts: a hostd killed in the middle of the spawn finds it in
/// the keeper and knows what it is.
fn announce(
    req: &PtyCreate,
    argv: &[String],
    scroll_dir: &Path,
    id: &str,
    fresh: bool,
) -> Result<super::Saved> {
    std::fs::create_dir_all(scroll_dir)?;
    if fresh {
        let _ = std::fs::remove_file(bin_path(scroll_dir, id));
    }
    let saved = super::Saved {
        meta: Meta {
            cwd: req.cwd.clone(),
            argv: argv.to_vec(),
            scope: req.scope.clone(),
            created_at: now_s(),
            created_ms: now_ms(),
        },
        title: req.title.clone().unwrap_or_default(),
        pid: None,
        #[cfg(unix)]
        iso: None,
    };
    super::save(scroll_dir, id, &saved);
    Ok(saved)
}

impl Session {
    /// Spawn `req` in a new PTY. `scroll_dir` holds `<id>.bin` + `<id>.json`.
    pub fn spawn(req: PtyCreate, scroll_dir: &Path) -> Result<Arc<Session>> {
        Self::spawn_as(req, scroll_dir, None)
    }

    /// A new shell where `lost` was, under its old screen (#1569). Nothing of the old command line is run.
    pub fn spawn_back(req: PtyCreate, scroll_dir: &Path, lost: &Session) -> Result<Arc<Session>> {
        Self::spawn_inner(req, scroll_dir, None, Some(lost))
    }

    /// The visible line between the old screen and the new shell. What a replay cannot undo goes back first: a
    /// terminal lost inside a full-screen program must not come back in its screen, mouse or paste modes.
    fn came_back(self: &Arc<Self>) {
        const RESET: &str = "\x1b[?1047l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?1004l\x1b[?25h\x1b[?1l\x1b>\x1b[r\x1b[0m\x1b[999;1H";
        let text = atlas_i18n::t!("cmd_hostd_term_came_back");
        let line = format!("{RESET}\r\n\x1b[2m── {text} ──\x1b[0m\r\n");
        self.append(line.as_bytes());
    }

    /// Before the reader starts, so that the line of a return stands between the old screen and the new output.
    fn start_tracking(self: &Arc<Self>, lost: Option<&Session>, comes_back: bool) {
        if lost.is_some() {
            self.came_back();
        }
        if !comes_back {
            return super::back::remove(&self.dir, &self.id);
        }
        self.track_start();
        if let Some(l) = lost {
            self.carry_back(l);
        }
    }

    /// [`spawn`](Self::spawn), as a crewmate's own Linux user when `as_user` names the helper and the
    /// user (`atlas-cm-<slug>`). The crew runner asks for it when isolation is on; terminals a person
    /// opens never do.
    #[cfg(unix)]
    pub fn spawn_as(
        req: PtyCreate,
        scroll_dir: &Path,
        as_user: Option<(&crate::crew::spawn::client::Client, &str)>,
    ) -> Result<Arc<Session>> {
        Self::spawn_inner(req, scroll_dir, as_user, None)
    }

    #[cfg(not(unix))]
    pub fn spawn_as(
        req: PtyCreate,
        scroll_dir: &Path,
        _as_user: Option<()>,
    ) -> Result<Arc<Session>> {
        Self::spawn_inner(req, scroll_dir, None, None)
    }

    fn spawn_inner(
        req: PtyCreate,
        scroll_dir: &Path,
        #[cfg(unix)] as_user: Option<(&crate::crew::spawn::client::Client, &str)>,
        #[cfg(not(unix))] _as_user: Option<()>,
        lost: Option<&Session>,
    ) -> Result<Arc<Session>> {
        // A terminal that comes back keeps its id and its screen.
        let id = lost.map_or_else(crate::paths::new_id, |l| l.id.clone());
        // Before the keeper hears of it: the watcher must never take this one for a predecessor's.
        super::note(&id);
        let argv = if req.argv.is_empty() {
            default_argv()
        } else {
            req.argv.clone()
        };
        let mut env: Vec<(String, String)> = vec![
            ("TERM".into(), "xterm-256color".into()),
            ("COLORTERM".into(), "truecolor".into()),
            ("ATLAS_HOSTD".into(), "1".into()),
            ("ATLAS_PTY_ID".into(), id.clone()),
        ];
        if req.mode != Mode::Pipe {
            // Who the terminal is (Ghostty sets `TERM_PROGRAM=ghostty` + its version): agents branch on it for
            // scroll speed, links and graphics. Set here, not inherited: hostd's own environment may carry the
            // terminal that launched it.
            env.push(("TERM_PROGRAM".into(), "Atlas".into()));
            env.push((
                "TERM_PROGRAM_VERSION".into(),
                env!("CARGO_PKG_VERSION").into(),
            ));
        }
        env.extend(req.env.iter().map(|(k, v)| (k.clone(), v.clone())));
        // Every descendant inherits the owner tag, even one that daemonizes: when the terminal
        // closes or hostd dies, `atlas_core::hygiene` reaps whatever still carries it. Last, so a
        // client's own environment can never retag a process into another session.
        // The owner tag names this hostd's registry: another hostd's sweep (an agent instance, a dev
        // build, a test) never takes the process for an orphan of its own (#826).
        let registry =
            atlas_core::hygiene::Registry::in_existing(&crate::paths::hygiene_base(scroll_dir));
        env.extend(
            registry
                .tag_env(&id)
                .into_iter()
                .map(|(k, v)| (k.to_string(), v)),
        );
        #[cfg(unix)]
        let mut iso = None;
        #[cfg(unix)]
        let isolated = as_user.filter(|_| req.mode != Mode::Pipe);
        #[cfg(not(unix))]
        let isolated: Option<()> = None;
        let mut saved = announce(&req, &argv, scroll_dir, &id, lost.is_none())?;
        let started = if let Some(target) = isolated {
            #[cfg(unix)]
            {
                spawn_isolated(target.0, target.1, &argv, &req, env).map(|(c, i)| {
                    iso = Some(i);
                    (c, None)
                })
            }
            #[cfg(not(unix))]
            {
                let () = target;
                unreachable!("no helper off Unix")
            }
        } else {
            spawn_own(&req, &argv, env, scroll_dir, &id)
        };
        let (child, keeper) = match started {
            Ok(c) => c,
            Err(e) => {
                if lost.is_none() {
                    let _ = std::fs::remove_file(super::meta_path(scroll_dir, &id));
                }
                return Err(e);
            }
        };
        saved.pid = child.pid;
        #[cfg(unix)]
        {
            saved.iso = iso.as_ref().map(|i| i.iso.clone());
        }
        super::save(scroll_dir, &id, &saved);
        // An isolated process is another user's: hostd could not reap it through the hygiene
        // registry, so the helper's `Reap` does that job.
        #[cfg(unix)]
        let register_it = iso.is_none();
        #[cfg(not(unix))]
        let register_it = true;
        if let (Some(pid), true) = (child.pid, register_it) {
            register(scroll_dir, &id, pid, &req, keeper);
        }
        // A terminal the keeper did not start (another user's, started by the helper; or a keeper that was not
        // asked) gets a copy held there too.
        #[cfg(unix)]
        if keeper.is_none() {
            hold(scroll_dir, &id, &child);
        }
        let meta = saved.meta;
        let file = open_append(&bin_path(scroll_dir, &id));
        let buf = screen(lost, file);
        let comes_back = comes_back(&req, child.master.is_some() && register_it);
        let s = Session::new(
            Init {
                id,
                meta,
                pid: child.pid,
                title: req.title.clone().unwrap_or_default(),
                exited: None,
                size: (req.cols, req.rows),
                io: Some(Io {
                    master: child.master,
                    writer: Some(child.writer),
                }),
                buf,
                #[cfg(unix)]
                iso,
            },
            scroll_dir,
        );
        s.start_tracking(lost, comes_back);
        s.run(child.reader, child.wait);
        Ok(s)
    }
}
