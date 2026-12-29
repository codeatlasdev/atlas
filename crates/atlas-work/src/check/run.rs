//! One check: resumed from its proof, or run (a heavy one in its turn of the machine's queue) with its output in a log.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use atlas_config::AffectedCheck;
use atlas_core::heavy::{self, Dir, Gates, Start, Ticket};
use atlas_core::sys::CommandExt;

use super::git::Repo;
use super::proof::Proofs;
use super::{Outcome, Status, output, secs};

/// The machine's queue of heavy jobs.
#[derive(Clone)]
pub struct Queue {
    pub dir: Dir,
    pub gates: Gates,
    pub slots: usize,
}

impl Queue {
    pub fn machine() -> Self {
        Self {
            dir: Dir::default_dir(),
            gates: Gates::from_env(),
            slots: heavy::slots(),
        }
    }

    /// Waits for a slot. `None` inside a heavy job already: queueing again would hold two and can deadlock.
    fn take(&self, check: &AffectedCheck, root: &Path) -> std::io::Result<Option<Ticket>> {
        if heavy::inside_job() {
            return Ok(None);
        }
        let project = atlas_core::project_root::resolve(root)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let mut ticket =
            self.dir
                .enqueue(&format!("check:{}", check.id), &check.run, root, &project)?;
        let mut asked = None::<Instant>;
        loop {
            let start = ticket.try_start(self.slots, |job, running| {
                let hold = self.gates.hold_now(&self.dir, job, running, self.slots)?;
                let waited = asked.get_or_insert_with(Instant::now).elapsed().as_secs();
                (!self.gates.gives_up(&hold, waited)).then_some(hold)
            })?;
            if start == Start::Started {
                return Ok(Some(ticket));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// What runs a command, beyond the tree: a toolchain update must not reuse a pass.
#[derive(Default)]
pub(super) struct Toolchains(Mutex<BTreeMap<&'static str, String>>);

impl Toolchains {
    fn of(&self, command: &str, root: &Path) -> String {
        const TOOLS: [(&[&str], &str, &str); 5] = [
            (&["cargo", "rustc"], "rustc", "-vV"),
            (&["bun", "bunx"], "bun", "--version"),
            (&["node", "npm", "npx", "pnpm", "yarn"], "node", "--version"),
            (&["go"], "go", "version"),
            (&["python", "python3", "pytest"], "python3", "--version"),
        ];
        let mut out = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
        let words: Vec<&str> = command
            .split(|c: char| c.is_whitespace() || ";&|()".contains(c))
            .collect();
        for (names, tool, flag) in TOOLS {
            if !words.iter().any(|w| names.contains(w)) {
                continue;
            }
            let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let version = known.entry(tool).or_insert_with(|| {
                std::process::Command::new(tool)
                    .arg(flag)
                    .current_dir(root)
                    .no_window()
                    .output()
                    .map_or_else(
                        |_| "none".into(),
                        |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
                    )
            });
            out.push(' ');
            out.push_str(version);
        }
        out
    }
}

pub(super) struct Context<'a> {
    pub repo: &'a Repo,
    pub root: &'a Path,
    pub proofs: &'a Proofs,
    pub tree: Option<&'a str>,
    pub base: &'a str,
    /// Take a fresh proof in place of running.
    pub reuse: bool,
    /// Run only light checks that write nothing, and cut them at this instant.
    pub light_until: Option<Instant>,
    pub queue: &'a Queue,
    pub toolchains: Toolchains,
}

/// The exit code, or 128 + the signal that ended it.
fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

/// The shell did not find the program.
fn not_found(exit: i32) -> bool {
    exit == 127 || (cfg!(windows) && exit == 9009)
}

fn cannot_run(mut o: Outcome, setup: Option<&str>, message: String) -> Outcome {
    o.status = Status::CannotRun;
    o.code = Some("check.cannot_run");
    o.message = Some(message);
    o.next = setup.map(str::to_string);
    o
}

/// The child's status, or `None` when `until` came first and its whole process tree was ended.
fn wait_until(
    child: &mut std::process::Child,
    until: Instant,
) -> std::io::Result<Option<ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= until {
            atlas_core::sys::kill_tree(child.id());
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs `command` to its end. What a queued job takes tells the queue what fits beside it next time.
fn wait_for(
    command: &mut std::process::Command,
    ticket: Option<Ticket>,
    until: Option<Instant>,
) -> std::io::Result<(Option<ExitStatus>, Option<Ticket>)> {
    let mut child = command.spawn()?;
    let Some(mut ticket) = ticket else {
        let status = match until {
            Some(until) => wait_until(&mut child, until)?,
            None => Some(child.wait()?),
        };
        return Ok((status, None));
    };
    let mut sampled = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((Some(status), Some(ticket)));
        }
        if sampled.elapsed() >= Duration::from_secs(2) {
            sampled = Instant::now();
            if let Some(bytes) = atlas_core::procs::tree_footprint(child.id()) {
                let _ = ticket.sample(bytes);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Context<'_> {
    pub(super) fn run(&self, check: &AffectedCheck, mut o: Outcome) -> Outcome {
        let setup = check.setup.as_deref();
        if let Some(missing) = check.needs.iter().find(|p| !self.root.join(p).exists()) {
            let message = format!("check '{}' needs {missing}, which is missing", check.id);
            return cannot_run(o, setup, message);
        }
        let key = self.tree.map(|tree| {
            let toolchain = self.toolchains.of(&check.run, self.root);
            Proofs::key(tree, self.base, &check.run, &toolchain)
        });
        if self.reuse
            && !check.volatile
            && let Some(by) = key.as_deref().and_then(|k| self.proofs.check(k))
        {
            o.status = Status::Resumed;
            o.proved_by = Some(by);
            return o;
        }
        if let Some(until) = self.light_until
            && (check.heavy || check.writes || Instant::now() >= until)
        {
            return o; // planned: not run
        }
        let o = self.execute(check, o);
        if let Some(key) = key {
            match o.status {
                Status::Failed => self.proofs.remove_check(&key),
                // Recorded at once, so a killed run resumes; only when the tree is still the one the check saw.
                Status::Passed if self.repo.tree().as_deref() == self.tree => {
                    self.proofs.record_check(&key, &check.id);
                }
                _ => {}
            }
        }
        o
    }

    /// Runs the command of `check` to its end, in the queue when it is heavy, its output in a log of its own.
    fn execute(&self, check: &AffectedCheck, mut o: Outcome) -> Outcome {
        let setup = check.setup.as_deref();
        let logs = self.repo.git_dir.join("atlas-check");
        let log = logs.join(format!("{}.log", check.id));
        let files = std::fs::create_dir_all(&logs)
            .and_then(|()| File::create(&log))
            .and_then(|f| Ok((f.try_clone()?, f)));
        let (out, err) = match files {
            Ok(f) => f,
            Err(e) => {
                return cannot_run(o, None, format!("cannot write {}: {e}", log.display()));
            }
        };
        o.log = Some(log.to_string_lossy().into_owned());
        let queued = Instant::now();
        let ticket = if check.heavy {
            match self.queue.take(check, self.root) {
                Ok(t) => t,
                Err(e) => return cannot_run(o, None, format!("cannot join the heavy queue: {e}")),
            }
        } else {
            None
        };
        if check.heavy {
            o.waited = secs(queued);
        }
        let mut command = atlas_core::sys::shell(&check.run);
        command
            .current_dir(self.root)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .no_window();
        if check.heavy {
            command.envs(heavy::job_env_now(self.queue.slots));
        }
        // Its own group, so that cutting it ends what it started too.
        #[cfg(unix)]
        if self.light_until.is_some() {
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
        }
        let started = Instant::now();
        let status = wait_for(&mut command, ticket, self.light_until);
        o.seconds = secs(started);
        let (status, ticket) = match status {
            Ok((Some(s), t)) => (s, t),
            Ok((None, _)) => {
                o.code = Some("check.budget");
                return o;
            }
            Err(e) => return cannot_run(o, setup, format!("cannot start '{}': {e}", check.run)),
        };
        let exit = exit_code(status);
        o.exit = Some(exit);
        if let Some(t) = ticket {
            t.finish((exit == 0).then(|| started.elapsed().as_secs()));
        }
        if exit != 0 {
            o.tail = output::tail(&log);
            if not_found(exit) {
                let message = format!(
                    "check '{}' cannot run here: a command was not found",
                    check.id
                );
                return cannot_run(o, setup, message);
            }
            o.status = Status::Failed;
            o.code = Some("check.failed");
            o.message = Some(format!("check '{}' failed with exit {exit}", check.id));
        } else {
            o.status = Status::Passed;
            // Said, not failed: a wall clock on a loaded machine says nothing about the code.
            if let Some(budget) = check.budget.filter(|b| o.seconds > *b as f64) {
                o.code = Some("check.over_budget");
                o.message = Some(format!(
                    "check '{}' took {:.1}s, over its budget of {budget}s",
                    check.id, o.seconds
                ));
                o.slowest = output::slowest(&log);
            }
        }
        o
    }
}
