//! `atlas run [--heavy] [--cache] -- <cmd…>`: run a command through the machine-wide queue of heavy
//! jobs (`atlas_core::heavy`) and/or the task cache (`run_cache`), and `atlas machine queue status`: who
//! holds the slots, who waits, ETAs.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use atlas_core::heavy::{self, Dir, Entry, State, Status, Ticket};
use atlas_core::taskcache::{Chunk, Stream};
use atlas_i18n::{t, t_in};
use atlas_look::{Mark, Out};
use clap::{Args, Subcommand};

use super::AtlasCommand;
use super::say;

/// One line about the job's turn, on stderr: the command's own output keeps stdout.
pub(super) fn tell(mark: Mark, text: &str) {
    eprintln!("{}", Out::stderr().said(mark, text));
}

/// How often a waiting job re-checks the queue (a slot frees at the speed of a process exit).
const POLL: Duration = Duration::from_millis(200);
/// How often a detached job looks whether its owner still runs.
const OWNER_POLL: Duration = Duration::from_millis(500);
/// How often a running job's process tree is measured.
const SAMPLE: Duration = Duration::from_secs(2);
/// How often a job behind the load or memory gate re-reads them.
/// How long a job has to end after SIGTERM before it is killed.
const GRACE: Duration = Duration::from_secs(10);

/// What bounds a job a crew server's agent started (#710): the end of what its task may still use
/// (`ATLAS_HEAVY_DEADLINE`, unix seconds) and how long it may hold a slot (`ATLAS_HEAVY_MAX_RUN`, seconds). A person's own
/// run has neither and is never limited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Bounds {
    pub deadline: Option<u64>,
    pub max_run: Option<u64>,
}

/// Which bound ended a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Hold,
    Deadline,
}

impl Bounds {
    pub(super) fn from_env() -> Self {
        let n = |k: &str| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
        };
        Self {
            deadline: n(heavy::ENV_DEADLINE),
            max_run: n(heavy::ENV_MAX_RUN).filter(|m| *m > 0),
        }
    }

    /// Whether the deadline is over at `now_s`.
    fn over(&self, now_s: u64) -> bool {
        self.deadline.is_some_and(|d| now_s >= d)
    }

    /// How long a job that has its slot at `now_s` may run, and which bound that is. `None` is no limit.
    fn allowance(&self, now_s: u64) -> Option<(Duration, Why)> {
        let left = self.deadline.map(|d| d.saturating_sub(now_s));
        match (self.max_run, left) {
            (Some(m), Some(l)) if l < m => Some((Duration::from_secs(l), Why::Deadline)),
            (Some(m), _) => Some((Duration::from_secs(m), Why::Hold)),
            (None, Some(l)) => Some((Duration::from_secs(l), Why::Deadline)),
            (None, None) => None,
        }
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Exit code of a job stopped by Ctrl-C while it waited (the shell convention, 128 + SIGINT).
const EXIT_INTERRUPTED: i32 = 130;

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Queue the command behind the machine's heavy jobs: at most N run at once (default
    /// `min(cores / 2, GB of memory / 8)`; `ATLAS_HEAVY_SLOTS` or `heavy.slots` in
    /// ~/.atlas/config.json), first come first served, and only while load and memory pressure
    /// allow (`ATLAS_HEAVY_MAXLOAD`, `ATLAS_HEAVY_MINMEM`).
    #[arg(long, required_unless_present = "cache")]
    pub heavy: bool,
    /// Name of the job in the queue and its ETA history (default: the program's name).
    #[arg(long)]
    pub label: Option<String>,
    /// Run the command at its own priority; by default it runs under `nice -n 10` (Unix).
    #[arg(long)]
    pub no_nice: bool,
    /// Queue the job in a process of its own and print its id at once; `atlas machine queue wait <id>` follows it. The job is
    /// cancelled when the session that submitted it ends.
    #[arg(long, requires = "heavy", conflicts_with = "cache")]
    pub detach: bool,
    /// With `--detach`: print `{id, label, log, wait}` as JSON.
    #[arg(long, requires = "detach")]
    pub json: bool,
    /// With `--detach`: the process whose end cancels the job (default: the first ancestor that is not a shell).
    #[arg(long, requires = "detach")]
    pub owner_pid: Option<u32>,
    #[command(flatten)]
    pub cache: super::run_cache::CacheArgs,
    /// The command: one word is a shell command line, several are an argv.
    #[arg(last = true, required = true, num_args = 1..)]
    pub command: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum HeavyCommands {
    /// The result of a job submitted with `run --heavy --detach`, or where it stands when the time is up (exit 75)
    Wait {
        id: String,
        /// Seconds to wait for the result
        #[arg(long, default_value_t = 0)]
        timeout: u64,
        #[arg(long)]
        json: bool,
    },
    /// Who holds the heavy-job slots, who waits, with ETAs from past runs
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Is this command line one atlas.yaml declares heavy? Exit 1 and its queued form when it is, 0 when it may run
    Check {
        #[arg(long)]
        json: bool,
        /// The shell command line, as one argument
        #[arg(last = true, required = true)]
        command: String,
    },
}

impl AtlasCommand for HeavyCommands {
    async fn run(self) -> Result<()> {
        match self {
            Self::Wait { id, timeout, json } => {
                std::process::exit(super::heavy_detach::wait(&id, timeout, json).await?);
            }
            Self::Check { json, command } => {
                let in_job = std::env::var_os(heavy::ENV_JOB).is_some();
                let dir = std::env::current_dir()?;
                let queued = atlas_work::guard::heavy::queued_form(&command, &dir, in_job);
                if json {
                    let v = serde_json::json!({
                        "queued": queued.as_ref().map(|q| &q.command),
                        "refusal": queued.as_ref().map(|q| &q.refusal),
                    });
                    println!("{v}");
                } else if let Some(q) = &queued {
                    println!("{}", q.command);
                }
                if queued.is_some() {
                    std::process::exit(1);
                }
                Ok(())
            }
            Self::Status { json } => {
                let st = Dir::default_dir().status(heavy::slots());
                if json {
                    println!("{}", serde_json::to_string_pretty(&st)?);
                } else {
                    print!("{}", render(Out::stdout(), atlas_i18n::lang(), &st));
                }
                Ok(())
            }
        }
    }
}

impl AtlasCommand for RunArgs {
    async fn run(self) -> Result<()> {
        if self.detach {
            std::process::exit(super::heavy_detach::submit(&self)?);
        }
        let ran = if self.cache.cache {
            super::run_cache::run(&self).await
        } else {
            run_job(Some(&Dir::default_dir()), &self, None).await
        };
        let code = *ran.as_ref().unwrap_or(&1);
        super::heavy_detach::finish(code, code == EXIT_INTERRUPTED);
        std::process::exit(ran?);
    }
}

/// The label a job gets when none is given: the program's file name.
fn default_label(command: &[String]) -> String {
    let first = command.first().map_or("", String::as_str);
    let word = first.split_whitespace().next().unwrap_or(first);
    Path::new(word)
        .file_stem()
        .map_or_else(|| word.to_string(), |s| s.to_string_lossy().into_owned())
}

/// The project a job belongs to: the folder the project root resolves to (worktrees differ).
pub(super) fn project_of(cwd: &Path) -> String {
    atlas_core::project_root::resolve(cwd)
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The job's name: `--label`, else the program's name.
pub(super) fn label_of(args: &RunArgs) -> String {
    args.label
        .clone()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| default_label(&args.command))
}

/// Run the command, behind the heavy queue when `queue` is given, and report: returns its exit
/// code. With `capture`, its stdout and stderr are also collected (still passed through live).
pub(super) async fn run_job(
    queue: Option<&Dir>,
    args: &RunArgs,
    capture: Option<&mut Vec<Chunk>>,
) -> Result<i32> {
    // Inside a heavy job already (a script that queues itself, run by a gate that holds a slot): run in that slot.
    // Queueing again would hold two slots for one piece of work, and deadlock once every slot is such a parent.
    let queue = queue.filter(|_| !heavy::inside_job());
    let cwd = std::env::current_dir()?;
    let command_line = super::open::command_line(&args.command);
    let label = label_of(args);
    let slots = heavy::slots();
    // Before the signal handlers: an ignored signal is how a job says it outlives its parent.
    let leaves_with_parent = !atlas_core::sys::outlives_parent()
        && std::env::var_os(super::heavy_detach::ENV_DETACHED).is_none();
    let mut interrupt = Interrupt::new()?;
    let bounds = Bounds::from_env();
    let mut ticket = None::<Ticket>;
    if queue.is_some() && bounds.over(now_unix()) {
        tell(
            Mark::Failed,
            &t!("cmd_misc_heavy_not_started_deadline", label = &label),
        );
        return Ok(heavy::EXIT_LIMIT);
    }
    if let Some(dir) = queue {
        let mut t = dir
            .enqueue(&label, &command_line, &cwd, &project_of(&cwd))
            .with_context(|| {
                t!(
                    "cmd_misc_heavy_ctx_join",
                    dir = dir.root().display().to_string()
                )
            })?;
        if let Some(owner) = interrupt.owner {
            t.owned_by(owner)?;
        }
        if let Some(exit) = wait_for_turn(
            dir,
            &mut t,
            slots,
            &label,
            &mut interrupt,
            &bounds,
            leaves_with_parent,
        )
        .await?
        {
            return Ok(exit);
        }
        ticket = Some(t);
    }

    let started = Instant::now();
    // Counted from the moment the job has its slot (the gates it waited for are not its run).
    let allowance = if ticket.is_some() {
        bounds.allowance(now_unix())
    } else {
        None
    };
    let code = spawn_and_wait(
        &args.command,
        args.no_nice,
        slots,
        &mut interrupt,
        capture,
        allowance.map(|(d, why)| (d, why, label.as_str())),
        ticket.as_mut(),
    )
    .await?;
    let code = if interrupt.cancelled {
        EXIT_INTERRUPTED
    } else {
        code
    };
    // Only a command that ran to its end teaches the ETA: a killed or failing-fast run would drag
    // the average down.
    let ran = (code == 0).then(|| started.elapsed().as_secs());
    if let Some(t) = ticket {
        Ticket::finish(t, ran);
    }
    Ok(code)
}

/// Wait until the job has its slot: its turn in the queue, then the gates ([`heavy::Gates`]), which it passes before it
/// takes one. The load gate gives up after `wait_s` seconds and starts it anyway, warned; the memory gate waits for as
/// long as it takes ([`heavy::Gates::gives_up`]). `Some` is the exit code of a job that must not run.
async fn wait_for_turn(
    dir: &Dir,
    t: &mut Ticket,
    slots: usize,
    label: &str,
    interrupt: &mut Interrupt,
    bounds: &Bounds,
    leaves_with_parent: bool,
) -> Result<Option<i32>> {
    let gates = heavy::Gates::from_env();
    let queued_since = Instant::now();
    // When the gates were first asked: the job was next in line with a free slot.
    let mut asked: Option<Instant> = None;
    let (mut said_queued, mut said_hold) = (false, None::<&str>);
    let mut gave_up = None;
    loop {
        let start = t.try_start(slots, |job, running| {
            let hold = gates.hold_now(dir, job, running, slots)?;
            if gates.gives_up(
                &hold,
                asked.get_or_insert_with(Instant::now).elapsed().as_secs(),
            ) {
                gave_up = Some(hold);
                return None;
            }
            Some(hold)
        })?;
        match start {
            heavy::Start::Started => break,
            heavy::Start::Queued => {
                if !said_queued {
                    said_queued = true;
                    eprintln!("{}", waiting_line(&dir.status(slots), t, label));
                }
            }
            // Say it once per reason: a job that waited for memory and then for load tells both.
            heavy::Start::Held(hold) if said_hold != Some(kind(&hold)) => {
                said_hold = Some(kind(&hold));
                let why = describe_hold(atlas_i18n::lang(), &hold);
                let line = match hold {
                    heavy::Hold::Memory { .. }
                    | heavy::Hold::Pressure { .. }
                    | heavy::Hold::Swap { .. }
                    | heavy::Hold::Peak { .. } => {
                        t!(
                            "cmd_misc_heavy_hold_waiting_memory",
                            why = &why,
                            label = label
                        )
                    }
                    heavy::Hold::Load { .. } => t!(
                        "cmd_misc_heavy_hold_waiting",
                        why = &why,
                        secs = gates.wait_s,
                        label = label
                    ),
                };
                tell(Mark::Needs, &line);
            }
            heavy::Start::Held(_) => {}
        }
        if interrupt.fired_within(POLL).await {
            let line = if said_hold.is_some() {
                t!("cmd_misc_heavy_interrupted_gates", label = label)
            } else {
                t!("cmd_misc_heavy_interrupted_queued", label = label)
            };
            tell(Mark::Failed, &line);
            return Ok(Some(EXIT_INTERRUPTED));
        }
        // Nobody is left to read its result: it never starts.
        if leaves_with_parent && t.submitter_gone() {
            tell(Mark::Failed, &t!("cmd_misc_heavy_abandoned", label = label));
            return Ok(Some(EXIT_INTERRUPTED));
        }
        // The task that started it ended while it waited: it never starts.
        if bounds.over(now_unix()) {
            tell(
                Mark::Failed,
                &t!("cmd_misc_heavy_not_started_deadline", label = label),
            );
            return Ok(Some(heavy::EXIT_LIMIT));
        }
    }
    if let Some(hold) = gave_up {
        let why = describe_hold(atlas_i18n::lang(), &hold);
        let line = t!(
            "cmd_misc_heavy_hold_anyway",
            why = &why,
            secs = gates.wait_s,
            label = label
        );
        tell(Mark::Needs, &line);
    } else if said_queued {
        let wait = say::took(queued_since.elapsed().as_secs_f64());
        tell(
            Mark::Live,
            &t!("cmd_misc_heavy_got_slot", label = label, wait = wait),
        );
    }
    Ok(None)
}

fn kind(h: &heavy::Hold) -> &'static str {
    match h {
        heavy::Hold::Load { .. } => "load",
        heavy::Hold::Memory { .. } => "memory",
        heavy::Hold::Pressure { .. } => "pressure",
        heavy::Hold::Swap { .. } => "swap",
        heavy::Hold::Peak { .. } => "peak",
    }
}

fn describe_hold(tag: &str, h: &heavy::Hold) -> String {
    use crate::numfmt::fixed;
    match h {
        heavy::Hold::Load { load, max } => t_in!(
            tag,
            "cmd_misc_heavy_hold_load",
            load = fixed(tag, *load, 1),
            max = fixed(tag, *max, 1)
        ),
        heavy::Hold::Pressure { level } => match level {
            atlas_core::sys::PressureLevel::Critical => {
                t_in!(tag, "cmd_misc_heavy_hold_pressure_critical")
            }
            _ => t_in!(tag, "cmd_misc_heavy_hold_pressure_warn"),
        },
        heavy::Hold::Swap { per_min_bytes } => {
            t_in!(tag, "cmd_misc_heavy_hold_swap", mb = per_min_bytes >> 20)
        }
        heavy::Hold::Peak {
            need_bytes,
            free_bytes,
        } => t_in!(
            tag,
            "cmd_misc_heavy_hold_peak",
            need = fixed(tag, *need_bytes as f64 / (1u64 << 30) as f64, 1),
            free = fixed(tag, *free_bytes as f64 / (1u64 << 30) as f64, 1)
        ),
        heavy::Hold::Memory { free_pct, min_pct } => t_in!(
            tag,
            "cmd_misc_heavy_hold_memory",
            free = u64::from(*free_pct),
            min = u64::from(*min_pct)
        ),
    }
}

/// Run the command as our child, with our stdio, and return its exit code (128 + signal when a
/// signal ended it). A SIGINT/SIGTERM/SIGHUP that reaches us is passed on to the child (its exact
/// pid; its whole group when it leads one), and we wait for it to end. With `capture` the child's
/// stdout and stderr are pipes that [`tee`] copies to ours while collecting them.
async fn spawn_and_wait(
    command: &[String],
    no_nice: bool,
    slots: usize,
    interrupt: &mut Interrupt,
    capture: Option<&mut Vec<Chunk>>,
    limit: Option<(Duration, Why, &str)>,
    mut ticket: Option<&mut Ticket>,
) -> Result<i32> {
    let mut cmd = job_command(command, no_nice);
    // `slots` jobs share the machine: cap each one's build parallelism unless the user did.
    cmd.envs(heavy::job_env_now(slots));
    if capture.is_some() {
        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
    }
    // A job with no terminal to lose (a crewmate's with a limit, a detached one) leads its own group: what ends it ends
    // all it started, and nothing of it keeps running without a slot.
    let leads = limit.is_some()
        || interrupt.owner.is_some()
        || std::env::var_os(super::heavy_detach::ENV_DETACHED).is_some();
    #[cfg(unix)]
    if leads {
        cmd.process_group(0);
    }
    cmd.env_remove(super::heavy_detach::ENV_DETACHED);
    let mut child = cmd
        .spawn()
        .with_context(|| t!("cmd_misc_heavy_ctx_spawn", command = command.join(" ")))?;
    let pid = child.id();
    let pumps = capture.map(|sink| {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let out = tokio::spawn(tee(child.stdout.take(), Stream::Stdout, tx.clone()));
        let err = tokio::spawn(tee(child.stderr.take(), Stream::Stderr, tx));
        (sink, rx, out, err)
    });
    // The limit: SIGTERM to the child's exact pid when it passes, SIGKILL after the grace, and exit 124 (#710).
    let mut stop_at = limit.map(|(d, _, _)| tokio::time::Instant::now() + d);
    let mut kill_at: Option<tokio::time::Instant> = None;
    let mut stopped = false;
    let mut sample = tokio::time::interval(SAMPLE);
    let code = loop {
        tokio::select! {
            _ = sample.tick(), if ticket.is_some() => {
                if let (Some(t), Some(mem)) = (ticket.as_deref_mut(), pid.and_then(atlas_core::procs::tree_footprint)) {
                    // A record that cannot be written costs the listing one reading, not the job.
                    let _ = t.sample(mem);
                }
            }
            status = child.wait() => break exit_code(&status?),
            () = interrupt.wait() => {
                if let Some(pid) = pid {
                    if leads {
                        end_job(pid, false);
                        kill_at = Some(tokio::time::Instant::now() + GRACE);
                    } else {
                        atlas_core::sys::terminate(pid);
                    }
                }
            }
            () = async { tokio::time::sleep_until(stop_at.unwrap_or_else(tokio::time::Instant::now)).await }, if stop_at.is_some() => {
                stop_at = None;
                stopped = true;
                if let Some((d, why, label)) = limit {
                    let line = match why {
                        Why::Hold => {
                            let minutes = d.as_secs().div_ceil(60);
                            t!("cmd_misc_heavy_stopped_hold", label = label, minutes = minutes)
                        }
                        Why::Deadline => t!("cmd_misc_heavy_stopped_deadline", label = label),
                    };
                    tell(Mark::Failed, &line);
                }
                if let Some(pid) = pid {
                    end_job(pid, false);
                }
                kill_at = Some(tokio::time::Instant::now() + GRACE);
            }
            () = async { tokio::time::sleep_until(kill_at.unwrap_or_else(tokio::time::Instant::now)).await }, if kill_at.is_some() => {
                kill_at = None;
                if let Some(pid) = pid {
                    end_job(pid, true);
                }
            }
        }
    };
    let code = if stopped { heavy::EXIT_LIMIT } else { code };
    if let Some((sink, mut rx, out, err)) = pumps {
        // The pipes close with the child (or its last holder): drain what is left, in order.
        let _ = tokio::join!(out, err);
        while let Ok(c) = rx.try_recv() {
            sink.push(c);
        }
    }
    Ok(code)
}

/// End a limited job: its whole group on Unix (it leads one, see `spawn_and_wait`), the process on Windows.
fn end_job(pid: u32, now: bool) {
    #[cfg(unix)]
    {
        let sig = if now {
            atlas_core::sys::SIGKILL
        } else {
            atlas_core::sys::SIGTERM
        };
        let _ = atlas_core::sys::kill_group(pid, sig);
    }
    #[cfg(not(unix))]
    if now {
        atlas_core::sys::force_kill(pid);
    } else {
        atlas_core::sys::terminate(pid);
    }
}

/// Copy a child's pipe to our own stdout/stderr as it arrives, and hand each chunk over for the
/// log. Ordering between the two streams is the order chunks reached the channel.
async fn tee(
    pipe: Option<impl tokio::io::AsyncRead + Unpin>,
    stream: Stream,
    tx: tokio::sync::mpsc::UnboundedSender<Chunk>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(mut pipe) = pipe else { return };
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let bytes = buf[..n].to_vec();
        match stream {
            Stream::Stdout => {
                let mut o = tokio::io::stdout();
                let _ = o.write_all(&bytes).await;
                let _ = o.flush().await;
            }
            Stream::Stderr => {
                let mut e = tokio::io::stderr();
                let _ = e.write_all(&bytes).await;
                let _ = e.flush().await;
            }
        }
        if tx.send(Chunk { stream, bytes }).is_err() {
            return;
        }
    }
}

/// The command as a tokio process, under `nice -n 10` on Unix unless `no_nice`. Several words are
/// an argv run as is: our child IS the program, so a forwarded signal reaches it. (Through
/// `sh -c` it reached dash, which does not exec its last command, and dash died of the signal
/// while the program's own handler never ran: CI, exit 143.) One word is a command line for the
/// platform shell, parsed as its author wrote it.
fn job_command(command: &[String], no_nice: bool) -> tokio::process::Command {
    let argv: Vec<String> = match command {
        [line] => {
            #[cfg(unix)]
            {
                vec!["sh".into(), "-c".into(), line.clone()]
            }
            #[cfg(not(unix))]
            {
                let _ = no_nice;
                return atlas_core::sys::shell_tokio(line);
            }
        }
        argv => argv.to_vec(),
    };
    // A terminal command: the child shares our console (no `no_window`, which is for GUI parents).
    if cfg!(unix) && !no_nice {
        let mut c = tokio::process::Command::new("nice");
        c.args(["-n", "10"]).args(&argv);
        c
    } else {
        let mut c = tokio::process::Command::new(&argv[0]);
        c.args(&argv[1..]);
        c
    }
}

fn exit_code(s: &std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = s.signal() {
            return 128 + sig;
        }
    }
    s.code().unwrap_or(1)
}

/// Ctrl-C / SIGTERM / SIGHUP as an async source, so a queued job leaves cleanly and a running one
/// passes the signal on to its child instead of dying first and orphaning it.
struct Interrupt {
    #[cfg(unix)]
    sigs: [tokio::signal::unix::Signal; 3],
    /// A detached job's owner: its end interrupts like a signal.
    owner: Option<(u32, u64)>,
    /// The owner ended.
    cancelled: bool,
}

impl Interrupt {
    fn new() -> Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(Self {
                sigs: [
                    signal(SignalKind::interrupt())?,
                    signal(SignalKind::terminate())?,
                    signal(SignalKind::hangup())?,
                ],
                owner: super::heavy_detach::owner_of_this_job(),
                cancelled: false,
            })
        }
        #[cfg(not(unix))]
        Ok(Self {
            owner: super::heavy_detach::owner_of_this_job(),
            cancelled: false,
        })
    }

    /// Resolves when a signal arrives, or the owner of a detached job ends (once).
    async fn wait(&mut self) {
        let owner = self.owner;
        let owner_gone = async move {
            let Some((pid, start)) = owner else {
                return std::future::pending().await;
            };
            while atlas_core::procs::start_time(pid) == Some(start) {
                tokio::time::sleep(OWNER_POLL).await;
            }
        };
        #[cfg(unix)]
        let signal = async {
            let [a, b, c] = &mut self.sigs;
            tokio::select! { _ = a.recv() => {}, _ = b.recv() => {}, _ = c.recv() => {} }
        };
        #[cfg(not(unix))]
        let signal = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        tokio::select! {
            () = signal => {}
            () = owner_gone => {
                self.owner = None;
                self.cancelled = true;
            }
        }
    }

    /// True when a signal arrived within `d`; sleeps the whole `d` otherwise.
    async fn fired_within(&mut self, d: Duration) -> bool {
        tokio::select! {
            () = self.wait() => true,
            () = tokio::time::sleep(d) => false,
        }
    }
}

fn human(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m{:02}s", secs / 60, secs % 60),
        _ => format!("{}h{:02}m", secs / 3600, secs % 3600 / 60),
    }
}

/// What a job that must wait tells its user: its place, and who holds the slots.
fn waiting_line(st: &Status, ticket: &Ticket, label: &str) -> String {
    let me = &ticket.job().id;
    let ahead = st.queued.iter().take_while(|e| &e.job.id != me).count();
    let eta = st
        .queued
        .iter()
        .find(|e| &e.job.id == me)
        .and_then(|e| e.eta_s);
    let line = match eta {
        Some(eta) => t!(
            "cmd_misc_heavy_queued_eta",
            label = label,
            ahead = ahead,
            eta = say::took(eta as f64)
        ),
        None => t!("cmd_misc_heavy_queued", label = label, ahead = ahead),
    };
    let out = Out::stderr();
    let mut said = out.said(Mark::Live, &line);
    if !st.running.is_empty() {
        let running: Vec<String> = st
            .running
            .iter()
            .map(|e| {
                t!(
                    "cmd_misc_heavy_running_row",
                    label = &e.job.label,
                    project = &e.job.project,
                    age = say::took(e.age_s as f64)
                )
            })
            .collect();
        let running = t!("cmd_misc_heavy_running_now", jobs = running.join(" · "));
        said.push('\n');
        said.push_str(&out.fit(&format!("    {}", out.dim(&running))));
    }
    said
}

/// The `atlas machine queue status` table.
pub fn render(out: Out, tag: &str, st: &Status) -> String {
    // The header is a list of parts (busy, waiting, and the load and memory when known), joined by commas.
    let mut parts = vec![
        t_in!(
            tag,
            "cmd_misc_heavy_status_busy",
            running = st.running.len(),
            slots = st.slots
        ),
        t_in!(
            tag,
            "cmd_misc_heavy_status_waiting",
            waiting = st.queued.len()
        ),
    ];
    if let Some(l) = st.load {
        parts.push(t_in!(
            tag,
            "cmd_misc_heavy_status_load",
            load = crate::numfmt::fixed(tag, l, 1)
        ));
    }
    if let Some(m) = st.mem_available_pct {
        parts.push(t_in!(
            tag,
            "cmd_misc_heavy_status_memory",
            pct = u64::from(m)
        ));
    }
    let busy = if st.running.is_empty() {
        Mark::Off
    } else {
        Mark::Live
    };
    let mut text = out.said(busy, &out.strong(&parts.join(", ")));
    text.push('\n');
    let (heads, under): (Vec<_>, Vec<_>) = st
        .running
        .iter()
        .chain(&st.queued)
        .map(|e| row(out, tag, e))
        .unzip();
    for (head, under) in out.columns(2, &heads).iter().zip(under) {
        text.push_str(&format!("{head}\n{under}"));
    }
    text
}

/// One job of the table: its line in columns, and under it who, where and what holds it back.
fn row(out: Out, tag: &str, e: &Entry) -> ([String; 4], String) {
    let eta = e.eta_s.map_or_else(|| "?".to_string(), human);
    let what = match e.job.state {
        State::Running => t_in!(
            tag,
            "cmd_misc_heavy_row_running",
            age = human(e.age_s),
            eta = eta
        ),
        State::Queued => t_in!(
            tag,
            "cmd_misc_heavy_row_waiting",
            age = human(e.age_s),
            eta = eta
        ),
    };
    // The account first: in a queue several users share (a crew server's) it says whose job holds a slot.
    let who = if e.job.user.is_empty() {
        String::new()
    } else {
        format!("{} · ", e.job.user)
    };
    let mut held = String::new();
    if let Some(hold) = e.job.hold.filter(|_| e.job.state == State::Queued) {
        let since = e
            .job
            .held_since
            .map_or(0, |s| heavy::now_ms().saturating_sub(s) / 1000);
        let why = describe_hold(tag, &hold);
        held = format!(
            "    {}\n",
            t_in!(
                tag,
                "cmd_misc_heavy_row_held",
                age = human(since),
                why = why
            )
        );
    }
    if e.owner_alive == Some(false) {
        held.push_str(&format!(
            "    {}\n",
            t_in!(tag, "cmd_misc_heavy_row_owner_gone")
        ));
    }
    let mark = match e.job.state {
        State::Running => Mark::Live,
        State::Queued => Mark::Off,
    };
    let head = [
        format!("{} {}", out.mark(mark), out.strong(&e.job.label)),
        e.job.project.clone(),
        out.dim(&format!("pid {}", e.job.pid)),
        what,
    ];
    let place = atlas_look::tilde(std::path::Path::new(&e.job.cwd));
    let under = format!("      {}\n{held}", out.dim(&format!("{who}{place}")));
    (head, under)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_label_is_the_programs_name_not_its_path_or_arguments() {
        let l = |w: &[&str]| default_label(&w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(l(&["cargo", "build"]), "cargo");
        assert_eq!(l(&["/usr/bin/cargo", "build"]), "cargo");
        assert_eq!(
            l(&["bun run check"]),
            "bun",
            "a one-word command line is split"
        );
        assert_eq!(l(&["scripts/heavy.ts"]), "heavy");
    }

    #[test]
    fn the_status_header_shows_load_and_free_memory_when_known() {
        let st = |load, mem| Status {
            slots: 3,
            running: vec![],
            queued: vec![],
            load,
            mem_available_pct: mem,
            pressure: heavy::Pressure::default(),
        };
        assert_eq!(
            render(Out::plain(), "en", &st(Some(2.5), Some(42))),
            "  ○ 0 of 3 slots busy, 0 waiting, load 2.5, 42% memory free\n"
        );
        assert_eq!(
            render(Out::plain(), "en", &st(None, None)),
            "  ○ 0 of 3 slots busy, 0 waiting\n"
        );
    }

    #[test]
    fn a_hold_is_described_by_what_holds_the_job() {
        let mem = heavy::Hold::Memory {
            free_pct: 7,
            min_pct: 20,
        };
        assert_eq!(describe_hold("en", &mem), "only 7% of memory free (< 20%)");
        let load = heavy::Hold::Load {
            load: 10.04,
            max: 9.0,
        };
        assert_eq!(describe_hold("en", &load), "load 10.0 >= 9.0");
        assert_ne!(kind(&mem), kind(&load));
    }

    #[test]
    fn human_durations_are_short() {
        assert_eq!(human(5), "5s");
        assert_eq!(human(65), "1m05s");
        assert_eq!(human(3 * 3600 + 120), "3h02m");
    }

    #[test]
    fn a_job_may_run_until_the_earlier_of_its_hold_and_its_tasks_deadline() {
        let b = |deadline, max_run| Bounds { deadline, max_run };
        // No variable: a person's own run, never limited.
        assert_eq!(b(None, None).allowance(1000), None);
        assert_eq!(
            b(None, Some(3600)).allowance(1000),
            Some((Duration::from_secs(3600), Why::Hold))
        );
        assert_eq!(
            b(Some(1500), None).allowance(1000),
            Some((Duration::from_secs(500), Why::Deadline))
        );
        // Both: the earlier wins, and a tie is the hold (the limit the owner set on the slot).
        assert_eq!(
            b(Some(1500), Some(3600)).allowance(1000),
            Some((Duration::from_secs(500), Why::Deadline))
        );
        assert_eq!(
            b(Some(9000), Some(3600)).allowance(1000),
            Some((Duration::from_secs(3600), Why::Hold))
        );
        assert_eq!(
            b(Some(4600), Some(3600)).allowance(1000),
            Some((Duration::from_secs(3600), Why::Hold))
        );
        assert!(b(Some(1000), None).over(1000));
        assert!(!b(None, Some(1)).over(u64::MAX));
    }
}
