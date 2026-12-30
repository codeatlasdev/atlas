//! `atlas status`: every worktree of this repository and every open pull request, and one next command for each
//! (`atlas_work::status`). This file asks hostd and `atlas dev` what the core cannot know, and prints.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use atlas_host::HostClient;
use atlas_i18n::t;
use atlas_work::status::{self, Agent, Document, Group, Options, Overlap, Row, Why};
use clap::Args;
use serde_json::json;

use super::AtlasCommand;

/// hostd answers in milliseconds or is reported unread.
const HOSTD: Duration = Duration::from_secs(1);
/// The short table names one file and counts the rest, so a row stays a line or two.
const FILES_BRIEF: usize = 1;
const OVERLAPS_SHOWN: usize = 3;
/// No line of the table is wider, but a command to paste is never cut.
const WIDTH: usize = 110;
/// Why hostd could not list the agents, when it does not know the question.
const HOSTD_OLD: &str = "this hostd is older than the command; run `atlas update`";
/// What fits one screen beside the caller's own row.
const WORKING_SHOWN: usize = 12;
const NEEDS_SHOWN: usize = 8;

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// One JSON document, stable keys, for a program
    #[arg(long)]
    json: bool,
    /// Every row in full, instead of what needs attention now
    #[arg(long)]
    all: bool,
}

/// Never starts hostd.
async fn agents() -> Result<Vec<Agent>, String> {
    let dir = atlas_host::paths::base();
    let ask = async {
        let client = HostClient::connect_dir(&dir, "cli").await?;
        let mut reply = client.call("agents_overview", json!({})).await?;
        anyhow::Ok(serde_json::from_value(reply["agents"].take())?)
    };
    match tokio::time::timeout(HOSTD, ask).await {
        Ok(answer) => answer.map_err(|e| {
            let said = format!("{e:#}");
            // An older hostd answers with the list of every command it knows.
            if said.contains("unknown variant") {
                HOSTD_OLD.into()
            } else {
                said.lines().next().unwrap_or_default().to_string()
            }
        }),
        Err(_) => Err("hostd did not answer in 1 s".into()),
    }
}

/// The services of the stack of `cwd` that failed. No stack running is no failed service.
fn failed_services(cwd: &Path) -> Result<Vec<String>, String> {
    let Some(root) = atlas_config::find_root(cwd) else {
        return Ok(Vec::new());
    };
    match atlas_tui::status::live_snapshot(&root) {
        Ok(snap) => Ok(snap
            .services
            .into_iter()
            .filter(|s| s.state == "failed")
            .map(|s| s.name)
            .collect()),
        Err(e) if e.starts_with("unreadable") => Err(e),
        Err(_) => Ok(Vec::new()),
    }
}

impl AtlasCommand for StatusArgs {
    async fn run(self) -> Result<()> {
        let cwd = std::env::current_dir()?;
        let opts = Options::new(agents().await, failed_services(&cwd));
        match status::status(&cwd, opts).await {
            Ok(doc) if self.json => println!("{}", serde_json::to_string_pretty(&doc)?),
            Ok(doc) => print!("{}", render(&doc, self.all)),
            Err(e) => {
                if self.json {
                    let refusal = json!({"ok": false, "code": "status.no_repository", "message": e.to_string(), "next": null});
                    println!("{refusal}");
                } else {
                    eprintln!(
                        "{} {}",
                        atlas_i18n::chrome::error(),
                        t!("cmd_status_no_repository", reason = e.to_string())
                    );
                }
                std::process::exit(1);
            }
        }
        Ok(())
    }
}

fn some(files: &[String], shown: usize) -> String {
    let mut out = files[..files.len().min(shown)].join(", ");
    if files.len() > shown {
        out.push_str(&format!(" +{}", files.len() - shown));
    }
    out
}

fn why(row: &Row, files_shown: usize) -> String {
    let theirs = |mine: String, theirs: bool| {
        if theirs {
            format!("{mine}; {}", t!("cmd_status_why_owner_removes"))
        } else {
            mine
        }
    };
    match &row.reason {
        Why::Unreadable => t!("cmd_status_why_unreadable"),
        Why::Uncommitted(n) => t!("cmd_status_uncommitted", n = *n),
        Why::Primary => t!("cmd_status_why_primary"),
        Why::NoCommit { theirs: t } => theirs(t!("cmd_status_why_no_commit"), *t),
        Why::Landed { theirs: t } => theirs(t!("cmd_status_why_landed"), *t),
        Why::NoCommitYet => t!("cmd_status_why_no_commit_yet"),
        Why::Detached => t!("cmd_status_why_detached"),
        Why::Conflicts(files) if files.is_empty() => t!("cmd_status_why_conflicts"),
        Why::Conflicts(files) => {
            format!(
                "{}: {}",
                t!("cmd_status_why_conflicts"),
                some(files, files_shown)
            )
        }
        Why::Unpushed(n) => t!("cmd_status_unpushed", n = *n),
        Why::GithubUnread => t!("cmd_status_why_github_unread"),
        Why::Red(job) => t!("cmd_status_why_red", job = job),
        Why::Lost => t!("cmd_status_why_lost"),
        Why::Cancelled => t!("cmd_status_why_cancelled"),
        Why::Running { done, total } => t!("cmd_status_why_running", done = *done, total = *total),
        Why::NoChecks => t!("cmd_status_why_no_checks"),
        Why::Draft => t!("cmd_status_why_draft"),
        Why::Behind(n) => t!("cmd_status_why_behind", n = *n),
        Why::Ready => t!("cmd_status_why_ready"),
        Why::Proven => t!("cmd_status_why_proven"),
        Why::Unproven => t!("cmd_status_why_unproven"),
        Why::Nothing => String::new(),
    }
}

fn holder(row: &Row) -> Option<String> {
    let w = row.worktree.as_ref().filter(|w| !w.main)?;
    let Some(h) = &w.holder else {
        return Some(t!("cmd_status_not_locked"));
    };
    let who = match (h.kind, &h.id) {
        _ if w.mine => t!("cmd_status_yours"),
        ("session", Some(id)) => t!(
            "cmd_status_session",
            id = id.chars().take(8).collect::<String>()
        ),
        ("app", _) => "Atlas".into(),
        ("person", Some(id)) => id.clone(),
        _ => t!("cmd_status_locked"),
    };
    let there = match w.alive {
        Some(true) => t!("cmd_status_alive"),
        Some(false) => t!("cmd_status_gone"),
        None => t!("cmd_status_alive_unknown"),
    };
    Some(format!("{who} ({there})"))
}

fn facts(row: &Row) -> Vec<String> {
    let mut facts = Vec::new();
    if let Some(w) = &row.worktree {
        match w.dirty {
            Some(0) => {}
            Some(n) => facts.push(t!("cmd_status_uncommitted", n = n)),
            None => facts.push(t!("cmd_status_why_unreadable")),
        }
        if let Some(n @ 1..) = w.unpushed {
            facts.push(t!("cmd_status_unpushed", n = n));
        }
    }
    if let Some(n @ 1..) = row.behind {
        facts.push(t!("cmd_status_behind", n = n));
    }
    facts.extend(holder(row));
    facts
}

fn name(row: &Row) -> String {
    let name = row.branch.clone().unwrap_or_else(|| {
        t!(
            "cmd_status_detached",
            head = row.head.chars().take(9).collect::<String>()
        )
    });
    match &row.pr {
        Some(p) => format!("{name}  #{}", p.number),
        None => name,
    }
}

fn fit(s: &str) -> String {
    match s.char_indices().nth(WIDTH - 1) {
        Some((at, c)) if at + c.len_utf8() < s.len() => format!("{}…", &s[..at]),
        _ => s.to_string(),
    }
}

/// A line for another worktree only when it can hurt: somebody is there, and the two would conflict or one of them
/// has a shared file that is not committed.
fn overlap(doc: &Document, o: &Overlap) -> Option<String> {
    let alive = doc.rows.iter().any(|r| {
        r.worktree
            .as_ref()
            .is_some_and(|w| w.path == o.path && w.alive == Some(true))
    });
    if !alive {
        return None;
    }
    let branch = o.branch.as_deref().unwrap_or(&o.path);
    let said = match &o.conflicts {
        Some(c) if !c.is_empty() => t!(
            "cmd_status_conflicts_with",
            branch = branch,
            files = some(c, FILES_BRIEF)
        ),
        _ if !o.uncommitted.is_empty() => t!(
            "cmd_status_same_uncommitted",
            branch = branch,
            files = some(&o.uncommitted, FILES_BRIEF)
        ),
        _ => return None,
    };
    Some(fit(&format!("    {said}")))
}

/// `~` for the home folder in an unquoted path: a shell expands it, so the command still pastes.
fn short(command: &str) -> String {
    match dirs::home_dir().as_ref().and_then(|h| h.to_str()) {
        Some(home) => command.replace(&format!(" {home}/"), " ~/"),
        None => command.to_string(),
    }
}

fn next(row: &Row, line: &mut impl FnMut(String)) {
    let why = why(row, FILES_BRIEF);
    let Some(next) = &row.next else {
        line(fit(&format!("    {why}")));
        return;
    };
    let command = format!("    → {}", short(next));
    let both = format!("{command}   # {why}");
    if both.chars().count() <= WIDTH {
        line(both);
    } else {
        line(command);
        line(fit(&format!("      # {why}")));
    }
}

fn head(row: &Row) -> String {
    let mark = if row.needs_person { "!" } else { " " };
    let place = match &row.worktree {
        Some(_) => String::new(),
        None => format!("  {}", t!("cmd_status_no_worktree")),
    };
    fit(&format!(
        "{mark} {}{place}  {}",
        name(row),
        facts(row).join(" · ")
    ))
}

fn full(doc: &Document, row: &Row, line: &mut impl FnMut(String)) {
    line(head(row));
    next(row, line);
    for a in &row.agents {
        let doing = a.now.as_str().or(a.title.as_deref()).unwrap_or("");
        line(fit(&format!("    {} {}: {doing}", a.agent, a.state)));
    }
    for said in row
        .overlaps
        .iter()
        .filter_map(|o| overlap(doc, o))
        .take(OVERLAPS_SHOWN)
    {
        line(said);
    }
}

fn age(since: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(since, |d| d.as_secs());
    match now.saturating_sub(since) {
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

/// One line: branch, who, what now.
fn brief(row: &Row) -> String {
    let doing = row
        .agents
        .first()
        .and_then(|a| a.now.as_str().or(a.title.as_deref()))
        .map(str::to_string)
        .or_else(|| {
            row.last_activity
                .map(|t| t!("cmd_status_active", age = age(t)))
        });
    let parts: Vec<String> = holder(row).into_iter().chain(doing).collect();
    fit(&format!("  {}  {}", name(row), parts.join(" · ")))
}

/// What is worth a screen: the caller's row, who else is at work, what waits on them, and counts for the rest.
fn summary(doc: &Document, line: &mut impl FnMut(String)) {
    let of = |g: Group| doc.rows.iter().filter(move |r| r.group == g);
    let here = of(Group::Here).next();
    if let Some(row) = here {
        full(doc, row, line);
    }
    let here = here
        .and_then(|r| r.worktree.as_ref())
        .map(|w| w.path.as_str());
    let working = of(Group::Working).count();
    if working > 0 {
        line(t!("cmd_status_group_working", n = working));
    }
    for row in of(Group::Working).take(WORKING_SHOWN) {
        line(brief(row));
        let touches_here = |o: &&Overlap| Some(o.path.as_str()) == here;
        let said = row
            .overlaps
            .iter()
            .filter(touches_here)
            .chain(
                row.overlaps
                    .iter()
                    .filter(|o| o.conflicts.as_ref().is_some_and(|c| !c.is_empty())),
            )
            .find_map(|o| overlap(doc, o));
        if let Some(said) = said {
            line(said);
        }
    }
    let more = |line: &mut dyn FnMut(String), n: usize| {
        if n > 0 {
            line(format!("  {}", t!("cmd_status_more_rows", n = n)));
        }
    };
    more(line, working.saturating_sub(WORKING_SHOWN));
    let needs = of(Group::NeedsYou).count();
    if needs > 0 {
        line(t!("cmd_status_group_needs_you", n = needs));
    }
    for row in of(Group::NeedsYou).take(NEEDS_SHOWN) {
        line(head(row));
        next(row, line);
    }
    more(line, needs.saturating_sub(NEEDS_SHOWN));
    let idle = of(Group::Idle).count();
    if idle > 0 {
        line(format!(
            "{}  → atlas wt gc",
            t!("cmd_status_group_idle", n = idle)
        ));
    }
    let can_go = of(Group::CanGo).count();
    if can_go > 0 {
        line(format!(
            "{}  → atlas wt gc",
            t!("cmd_status_group_can_go", n = can_go)
        ));
    }
}

fn render(doc: &Document, every: bool) -> String {
    let mut out = String::new();
    let mut line = |s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    if every {
        for row in &doc.rows {
            full(doc, row, &mut line);
        }
    } else {
        summary(doc, &mut line);
    }
    super::work_board::lines(&doc.board)
        .into_iter()
        .for_each(&mut line);
    let m = &doc.machine;
    let free = m.disk_free_bytes.map_or_else(
        || "?".into(),
        |b| crate::numfmt::fixed(atlas_i18n::lang(), b as f64 / f64::from(1u32 << 30), 1),
    );
    line(t!(
        "cmd_status_machine",
        running = m.heavy_running,
        queued = m.heavy_queued,
        free = free
    ));
    if let Some(failed) = m.failed_services.as_ref().filter(|f| !f.is_empty()) {
        line(t!("cmd_status_failed_services", names = failed.join(", ")));
    }
    for missing in &doc.missing {
        line(if missing.detail == HOSTD_OLD {
            t!("cmd_status_hostd_old")
        } else {
            fit(&t!(
                "cmd_status_missing",
                source = missing.source,
                detail = missing.detail.as_str()
            ))
        });
    }
    let waiting = doc.rows.iter().filter(|r| r.needs_person).count();
    line(t!(
        "cmd_status_total",
        rows = doc.rows.len(),
        waiting = waiting
    ));
    out
}
