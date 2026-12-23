//! The value report: what a crew did in a window, from what hostd recorded and nothing else (`crew_value`; the digest is
//! its text, see [`super::text`]).
//!
//! **Absent means unmeasured.** A figure appears only when the record it comes from holds it exactly: a crewmate whose
//! engine reports no usage has no `spend`, a task with no start time is counted in `elapsed.unknown`, an approval file
//! that lost its oldest lines says `partial` and from when. What a report never claims is listed in [`NOT_MEASURED`].
//!
//! Sources, each read once per crewmate: the task log (`tasks.jsonl`), the usage records (`usage.jsonl`), the approval
//! records (`approvals.jsonl`) and the audit (`trigger_skipped`, `task_dropped`, `budget_reached`).

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use super::scope::{self, Refused, Scope};
use crate::crew::approval_records;
use crate::crew::audit::{Audit, Query};
use crate::crew::store::{CrewStore, Crewmate, Outcome, TaskState, jsonl};

/// The shape of the report: `version` of the JSON.
pub(crate) const VERSION: u32 = 1;
/// What a value report never says, whatever the data holds.
pub(crate) const NOT_MEASURED: [&str; 2] = ["time_saved", "value_usd"];
/// Named by the report when pull request states were not looked up.
pub(crate) const PR_STATE_UNCHECKED: &str = "pr_merged_without_lookup";
/// How many failed tasks a report lists; `failed_more` counts the rest.
pub(crate) const FAILED_LISTED: usize = 5;
/// A failed task's error, cut to this many characters.
const ERROR_CHARS: usize = 80;
/// An approval file larger than this may have been cut before cuts were marked (it is cut back at 1 MiB, to half).
const UNMARKED_CUT_BYTES: u64 = 512 * 1024;

/// The span a report covers: `[from, until)` in unix seconds.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Window {
    pub from: u64,
    pub until: u64,
    /// The zone the digest's schedule is read in, for the words a client writes about the span.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    /// The window was longer than a digest covers and begins later than the schedule says.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub(crate) struct Counts {
    pub done: u32,
    pub quiet: u32,
    pub failed: u32,
    pub cancelled: u32,
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.done += o.done;
        self.quiet += o.quiet;
        self.failed += o.failed;
        self.cancelled += o.cancelled;
    }

    pub(crate) fn total(&self) -> u32 {
        self.done + self.quiet + self.failed + self.cancelled
    }
}

/// Tasks that are not finished when the report is made, whatever its window.
#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Now {
    pub in_progress: u32,
    pub parked: u32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Failed {
    pub crewmate_id: String,
    pub crewmate: String,
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// What the task said, cut and with the crewmate's secrets taken out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The GitHub issue or pull request the task answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip)]
    finished_at: u64,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct TaskSection {
    #[serde(flatten)]
    pub counts: Counts,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub by_source: BTreeMap<String, u32>,
    pub now: Now,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed_list: Vec<Failed>,
    #[serde(skip_serializing_if = "is_zero")]
    pub failed_more: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct NeedsNow {
    pub count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oldest_age_s: Option<u64>,
    pub by_kind: BTreeMap<String, u32>,
    /// Only the parked cards of the task logs were counted: held calls and questions live in the running daemon.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

/// How the calls held for a person in the window ended.
#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Decided {
    pub asked: u32,
    pub person: u32,
    pub policy: u32,
    pub system: u32,
    pub expired: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub median_wait_s: Option<u64>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct NeedsYou {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<NeedsNow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<Decided>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Pr {
    pub url: String,
    pub crewmate_id: String,
    pub task_id: String,
    /// `merged`, `closed`, `open` or `unknown`; only a lookup says more ([`super::pr`]).
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<u64>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Gate {
    pub passed: u32,
    pub failed: u32,
    pub not_run: u32,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Work {
    pub prs_opened: Vec<Pr>,
    pub files_changed: u32,
    pub additions: u32,
    pub deletions: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate: Option<Gate>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Tokens {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
}

/// What the engines reported for the turns of the window. `usd` covers `usd_turns` of `turns`: an engine that reports
/// no cost adds none, so the figure is never presented as the whole.
#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Spend {
    pub tokens: Tokens,
    pub turns: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub usd_turns: u32,
}

impl Spend {
    fn add_record(&mut self, r: &Value) {
        fn plus(a: &mut Option<u64>, v: &Value) {
            if let Some(n) = v.as_u64() {
                *a = Some(a.unwrap_or(0) + n);
            }
        }
        plus(&mut self.tokens.input, &r["input_tokens"]);
        plus(&mut self.tokens.output, &r["output_tokens"]);
        plus(&mut self.tokens.cache_read, &r["cache_read"]);
        plus(&mut self.tokens.cache_write, &r["cache_write"]);
        self.turns += 1;
        if let Some(c) = r["cost_usd"].as_f64() {
            self.usd = Some(self.usd.unwrap_or(0.0) + c);
            self.usd_turns += 1;
        }
    }

    fn add(&mut self, o: &Spend) {
        fn plus(a: &mut Option<u64>, b: Option<u64>) {
            if let Some(n) = b {
                *a = Some(a.unwrap_or(0) + n);
            }
        }
        plus(&mut self.tokens.input, o.tokens.input);
        plus(&mut self.tokens.output, o.tokens.output);
        plus(&mut self.tokens.cache_read, o.tokens.cache_read);
        plus(&mut self.tokens.cache_write, o.tokens.cache_write);
        self.turns += o.turns;
        if let Some(c) = o.usd {
            self.usd = Some(self.usd.unwrap_or(0.0) + c);
        }
        self.usd_turns += o.usd_turns;
    }
}

/// Time of the tasks that ended `done` or `failed` in the window. `elapsed` is `finished_at - started_at`: it runs
/// from the last start, and includes every wait. `waits` takes the waits for a person out, for the tasks whose waits
/// were counted (`Task::waited_s`); it still includes the wait for a delegated task.
#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Elapsed {
    pub tasks: u32,
    pub sum_s: u64,
    pub median_s: u64,
    pub max_s: u64,
    /// Tasks with no start time: not in the sums.
    #[serde(skip_serializing_if = "is_zero")]
    pub unknown: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waits: Option<Waits>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Waits {
    /// Tasks whose waits were counted; the other tasks of `elapsed` are in neither number below.
    pub tasks: u32,
    pub waited_s: u64,
    pub work_s: u64,
}

#[derive(Debug, Default, Clone, Serialize)]
pub(crate) struct Skipped {
    /// Automatic starts the gate skipped, by reason (`rate`, `cooldown`, `budget`, `duplicate`, ...).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub by_reason: BTreeMap<String, u32>,
    #[serde(skip_serializing_if = "is_zero")]
    pub dropped: u32,
    #[serde(skip_serializing_if = "is_zero")]
    pub budget_stops: u32,
}

impl Skipped {
    fn is_empty(&self) -> bool {
        self.by_reason.is_empty() && self.dropped == 0 && self.budget_stops == 0
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Row {
    pub crewmate_id: String,
    pub name: String,
    #[serde(flatten)]
    pub counts: Counts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spend: Option<Spend>,
}

/// Where a section's numbers come from, and whether the source still holds the whole window.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Basis {
    pub source: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// When `partial`: the first moment the source covers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered_from: Option<u64>,
}

impl Basis {
    fn whole(source: &'static str) -> Basis {
        Basis {
            source,
            partial: false,
            covered_from: None,
        }
    }

    /// `from` is where the source begins when it begins after the window did; the latest of those across crewmates.
    fn widen(&mut self, from: Option<u64>) {
        if let Some(f) = from {
            self.partial = true;
            self.covered_from = Some(self.covered_from.map_or(f, |c| c.max(f)));
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Report {
    pub version: u32,
    pub generated_at: u64,
    /// Made by the running daemon: held calls and questions are known. Offline, from the files, they are not.
    pub live: bool,
    pub scope: Scope,
    pub window: Window,
    pub tasks: TaskSection,
    pub needs_you: NeedsYou,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spend: Option<Spend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed: Option<Elapsed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Skipped>,
    pub rows: Vec<Row>,
    pub basis: BTreeMap<&'static str, Basis>,
    pub not_measured: Vec<&'static str>,
}

/// What a report is made from.
pub(crate) struct Inputs<'a> {
    pub store: &'a CrewStore,
    pub audit: &'a Audit,
    pub now: u64,
    /// `crew_attention`'s entries when the daemon makes the report.
    pub attention: Option<&'a [Value]>,
}

/// One crewmate's task log, counted.
#[derive(Default)]
struct PerCrewmate {
    counts: Counts,
    by_source: BTreeMap<String, u32>,
    now: Now,
    failed: Vec<Failed>,
    prs: Vec<Pr>,
    files: u32,
    additions: u32,
    deletions: u32,
    gate: Gate,
    gated: bool,
    reviewed: bool,
    elapsed: Vec<u64>,
    unknown: u32,
    waits: Waits,
}

fn github_url(repo: &str, number: u64) -> Option<String> {
    let ok = repo.split('/').count() == 2
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
    // GitHub redirects /issues/<n> to /pull/<n> for a pull request.
    ok.then(|| format!("https://github.com/{repo}/issues/{number}"))
}

fn scan(store: &CrewStore, c: &Crewmate, w: &Window) -> PerCrewmate {
    let mut p = PerCrewmate::default();
    store.scan_tasks(&c.id, |t| {
        match t.state {
            TaskState::Queued | TaskState::Running => p.now.in_progress += 1,
            TaskState::WaitingAction => p.now.parked += 1,
            _ => {}
        }
        let Some(fin) = t
            .finished_at
            .filter(|f| (w.from..w.until).contains(f))
            .filter(|_| {
                matches!(
                    t.state,
                    TaskState::Done | TaskState::Failed | TaskState::Cancelled
                )
            })
        else {
            return;
        };
        match (t.state, t.outcome) {
            (TaskState::Done, Some(Outcome::Quiet)) => p.counts.quiet += 1,
            (TaskState::Done, _) => p.counts.done += 1,
            (TaskState::Failed, _) => p.counts.failed += 1,
            _ => p.counts.cancelled += 1,
        }
        *p.by_source
            .entry(t.source.chars().take(32).collect())
            .or_default() += 1;
        if t.state == TaskState::Failed {
            p.failed.push(Failed {
                crewmate_id: c.id.clone(),
                crewmate: c.name.clone(),
                task_id: t.id.clone(),
                error_code: t.error_code.clone(),
                error: t.error.clone(),
                url: t
                    .origin
                    .as_ref()
                    .and_then(|o| github_url(&o.repo, o.number?)),
                finished_at: fin,
            });
        }
        if matches!(t.state, TaskState::Done | TaskState::Failed) {
            match t.started_at.filter(|s| *s <= fin) {
                Some(s) => {
                    let elapsed = fin - s;
                    p.elapsed.push(elapsed);
                    if let Some(waited) = t.waited_s {
                        let waited = waited.min(elapsed);
                        p.waits.tasks += 1;
                        p.waits.waited_s += waited;
                        p.waits.work_s += elapsed - waited;
                    }
                }
                None => p.unknown += 1,
            }
        }
        if let Some(r) = &t.review {
            p.reviewed = true;
            p.files += r.files_total;
            p.additions += r.additions;
            p.deletions += r.deletions;
            if let Some(g) = &r.gate {
                p.gated = true;
                match (g.ran, g.exit_code) {
                    (false, _) => p.gate.not_run += 1,
                    (true, Some(0)) => p.gate.passed += 1,
                    (true, _) => p.gate.failed += 1,
                }
            }
            if let Some(url) = &r.pr_url {
                p.prs.push(Pr {
                    url: url.clone(),
                    crewmate_id: c.id.clone(),
                    task_id: t.id.clone(),
                    state: "unknown".into(),
                    checked_at: None,
                });
            }
        }
    });
    p
}

/// The usage records of `c` in the window, added up; `None` when the engine recorded none (a terminal agent, or a
/// crewmate that took no turn).
fn spend(store: &CrewStore, c: &Crewmate, w: &Window) -> Option<Spend> {
    let mut s = Spend::default();
    for r in store.read_usage(Some(&c.id), w.from) {
        if r["ts"].as_u64().is_some_and(|ts| ts < w.until) {
            s.add_record(&r);
        }
    }
    (s.turns > 0).then_some(s)
}

/// The held calls of `c` that ended in the window, and from when the file covers it when it does not cover all of it.
fn approvals(
    store: &CrewStore,
    c: &Crewmate,
    w: &Window,
    waits: &mut Vec<u64>,
) -> (Decided, Option<u64>) {
    let path = store.crewmate_dir(&c.id).join(approval_records::FILE);
    let lines: Vec<Value> = jsonl::read_lines(&path)
        .iter()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let cut = lines
        .first()
        .is_some_and(|l| l["event"] == approval_records::CUT);
    let first = lines
        .iter()
        .filter(|l| l["event"] != approval_records::CUT)
        .filter_map(|l| l["created_at"].as_u64())
        .min();
    // tree-access: size of hostd's own approvals.jsonl in the crew store, never a crewmate's tree
    let possibly_cut = cut || std::fs::metadata(&path).is_ok_and(|m| m.len() > UNMARKED_CUT_BYTES);
    let covered_from = first.filter(|f| possibly_cut && *f > w.from);
    let mut d = Decided::default();
    for l in &lines {
        let in_window = |k: &str| {
            l[k].as_u64()
                .is_some_and(|t| (w.from..w.until).contains(&t))
        };
        match l["event"].as_str() {
            Some("asked") if in_window("created_at") => d.asked += 1,
            Some("decided") if in_window("decided_at") => match l["decided_by"]["kind"].as_str() {
                Some("person") => {
                    d.person += 1;
                    if let (Some(a), Some(b)) = (l["created_at"].as_u64(), l["decided_at"].as_u64())
                    {
                        waits.push(b.saturating_sub(a));
                    }
                }
                Some("policy") => d.policy += 1,
                Some("timeout") => d.expired += 1,
                _ => d.system += 1,
            },
            Some("expired") if in_window("decided_at") => d.expired += 1,
            _ => {}
        }
    }
    (d, covered_from)
}

/// The skipped starts, drops and budget stops of `c` in the window, from the audit, and from when the readable audit
/// covers it when it does not cover all of it.
fn skipped(audit: &Audit, c: &Crewmate, w: &Window, out: &mut Skipped) -> Option<u64> {
    let read = |kind: &str| {
        audit
            .read(
                Some(&c.id),
                &Query {
                    since: Some(w.from),
                    limit: usize::MAX,
                    kind: Some(kind.into()),
                },
            )
            .into_iter()
            .filter(|e| e["ts"].as_u64().is_some_and(|t| t < w.until))
    };
    for e in read("trigger_skipped") {
        let reason = e["reason"]
            .as_str()
            .unwrap_or("other")
            .chars()
            .take(24)
            .collect();
        *out.by_reason.entry(reason).or_default() += 1;
    }
    out.dropped += read("task_dropped").count() as u32;
    out.budget_stops += read("budget_reached").count() as u32;
    // `seq` above 1 on the oldest readable line: older lines were archived or dropped.
    audit
        .oldest(Some(&c.id))
        .filter(|(seq, ts)| *seq > 1 && *ts > w.from)
        .map(|(_, ts)| ts)
}

fn median(v: &mut [u64]) -> u64 {
    v.sort_unstable();
    match v.len() {
        0 => 0,
        n => v[n / 2],
    }
}

/// Make the report of `scope` over `window`. Everything is read from the files; the pull request states are left
/// `unknown` for [`super::pr::look_up`] to fill.
pub(crate) fn collect(inp: &Inputs, scope: &Scope, window: Window) -> Result<Report, Refused> {
    let crewmates = scope::members(inp.store, scope)?;
    let ids: HashSet<&str> = crewmates.iter().map(|c| c.id.as_str()).collect();
    let mut tasks = TaskSection::default();
    let mut rows = vec![];
    let mut work = Work::default();
    let mut reviewed = false;
    let mut gate = Gate::default();
    let mut gated = false;
    let mut elapsed = vec![];
    let mut unknown = 0;
    let mut waits = Waits::default();
    let mut decided = Decided::default();
    let mut person_waits = vec![];
    let mut spend_all = Spend::default();
    let mut skipped_all = Skipped::default();
    let mut basis: BTreeMap<&'static str, Basis> = BTreeMap::from([
        ("tasks", Basis::whole("tasks.jsonl")),
        ("usage", Basis::whole("usage.jsonl")),
        ("approvals", Basis::whole("approvals.jsonl")),
        ("audit", Basis::whole("audit.jsonl")),
    ]);
    let mut parked = 0;
    for c in &crewmates {
        let p = scan(inp.store, c, &window);
        tasks.counts.add(&p.counts);
        for (k, n) in p.by_source {
            *tasks.by_source.entry(k).or_default() += n;
        }
        tasks.now.in_progress += p.now.in_progress;
        parked += p.now.parked;
        tasks.failed_list.extend(p.failed);
        work.prs_opened.extend(p.prs);
        work.files_changed += p.files;
        work.additions += p.additions;
        work.deletions += p.deletions;
        reviewed |= p.reviewed;
        gated |= p.gated;
        gate.passed += p.gate.passed;
        gate.failed += p.gate.failed;
        gate.not_run += p.gate.not_run;
        elapsed.extend(p.elapsed);
        unknown += p.unknown;
        waits.tasks += p.waits.tasks;
        waits.waited_s += p.waits.waited_s;
        waits.work_s += p.waits.work_s;

        let (d, from) = approvals(inp.store, c, &window, &mut person_waits);
        decided.asked += d.asked;
        decided.person += d.person;
        decided.policy += d.policy;
        decided.system += d.system;
        decided.expired += d.expired;
        if let Some(b) = basis.get_mut("approvals") {
            b.widen(from);
        }

        let from = skipped(inp.audit, c, &window, &mut skipped_all);
        if let Some(b) = basis.get_mut("audit") {
            b.widen(from);
        }

        let s = spend(inp.store, c, &window);
        if let Some(s) = &s {
            spend_all.add(s);
        }
        if p.counts.total() > 0 || s.is_some() || p.now.in_progress > 0 {
            rows.push(Row {
                crewmate_id: c.id.clone(),
                name: c.name.clone(),
                counts: p.counts,
                spend: s,
            });
        }
    }
    // The store lists crewmates by id (random): a stable order is by name.
    rows.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.crewmate_id.cmp(&b.crewmate_id))
    });
    tasks.now.parked = parked;
    // Newest failure first; the rest are counted, never silently dropped.
    tasks
        .failed_list
        .sort_by_key(|a| std::cmp::Reverse(a.finished_at));
    tasks.failed_more = tasks.failed_list.len().saturating_sub(FAILED_LISTED) as u32;
    tasks.failed_list.truncate(FAILED_LISTED);
    for f in &mut tasks.failed_list {
        f.error = f.error.take().map(|e| clean(inp.audit, &f.crewmate_id, &e));
    }

    work.prs_opened.sort_by(|a, b| a.url.cmp(&b.url));
    work.prs_opened.dedup_by(|a, b| a.url == b.url);
    work.gate = gated.then_some(gate);
    let work = (reviewed || !work.prs_opened.is_empty()).then_some(work);

    let elapsed = (!elapsed.is_empty() || unknown > 0).then(|| Elapsed {
        tasks: elapsed.len() as u32,
        sum_s: elapsed.iter().sum(),
        max_s: elapsed.iter().copied().max().unwrap_or(0),
        median_s: median(&mut elapsed),
        unknown,
        waits: (waits.tasks > 0).then_some(waits),
    });

    decided.median_wait_s = (!person_waits.is_empty()).then(|| median(&mut person_waits));
    let decided =
        (decided.asked + decided.person + decided.policy + decided.system + decided.expired > 0)
            .then_some(decided);

    let now = match inp.attention {
        Some(entries) => {
            let mine: Vec<&Value> = entries
                .iter()
                .filter(|e| e["crewmate_id"].as_str().is_some_and(|i| ids.contains(i)))
                .filter(|e| crate::crew::merge_ready::asks(e))
                .collect();
            let mut n = NeedsNow {
                count: mine.len() as u32,
                oldest_age_s: mine.iter().filter_map(|e| e["age_s"].as_u64()).max(),
                ..Default::default()
            };
            for e in mine {
                *n.by_kind
                    .entry(e["kind"].as_str().unwrap_or("other").to_string())
                    .or_default() += 1;
            }
            n
        }
        // Offline: the parked cards are in the task logs; the calls held in memory are not known.
        None => NeedsNow {
            count: tasks.now.parked,
            by_kind: BTreeMap::from([("card".to_string(), tasks.now.parked)])
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .collect(),
            partial: true,
            ..Default::default()
        },
    };
    basis.insert(
        "needs_you_now",
        if inp.attention.is_some() {
            Basis::whole("attention")
        } else {
            Basis::whole("tasks.jsonl")
        },
    );
    let spend = (spend_all.turns > 0).then_some(spend_all);
    Ok(Report {
        version: VERSION,
        generated_at: inp.now,
        live: inp.attention.is_some(),
        scope: scope.clone(),
        window,
        tasks,
        needs_you: NeedsYou {
            now: Some(now),
            decided,
        },
        work,
        spend,
        elapsed,
        skipped: (!skipped_all.is_empty()).then_some(skipped_all),
        rows,
        basis,
        not_measured: NOT_MEASURED.to_vec(),
    })
}

/// What an agent wrote, as a digest may carry it: the crewmate's secrets out, control characters as spaces, cut.
pub(crate) fn clean(audit: &Audit, crewmate_id: &str, text: &str) -> String {
    let scrubbed = audit.scrubbed(crewmate_id, text);
    scrubbed
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(ERROR_CHARS)
        .collect()
}
