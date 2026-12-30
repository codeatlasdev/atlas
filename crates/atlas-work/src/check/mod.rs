//! `atlas work check`: run what a change reaches and prove the exact tree. The list of checks is `affected.checks` of the
//! project's `atlas.yaml` (read alone, so what a proof covers is in the tree it proves); a path none of them knows runs
//! all of them.

mod affected;
pub(crate) mod git;
mod output;
mod proof;
mod run;
mod suggest;
// The fake checks are `sh` lines.
#[cfg(all(test, unix))]
mod tests;

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use atlas_config::{AffectedConfig, AnsweredCheck};
use serde::Serialize;

pub use affected::affected;
pub(crate) use git::Repo;
pub use output::Slow;
pub use run::Queue;

/// Whether `tree` of the clone holding `root` has a whole proof that still counts.
pub fn proven(root: &Path, tree: &str) -> bool {
    Repo::open(root).is_ok_and(|repo| proven_in(&repo, tree))
}

pub(crate) fn proven_in(repo: &Repo, tree: &str) -> bool {
    proof::Proofs::new(repo).gate_is_fresh(tree)
}

/// A whole run of one tree: who ran it, when, and whether it still counts.
#[derive(Debug, Clone, Serialize)]
pub struct Proven {
    pub at: String,
    pub by: String,
    pub fresh: bool,
}

/// The proof of each of `trees` in the clone holding `root`, in their order.
pub fn proofs(root: &std::path::Path, trees: &[&str]) -> Vec<Option<Proven>> {
    let proofs = git::Repo::open(root).ok().map(|r| proof::Proofs::new(&r));
    trees
        .iter()
        .map(|tree| {
            let by = proofs.as_ref()?.gate(tree)?;
            Some(Proven {
                fresh: by.fresh(),
                at: by.at,
                by: by.by,
            })
        })
        .collect()
}

/// What to run and where.
pub struct Request<'a> {
    /// The folder of the project's `atlas.yaml`.
    pub root: &'a Path,
    pub base: Option<&'a str>,
    pub all: bool,
    /// Run just these ids (empty: the ones the change reaches).
    pub only: &'a [String],
    pub resume: bool,
    pub dry_run: bool,
    /// A machine that proves everything itself (CI) never resumes: a proof is a file anyone on it can write.
    pub ci: bool,
    /// A stop hook's run: only light checks that change nothing, cut at this instant. What it does not run is
    /// reported as [`Status::Planned`] and the tree is not proven.
    pub light_until: Option<Instant>,
    pub queue: Queue,
    /// Called with the id of each check as it starts, from the thread that runs it.
    pub on_start: &'a (dyn Fn(&str) + Sync),
    /// Called as each check ends, from the thread that ran it.
    pub on_done: &'a (dyn Fn(&Outcome) + Sync),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// `--dry-run`: would run.
    Planned,
    Passed,
    /// Passed on these bytes before, not repeated.
    Resumed,
    Failed,
    /// This machine cannot run it: says nothing about the code.
    CannotRun,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub id: String,
    pub command: String,
    pub status: Status,
    pub code: Option<&'static str>,
    pub message: Option<String>,
    pub exit: Option<i32>,
    pub seconds: f64,
    /// Seconds in the heavy queue, not counted in `seconds`.
    pub waited: f64,
    pub budget: Option<u64>,
    /// The changed files that reach it, or why everything runs.
    pub why: Vec<String>,
    /// The whole output.
    pub log: Option<String>,
    /// Runs only this one again.
    pub rerun: String,
    /// The setup command of a check that cannot run.
    pub next: Option<String>,
    /// The last lines of the output of one that did not pass.
    pub tail: Option<String>,
    /// The slowest tests of one over its budget.
    pub slowest: Vec<Slow>,
    /// The worktree that proved a resumed one, and when.
    pub proved_by: Option<proof::By>,
    /// The failure is on the board of the repository: it still fails.
    pub known: Option<Known>,
}

/// A failure somebody recorded with `atlas work known`.
#[derive(Debug, Clone, Serialize)]
pub struct Known {
    /// `2026-12-29 14:05`, this computer's time.
    pub since: String,
    pub why: String,
    pub issue: Option<u64>,
    pub by: crate::board::By,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub ok: bool,
    pub code: Option<&'static str>,
    pub message: Option<String>,
    /// A command that can be pasted.
    pub next: Option<String>,
    /// The commit the change was measured from; null: every check ran.
    pub base: Option<String>,
    /// Why every check is reached, when not by its own globs.
    pub everything: Option<String>,
    pub tree: Option<String>,
    /// Whether the tree has a whole proof after this run.
    pub proved: bool,
    pub seconds: f64,
    pub checks: Vec<Outcome>,
    /// The `affected.checks` to add, when the project declares none.
    pub example: Option<String>,
    /// Why the board could not be asked about a failure: the known ones are of the last copy.
    pub board_unread: Option<String>,
}

impl Report {
    /// A run that never started. Boxed: it is the error of the steps before one.
    fn refuse(code: &'static str, message: impl Into<String>, next: Option<String>) -> Box<Self> {
        Box::new(Self {
            code: Some(code),
            message: Some(message.into()),
            next,
            ..Self::default()
        })
    }
}

fn command(block: &AffectedConfig) -> Option<&str> {
    block.command.as_deref().filter(|c| !c.trim().is_empty())
}

fn not_declared(root: &Path) -> Box<Report> {
    let mut r = Report::refuse(
        "check.not_declared",
        "atlas.yaml declares no affected.checks",
        None,
    );
    r.example = Some(suggest::example(root));
    r
}

/// The checks `affected.command` chose for `files`, when it answers with any. It is told `--all` when everything is
/// reached for a reason it cannot see in the files.
fn computed(
    root: &Path,
    cmd: &str,
    files: &[String],
    everything: bool,
) -> Result<Option<Vec<AnsweredCheck>>, Box<Report>> {
    let bad = |m: String| Report::refuse("check.bad_config", m, None);
    let line = if everything {
        format!("{cmd} --all")
    } else {
        cmd.to_string()
    };
    let out = atlas_core::affected::command_output(&line, root, files).map_err(bad)?;
    let answer = serde_json::from_slice(&out)
        .map_err(|e| bad(format!("the affected command `{cmd}` must print JSON: {e}")))?;
    atlas_config::answered_checks(&answer).map_err(|e| bad(format!("affected.command: {e}")))
}

/// `affected:` of the project's atlas.yaml, or why there are no checks to run.
fn declared(root: &Path) -> Result<AffectedConfig, Box<Report>> {
    let bad = |m: String| Report::refuse("check.bad_config", m, Some("atlas config check".into()));
    let yaml = match std::fs::read_to_string(root.join("atlas.yaml")) {
        Ok(y) => y,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(bad(format!("atlas.yaml cannot be read: {e}"))),
    };
    let block = if yaml.is_empty() {
        None
    } else {
        atlas_config::affected_of(&yaml).map_err(|e| bad(format!("{e:#}")))?
    };
    let Some(block) = block.filter(|a| !a.checks.is_empty() || command(a).is_some()) else {
        return Err(not_declared(root));
    };
    if let Some(p) = atlas_config::affected_check_problems(&block).first() {
        return Err(bad(format!("{}: {}", p.path, p.message)));
    }
    Ok(block)
}

/// What the change reaches: the chosen checks with why, the base, and why everything runs.
struct Plan {
    checks: Vec<AnsweredCheck>,
    base: Option<String>,
    everything: Option<String>,
    /// A known base and no changed file: nothing to run and nothing proven.
    unchanged: bool,
}

fn plan(
    req: &Request,
    block: AffectedConfig,
    merge_base: Result<String, String>,
) -> Result<Plan, Box<Report>> {
    let invalid = |m: String| Report::refuse("check.not_a_repository", m, None);
    let base = match merge_base {
        Ok(b) => Some(b),
        Err(e) if req.base.is_some() => {
            return Err(Report::refuse("check.no_base", e, None));
        }
        Err(_) => None,
    };
    let mut files = Vec::new();
    let mut everything = if req.all {
        Some("--all".to_string())
    } else if let Some(base) = &base {
        let (inside, outside) = git::changed(req.root, base).map_err(invalid)?;
        files = inside;
        outside.map(|f| format!("{f} is outside the project"))
    } else {
        Some("no origin/main, main or master to diff against".to_string())
    };
    let answered = match command(&block) {
        Some(cmd) => computed(req.root, cmd, &files, everything.is_some())?,
        None => None,
    };
    let mut checks = match answered {
        Some(_) if !block.checks.is_empty() => {
            return Err(Report::refuse(
                "check.bad_config",
                "affected.checks and the `checks` of affected.command are both declared: keep one",
                Some("atlas config check".into()),
            ));
        }
        Some(checks) => checks,
        None if block.checks.is_empty() => return Err(not_declared(req.root)),
        None => {
            let rules = block.declared();
            let reach = atlas_core::affected::reach(&rules.checks, &rules.ignore, &files)
                .map_err(invalid)?;
            if everything.is_none() {
                everything = reach
                    .unknown
                    .as_ref()
                    .map(|f| format!("{f} matches no check"));
            }
            block
                .checks
                .into_iter()
                .enumerate()
                .filter(|(i, c)| {
                    everything.is_some() || req.only.contains(&c.id) || reach.reaches(*i)
                })
                .map(|(i, c)| {
                    let why = match &everything {
                        Some(why) => vec![why.clone()],
                        None => reach.hits[i].clone(),
                    };
                    (c, why)
                })
                .collect()
        }
    };
    if let Some(id) = req
        .only
        .iter()
        .find(|id| !checks.iter().any(|(c, _)| &c.id == *id))
    {
        let ids: Vec<&str> = checks.iter().map(|(c, _)| c.id.as_str()).collect();
        return Err(Report::refuse(
            "check.unknown_id",
            format!("no check '{id}' (there are: {})", ids.join(", ")),
            Some("atlas work check --dry-run --all".into()),
        ));
    }
    if !req.only.is_empty() {
        checks.retain(|(c, _)| req.only.contains(&c.id));
    }
    Ok(Plan {
        checks,
        unchanged: !req.all && base.is_some() && files.is_empty() && everything.is_none(),
        base: if req.all { None } else { base },
        everything,
    })
}

fn secs(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 1000.0).round() / 1000.0
}

/// Runs the checks of `req`, also after one failed, and records what it proves.
pub fn check(req: &Request) -> Report {
    let started = Instant::now();
    let mut report = run_checks(req).unwrap_or_else(|refusal| *refusal);
    report.seconds = secs(started);
    report
}

fn run_checks(req: &Request) -> Result<Report, Box<Report>> {
    let repo =
        git::Repo::open(req.root).map_err(|e| Report::refuse("check.not_a_repository", e, None))?;
    let block = declared(req.root)?;
    // The diff base is part of every proof, also with --all: a check may judge the files changed since it.
    let merge_base = git::merge_base(req.root, req.base);
    let key_base = merge_base.clone().unwrap_or_default();
    let plan = plan(req, block, merge_base)?;
    let tree = repo.tree();
    let mut report = Report {
        ok: true,
        base: plan.base.clone(),
        everything: plan.everything.clone(),
        tree: tree.clone(),
        ..Report::default()
    };
    // The same scope as this run: a computed list may give another command for another one.
    let mut again = String::from("atlas work check");
    if let Some(b) = req.base {
        again.push_str(&format!(" --base {}", atlas_core::heavy::sh_quote(b)));
    }
    if req.all {
        again.push_str(" --all");
    }
    let planned = planned_of(&plan.checks, &again);
    if req.dry_run {
        report.checks = planned;
        return Ok(report);
    }

    let proofs = proof::Proofs::new(&repo);
    // A plain run repeats nothing only when the whole tree is already proven: after a failure it runs everything.
    let reuse = !req.ci
        && req.only.is_empty()
        && (req.resume || (!req.all && tree.as_deref().is_some_and(|t| proofs.gate_is_fresh(t))));
    let ctx = run::Context {
        repo: &repo,
        root: req.root,
        proofs: &proofs,
        tree: tree.as_deref(),
        base: &key_base,
        reuse,
        light_until: req.light_until,
        queue: &req.queue,
        toolchains: run::Toolchains::default(),
    };
    let done: Vec<Mutex<Option<Outcome>>> = planned.iter().map(|_| Mutex::new(None)).collect();
    // Asked only once something failed: a run that passes never reads the board.
    let board = std::sync::OnceLock::new();
    let one = |i: usize| {
        (req.on_start)(&plan.checks[i].0.id);
        let mut outcome = ctx.run(&plan.checks[i].0, planned[i].clone());
        if outcome.status == Status::Failed {
            let (board, _) = board.get_or_init(|| read_board(&repo.top, req.light_until.is_none()));
            outcome.known = known_of(board, &outcome);
        }
        (req.on_done)(&outcome);
        *done[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
    };
    let (writing, rest): (Vec<usize>, Vec<usize>) =
        (0..planned.len()).partition(|&i| plan.checks[i].0.writes);
    let (heavy, light): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&i| plan.checks[i].0.heavy);
    let next = AtomicUsize::new(0);
    let cap = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8));
    std::thread::scope(|s| {
        for _ in 0..cap.min(light.len()) {
            s.spawn(|| {
                while let Some(&i) = light.get(next.fetch_add(1, Ordering::Relaxed)) {
                    one(i);
                }
            });
        }
        // One heavy check at a time: each may take a whole slot of the machine.
        heavy.iter().for_each(|&i| one(i));
    });
    // What changes the tree starts after everything that reads it, one at a time.
    writing.iter().for_each(|&i| one(i));
    report.board_unread = board.into_inner().and_then(|(_, unread)| unread);
    report.checks = done
        .into_iter()
        .filter_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect();
    conclude(req, &repo, &proofs, plan.unchanged, &mut report);
    Ok(report)
}

/// The checks of a plan before any of them runs; `again` runs the same scope.
fn planned_of(checks: &[AnsweredCheck], again: &str) -> Vec<Outcome> {
    checks
        .iter()
        .map(|(c, why)| Outcome {
            id: c.id.clone(),
            command: c.run.clone(),
            status: Status::Planned,
            code: None,
            message: None,
            exit: None,
            seconds: 0.0,
            waited: 0.0,
            budget: c.budget,
            why: why.clone(),
            log: None,
            rerun: format!("{again} --only {}", c.id),
            next: None,
            tail: None,
            slowest: Vec::new(),
            proved_by: None,
            known: None,
        })
        .collect()
}

/// The board and why it is not fresh. A stop hook (`ask: false`) has no time for the network.
fn read_board(dir: &Path, ask: bool) -> (crate::board::Board, Option<String>) {
    let unread = ask
        .then(|| crate::board::Refresh::start(dir).wait(std::time::Duration::from_secs(5)))
        .flatten();
    match crate::board::read(dir) {
        Ok(board) => (board, unread),
        Err(e) => (crate::board::Board::default(), Some(e)),
    }
}

fn known_of(board: &crate::board::Board, o: &Outcome) -> Option<Known> {
    let output = o.tail.as_deref().unwrap_or_default();
    let e = board.known(crate::board::now(), &o.id, output)?;
    Some(Known {
        since: crate::board::date(e.at),
        why: e.why.clone(),
        issue: e.issue,
        by: e.by.clone(),
    })
}

/// The verdict of the run and the proof of the whole tree it leaves, takes back or does not touch.
fn conclude(
    req: &Request,
    repo: &git::Repo,
    proofs: &proof::Proofs,
    unchanged: bool,
    report: &mut Report,
) {
    let failed = report.checks.iter().find(|c| c.status == Status::Failed);
    let cannot = report.checks.iter().find(|c| c.status == Status::CannotRun);
    if let Some(c) = failed {
        report.ok = false;
        report.code = c.code;
        report.message = c.message.clone();
        report.next = Some(c.rerun.clone());
        if let Some(tree) = &report.tree {
            proofs.remove_gate(tree);
        }
        return;
    }
    if let Some(c) = cannot {
        report.ok = false;
        report.code = c.code;
        report.message = c.message.clone();
        report.next = c.next.clone();
        return;
    }
    let Some(tree) = report.tree.clone() else {
        return;
    };
    let ran = report.checks.iter().any(|c| c.status == Status::Passed);
    if ran && repo.tree().as_ref() != Some(&tree) {
        report.ok = false;
        report.code = Some("check.tree_changed");
        report.message =
            Some("the work tree changed while the checks ran: nothing is proven".into());
        report.next = Some("atlas work check".into());
        return;
    }
    let unrun = report.checks.iter().any(|c| c.status == Status::Planned);
    if !req.only.is_empty() || unchanged || unrun {
        return;
    }
    if !ran && proofs.gate_is_fresh(&tree) {
        report.proved = true;
        return;
    }
    let id = if req.all {
        "atlas work check --all"
    } else {
        "atlas work check"
    };
    match proofs.record_gate(&tree, id, report.base.as_deref()) {
        Ok(()) => report.proved = true,
        Err(e) => {
            report.ok = false;
            report.code = Some("check.proof_not_written");
            report.message = Some(format!(
                "the checks passed but the proof was not written: {e}"
            ));
            report.next = Some("atlas work check --resume".into());
        }
    }
}
