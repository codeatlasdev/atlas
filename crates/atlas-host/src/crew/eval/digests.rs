//! Scenario F and H9, meaningful reporting (R4, #701): several runs complete and the owner is told, once, what matters.
//!
//! The tasks are written through the store's own writer the way the runner leaves them, the report is the real
//! `digest::report`, the message the real `digest::text::render`, and the job the real `digest::job::tick` driven with
//! the time of the period it is to make. Nothing is asked of GitHub (`lookup` is off) and no process starts.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Check, KAI, PAT, World, expect};
use crate::crew::digest::{self, config::Files, handlers, scope::Scope, text, value::Window};
use crate::crew::notify::Category;
use crate::crew::notify::policy::{Policy, Settings};
use crate::crew::store::review::Review;
use crate::crew::store::{GithubOrigin, Outcome, Task, TaskAction, TaskState};

/// 2026-03-02T12:00:00Z.
const T0: u64 = 1_772_452_800;
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
const UNTIL: u64 = T0 + DAY;
const OWNER: &str = "owner";

fn window() -> Window {
    Window {
        from: T0,
        until: UNTIL,
        tz: Some("UTC".into()),
        capped: false,
    }
}

/// A task that ended in `state` at `finished`, from `source`.
fn ended(state: TaskState, finished: u64, source: &str) -> Task {
    let mut t = Task::new(source, "PROMPT-TEXT");
    t.state = state;
    t.started_at = Some(finished - 10);
    t.finished_at = Some(finished);
    t
}

fn put(w: &World, crewmate: &str, t: Task) -> Result<(), String> {
    w.hub
        .crew
        .store
        .append_task(crewmate, &t)
        .map_err(|e| e.to_string())
}

fn mention(number: u64) -> Result<GithubOrigin, String> {
    serde_json::from_value(json!({"repo": "o/r", "kind": "mention", "number": number}))
        .map_err(|e| e.to_string())
}

fn pr(url: &str) -> Review {
    Review {
        pr_url: Some(url.into()),
        files_total: 2,
        additions: 5,
        deletions: 1,
        ..Default::default()
    }
}

/// The report of the crew over the window, as the daemon makes it (no lookup).
async fn report(w: &World) -> Result<digest::value::Report, String> {
    let scope = Scope::parse(Some("crew"), None)?;
    digest::report(&w.hub, &scope, window(), false)
        .await
        .map_err(|_| "the crew's report was refused".to_string())
}

/// A day of the crew: Pat and Kai finish several tasks, one of them fails on a GitHub issue, one quiet run, one
/// cancelled, and two tasks that are not of the window.
fn a_day(w: &World) -> Result<(), String> {
    let at = T0 + 100;
    for source in ["desktop", "trigger", "delegation"] {
        put(w, PAT, ended(TaskState::Done, at, source))?;
    }
    let mut quiet = ended(TaskState::Done, at, "trigger");
    quiet.outcome = Some(Outcome::Quiet);
    put(w, PAT, quiet)?;
    let mut failed = ended(TaskState::Failed, at + 5, "trigger");
    failed.error = Some("agent exited (code 1)".into());
    failed.error_code = Some("crew.budget.wall_time".into());
    failed.origin = Some(mention(7)?);
    put(w, PAT, failed)?;
    let mut kai_failed = ended(TaskState::Failed, at + 9, "telegram");
    kai_failed.error = Some("it broke".into());
    put(w, KAI, kai_failed)?;
    put(w, KAI, ended(TaskState::Cancelled, at + 1, "desktop"))?;
    // Before the window, and exactly at its end (the next period's).
    put(w, PAT, ended(TaskState::Done, T0 - 400, "desktop"))?;
    put(w, PAT, ended(TaskState::Done, UNTIL, "desktop"))
}

/// Important outcomes are aggregated: many runs become one count per outcome and a row per crewmate, quiet runs are
/// counted apart from done ones, the failures are listed (newest first) and only the window's tasks are in it.
pub(super) async fn f1() -> Check {
    let w = &World::new().map_err(|e| e.to_string())?;
    a_day(w)?;
    let r = report(w).await?;
    let c = &r.tasks.counts;
    expect(
        (c.done, c.quiet, c.failed, c.cancelled) == (3, 1, 2, 1),
        || format!("counts {:?}", r.tasks.counts),
    )?;
    expect(
        r.tasks.by_source.get("delegation") == Some(&1)
            && r.tasks.by_source.get("trigger") == Some(&3),
        || format!("by source {:?}", r.tasks.by_source),
    )?;
    let failed: Vec<_> = r
        .tasks
        .failed_list
        .iter()
        .map(|f| f.crewmate_id.as_str())
        .collect();
    expect(failed == [KAI, PAT], || {
        format!("failures, newest first: {failed:?}")
    })?;
    let rows: Vec<_> = r
        .rows
        .iter()
        .map(|x| (x.crewmate_id.as_str(), x.counts.done, x.counts.failed))
        .collect();
    expect(
        rows.contains(&(PAT, 3, 1)) && rows.contains(&(KAI, 0, 1)),
        || format!("rows {rows:?}"),
    )
}

/// Duplicates are suppressed: a pull request that two tasks opened is listed once, and a period's digest is made once
/// however many times the job looks at it (a second tick, a clock that went back after a restart).
pub(super) async fn f2() -> Check {
    let w = &World::new().map_err(|e| e.to_string())?;
    for (crewmate, at) in [(PAT, T0 + 50), (KAI, T0 + 60)] {
        let mut t = ended(TaskState::Done, at, "desktop");
        t.review = Some(pr("https://github.com/o/r/pull/12"));
        put(w, crewmate, t)?;
    }
    let mut other = ended(TaskState::Done, T0 + 70, "desktop");
    other.review = Some(pr("https://github.com/o/r/pull/13"));
    put(w, PAT, other)?;
    let r = report(w).await?;
    let urls: BTreeSet<_> = r
        .work
        .iter()
        .flat_map(|x| x.prs_opened.iter())
        .map(|p| p.url.as_str())
        .collect();
    let listed = r.work.as_ref().map_or(0, |x| x.prs_opened.len());
    expect(listed == 2 && urls.len() == 2, || {
        format!("pull requests listed: {listed}, {urls:?}")
    })?;

    // The job: made once for its period.
    let daily =
        |id: &str| json!({"id": id, "cron": "0 8 * * *", "tz": "UTC", "scope": {"kind": "crew"}});
    let files = Files::at(&w.hub.dir);
    let tick_at = T0 + 20 * HOUR + 30;
    let set = |entries: Vec<Value>| {
        handlers::set(&w.hub, Some(entries), Some(false), OWNER).map_err(String::from)
    };
    set(vec![daily("daily")])?;
    files
        .write_state(&[("daily".to_string(), T0)].into())
        .map_err(|e| e.to_string())?;
    digest::job::tick(&w.hub, tick_at);
    wait_for_history(&files, |h| h.iter().any(|l| l["id"] == "daily")).await?;
    // The same period again: the clock back where it was, twice.
    for _ in 0..2 {
        files
            .write_state(&[("daily".to_string(), T0)].into())
            .map_err(|e| e.to_string())?;
        digest::job::tick(&w.hub, tick_at);
    }
    // A later digest, made after those ticks, says they are over.
    set(vec![daily("daily"), daily("late")])?;
    files
        .write_state(&[("daily".to_string(), T0), ("late".to_string(), T0)].into())
        .map_err(|e| e.to_string())?;
    digest::job::tick(&w.hub, tick_at);
    wait_for_history(&files, |h| h.iter().any(|l| l["id"] == "late")).await?;
    let made = files
        .history(50, None)
        .iter()
        .filter(|l| l["id"] == "daily")
        .count();
    expect(made == 1, || {
        format!("the daily digest of one period was made {made} times")
    })
}

async fn wait_for_history(files: &Files, done: impl Fn(&[Value]) -> bool) -> Check {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if done(&files.history(50, None)) {
            return Ok(());
        }
        if Instant::now() > end {
            return Err("the digest was never made".into());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Notification priority is applied (F3) and what arrives is actionable: the owner's message names each failure with the
/// crewmate, the reason and the issue it answered, says how many cards wait, and never carries a prompt; and the default
/// policy sends a digest somewhere.
pub(super) async fn f4() -> Check {
    let w = &World::new().map_err(|e| e.to_string())?;
    a_day(w)?;
    let mut parked = Task::new("desktop", "PROMPT-TEXT");
    parked.state = TaskState::WaitingAction;
    parked.action = Some(TaskAction::Choose {
        question: "ship it?".into(),
        options: vec!["yes".into(), "no".into()],
    });
    put(w, KAI, parked)?;
    let r = text::render("en", "Daily", &report(w).await?);
    for want in [
        "Done 3 · Quiet 1 · Failed 2 · Waiting for you now",
        "Pat (crew.budget.wall_time) https://github.com/o/r/issues/7",
        "Kai (it broke)",
    ] {
        expect(r.contains(want), || {
            format!("the message lacks {want:?}:\n{r}")
        })?;
    }
    expect(r.contains("Waiting for you now: 1 card"), || {
        format!("it does not say what waits:\n{r}")
    })?;
    expect(!r.contains("PROMPT-TEXT"), || {
        format!("the message carries a prompt:\n{r}")
    })?;
    let channels = Settings::of(Policy::default()).channels(Category::Digest);
    expect(!channels.is_empty(), || {
        "the default policy sends a digest nowhere".into()
    })
}

/// The report links to evidence and related work: each pull request a task opened is in the message by URL, a failure
/// that answered a GitHub issue carries that issue's URL, and the report names the task and the crewmate behind each.
/// A failure with no GitHub origin has no URL, which the design says (the digest does not link into the app).
pub(super) async fn f5() -> Check {
    let w = &World::new().map_err(|e| e.to_string())?;
    let mut t = ended(TaskState::Done, T0 + 50, "desktop");
    t.review = Some(pr("https://github.com/o/r/pull/12"));
    let id = t.id.clone();
    put(w, PAT, t)?;
    let mut failed = ended(TaskState::Failed, T0 + 60, "trigger");
    failed.origin = Some(mention(7)?);
    let failed_id = failed.id.clone();
    put(w, KAI, failed)?;
    let r = report(w).await?;
    let p = r
        .work
        .as_ref()
        .and_then(|x| x.prs_opened.first())
        .ok_or("no pull request in the report")?;
    expect(
        p.url == "https://github.com/o/r/pull/12" && p.task_id == id && p.crewmate_id == PAT,
        || format!("{p:?}"),
    )?;
    let f = r
        .tasks
        .failed_list
        .first()
        .ok_or("no failure in the report")?;
    expect(
        f.task_id == failed_id
            && f.crewmate_id == KAI
            && f.url.as_deref() == Some("https://github.com/o/r/issues/7"),
        || format!("{f:?}"),
    )?;
    let message = text::render("en", "Daily", &r);
    expect(
        message.contains("  https://github.com/o/r/pull/12")
            && message.contains("https://github.com/o/r/issues/7"),
        || format!("the links are not in the message:\n{message}"),
    )
}

/// Reports: the wire has the commands that return them, the real reply has the keys every client reads, and the fixture
/// the clients read (`testdata/crew/crew_value.json`) has the same ones.
pub(super) async fn h9() -> Check {
    let w = &World::new().map_err(|e| e.to_string())?;
    for (name, args) in [
        ("crew_value", json!({"since": T0})),
        ("crew_digest_get", json!({})),
        ("crew_digest_list", json!({})),
    ] {
        super::h_command(name, args)?;
    }
    a_day(w)?;
    let live = handlers::value(&w.hub, T0, Some(UNTIL), None, None, Some(false), OWNER)
        .await
        .map_err(String::from)?;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/crew/crew_value.json");
    // tree-access: reads a file of this repository (the fixture the clients read), never a crewmate's tree
    let fixture: Value = serde_json::from_str(
        &std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?,
    )
    .map_err(|e| e.to_string())?;
    for key in [
        "version",
        "generated_at",
        "live",
        "scope",
        "window",
        "tasks",
        "needs_you",
        "rows",
        "basis",
        "not_measured",
    ] {
        expect(live.get(key).is_some(), || {
            format!("the reply has no {key}: {live}")
        })?;
        expect(fixture.get(key).is_some(), || {
            format!("the fixture has no {key}")
        })?;
    }
    expect(
        live["tasks"]["done"] == 3 && live["tasks"]["failed"] == 2,
        || format!("{}", live["tasks"]),
    )
}
