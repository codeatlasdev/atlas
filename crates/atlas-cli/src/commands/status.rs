//! `atlas work status`: every worktree of this repository and every open pull request, and one next command for each
//! (`atlas_work::status`). This file asks hostd and `atlas dev` what the core cannot know, and prints.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use atlas_host::HostClient;
use atlas_i18n::t;
use atlas_look::{Mark, Out, Tone, cells};
use atlas_work::status::{self, Agent, Document, Group, Options, Overlap, Row, Why};
use clap::Args;
use serde_json::json;

use super::AtlasCommand;
use super::say;

/// hostd answers in milliseconds or is reported unread.
const HOSTD: Duration = Duration::from_secs(1);
/// The short table names one file and counts the rest, so a row stays a line or two.
const FILES_BRIEF: usize = 1;
const OVERLAPS_SHOWN: usize = 2;
/// Why hostd could not list the agents, when it does not know the question.
const HOSTD_OLD: &str = "this hostd is older than the command; run `atlas update`";
/// The lines the two lists share, so that the answer fits a screen beside the caller's own row and the counts.
const LIST_LINES: usize = 16;
const WORKING_SHOWN: usize = 6;
/// Less free disk than this is worth a line.
const DISK_LOW: u64 = 15 << 30;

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
        let waiting = (!self.json).then(|| atlas_look::busy(t!("cmd_status_reading")));
        let read = status::status(&cwd, opts).await;
        drop(waiting);
        match read {
            Ok(doc) if self.json => println!("{}", serde_json::to_string_pretty(&doc)?),
            Ok(doc) => print!("{}", render(Out::stdout(), &doc, self.all)),
            Err(e) => {
                if self.json {
                    let refusal = json!({"ok": false, "code": "status.no_repository", "message": e.to_string(), "next": null});
                    println!("{refusal}");
                } else {
                    let out = Out::stderr();
                    let said = t!("cmd_status_no_repository", reason = e.to_string());
                    eprintln!("{}", out.said(Mark::Failed, &said));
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

fn why(row: &Row) -> String {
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
        Why::Conflicts(files) => some(files, FILES_BRIEF),
        Why::Unpushed(n) => t!("cmd_status_unpushed", n = *n),
        Why::GithubUnread => t!("cmd_status_why_github_unread"),
        Why::Red(_) => t!("cmd_status_why_red"),
        Why::Lost => t!("cmd_status_why_lost"),
        Why::Cancelled => t!("cmd_status_why_cancelled"),
        Why::Running { done, total } => t!("cmd_status_why_running", done = *done, total = *total),
        Why::NoChecks => t!("cmd_status_why_no_checks"),
        Why::Draft => t!("cmd_status_why_draft"),
        Why::Behind(n) => t!("cmd_status_why_behind", n = *n),
        Why::Ready | Why::Proven => t!("cmd_status_why_ready"),
        Why::Unproven => t!("cmd_status_why_unproven"),
        Why::Nothing => String::new(),
    }
}

/// The one word about a row that waits, with its mark: proven, green, the check that failed.
fn verdict(out: Out, row: &Row) -> String {
    let (mark, tone, word) = match &row.reason {
        Why::Proven => (Mark::Done, Tone::Good, t!("cmd_status_proven")),
        Why::Ready | Why::Draft | Why::Behind(_) => {
            (Mark::Done, Tone::Good, t!("cmd_status_green"))
        }
        Why::Red(job) => (Mark::Failed, Tone::Bad, say::cut(job, 16)),
        Why::Conflicts(_) => (Mark::Failed, Tone::Bad, t!("cmd_status_conflicts")),
        _ => return String::new(),
    };
    format!("{} {}", out.mark(mark), out.paint(tone, &word))
}

/// What waits longest for nothing comes first: one command from the base, then what broke, then work only on this disk.
fn urgency(row: &Row) -> u8 {
    match row.reason {
        Why::Ready | Why::Proven | Why::Draft | Why::Behind(_) => 0,
        Why::Red(_) => 1,
        Why::Conflicts(_) => 2,
        Why::Uncommitted(_) | Why::Unpushed(_) => 3,
        _ => 4,
    }
}

/// Who holds a worktree that is not the main checkout.
fn holder(row: &Row) -> Option<String> {
    let w = row.worktree.as_ref().filter(|w| !w.main)?;
    let h = w.holder.as_ref()?;
    Some(match (h.kind, &h.id) {
        _ if w.mine => t!("cmd_status_yours"),
        ("session", Some(id)) => t!(
            "cmd_status_session",
            id = id.chars().take(8).collect::<String>()
        ),
        ("app", _) => "Atlas".into(),
        ("person", Some(id)) => id.clone(),
        _ => t!("cmd_status_locked"),
    })
}

fn branch(row: &Row) -> String {
    row.branch.clone().unwrap_or_else(|| {
        t!(
            "cmd_status_detached",
            head = row.head.chars().take(9).collect::<String>()
        )
    })
}

/// `● branch  #12`, in at most `room` cells.
fn name(out: Out, mark: Mark, row: &Row, room: usize) -> String {
    let pr = row
        .pr
        .as_ref()
        .map_or_else(String::new, |p| format!("  #{}", p.number));
    let branch = say::cut(&branch(row), room.saturating_sub(pr.len() + 2));
    format!("{} {branch}{}", out.mark(mark), out.dim(&pr))
}

/// Cells a branch may take, so that what is said about it has room.
fn name_room(out: Out) -> usize {
    (out.width * 2 / 5).clamp(24, 40)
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
    match &o.conflicts {
        Some(c) if !c.is_empty() => Some(t!(
            "cmd_status_conflicts_with",
            branch = branch,
            files = some(c, FILES_BRIEF)
        )),
        _ if !o.uncommitted.is_empty() => Some(t!(
            "cmd_status_same_uncommitted",
            branch = branch,
            files = some(&o.uncommitted, FILES_BRIEF)
        )),
        _ => None,
    }
}

/// The caller's own worktree: what is in it and what to type next.
fn here(out: Out, doc: &Document, row: &Row, lines: &mut Vec<String>) {
    lines.push(format!("  {}", out.strong(&t!("cmd_status_here"))));
    let mut facts: Vec<String> = holder(row).into_iter().collect();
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
    if facts.len() < 2 && !matches!(row.reason, Why::Uncommitted(_) | Why::Unpushed(_)) {
        let why = why(row);
        if !why.is_empty() {
            facts.push(why);
        }
    }
    let row_name = name(out, Mark::Here, row, name_room(out) + 8);
    lines.push(out.fit(&format!("  {row_name}   {}", out.dim(&facts.join(" · ")))));
    if let Some(next) = &row.next {
        lines.push(out.next(&say::command(next), ""));
    }
    for said in row
        .overlaps
        .iter()
        .filter_map(|o| overlap(doc, o))
        .take(OVERLAPS_SHOWN)
    {
        lines.push(out.fit(&format!("    {} {said}", out.mark(Mark::Needs))));
    }
}

fn section(out: Out, title: &str, lines: &mut Vec<String>) {
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.push(format!("  {}", out.strong(title)));
}

fn more(out: Out, hidden: usize, lines: &mut Vec<String>) {
    if hidden > 0 {
        let said = out.dim(&t!("cmd_status_more_rows", n = hidden));
        lines.push(format!(
            "    {said}   {}",
            out.accent("atlas work status --all")
        ));
    }
}

/// Rows somebody has to act on, each with the command under it.
fn waits(out: Out, rows: &[&Row], lines: &mut Vec<String>) {
    let cells: Vec<[String; 3]> = rows
        .iter()
        .map(|row| {
            [
                name(out, Mark::Needs, row, name_room(out)),
                verdict(out, row),
                out.dim(&why(row)),
            ]
        })
        .collect();
    for (line, row) in out.columns(2, &cells).into_iter().zip(rows) {
        lines.push(line);
        if let Some(next) = &row.next {
            lines.push(out.next(&say::command(next), ""));
        }
    }
}

/// One line each: branch, who, what now, how long ago.
fn at_work(out: Out, rows: &[&Row], lines: &mut Vec<String>) {
    let said: Vec<(String, String, String, String)> = rows
        .iter()
        .map(|row| {
            let agent = row.agents.first();
            let who = match agent {
                Some(a) => atlas_core::agents::get(&a.agent)
                    .map_or_else(|| a.agent.clone(), |d| d.label.to_string()),
                None => holder(row).unwrap_or_default(),
            };
            let doing = agent
                .and_then(|a| a.now.as_str().or(a.title.as_deref()))
                .unwrap_or_default();
            let age = row.last_activity.map(say::ago).unwrap_or_default();
            (
                name(out, Mark::Live, row, name_room(out)),
                who,
                doing.lines().next().unwrap_or_default().to_string(),
                age,
            )
        })
        .collect();
    // The margin, the three gaps, and the widest of the other columns leave this much for what is being done.
    let (mut names, mut whos, mut ages) = (0, 0, 0);
    for (name, who, _, age) in &said {
        (names, whos, ages) = (
            names.max(cells(name)),
            whos.max(cells(who)),
            ages.max(cells(age)),
        );
    }
    let taken = 11 + names + whos + ages;
    let room = out.width.saturating_sub(taken);
    let table: Vec<[String; 4]> = said
        .into_iter()
        .map(|(name, who, doing, age)| {
            let doing = if room < 8 {
                String::new()
            } else {
                say::cut(&doing, room)
            };
            [name, out.dim(&who), out.dim(&doing), out.dim(&age)]
        })
        .collect();
    lines.extend(out.columns(2, &table));
}

/// Rows nobody has to look at now, listed by `--all` only.
fn quiet(out: Out, rows: &[&Row], lines: &mut Vec<String>) {
    let table: Vec<[String; 3]> = rows
        .iter()
        .map(|row| {
            [
                name(out, Mark::Off, row, name_room(out)),
                out.dim(&holder(row).unwrap_or_default()),
                out.dim(&why(row)),
            ]
        })
        .collect();
    lines.extend(out.columns(2, &table));
}

fn counts(out: Out, doc: &Document, every: bool, lines: &mut Vec<String>) {
    let can_go = doc.rows.iter().filter(|r| r.group == Group::CanGo).count();
    let idle = doc.rows.iter().filter(|r| r.group == Group::Idle);
    let held = idle
        .clone()
        .filter(|r| {
            r.worktree
                .as_ref()
                .is_some_and(|w| w.holder.is_some() && !w.mine && w.alive != Some(false))
        })
        .count();
    let idle = idle.count() - held;
    let mut said = Vec::new();
    if can_go > 0 {
        said.push(t!("cmd_status_count_can_go", n = can_go));
    }
    if held > 0 {
        said.push(t!("cmd_status_count_held", n = held));
    }
    if idle > 0 {
        said.push(t!("cmd_status_count_idle", n = idle));
    }
    // With `--all` every row is above, so only the command is left to say.
    if said.is_empty() || (every && can_go == 0) {
        return;
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    let said = out.dim(&said.join(" · "));
    let command = if can_go > 0 {
        "atlas work clean"
    } else {
        "atlas work status --all"
    };
    let whole = format!("  {said}   {}", out.accent(command));
    if cells(&whole) <= out.width {
        lines.push(whole);
    } else {
        lines.push(out.fit(&format!("  {said}")));
        lines.push(out.next(command, ""));
    }
}

/// What could not be read, and what is wrong with the machine.
fn troubles(out: Out, doc: &Document, lines: &mut Vec<String>) {
    let mut said = Vec::new();
    let m = &doc.machine;
    if let Some(failed) = m.failed_services.as_ref().filter(|f| !f.is_empty()) {
        let text = t!("cmd_status_failed_services", names = failed.join(", "));
        said.push(out.line(Mark::Failed, &text));
    }
    if let Some(free) = m.disk_free_bytes.filter(|b| *b < DISK_LOW) {
        let text = t!("cmd_status_disk_low", free = say::size(free));
        said.push(out.line(Mark::Needs, &text));
    }
    for (i, missing) in doc.missing.iter().enumerate() {
        // Two questions to the same source that failed are one thing to tell.
        if doc.missing[..i].iter().any(|m| m.source == missing.source) {
            continue;
        }
        let text = if missing.detail == HOSTD_OLD {
            t!("cmd_status_hostd_old")
        } else {
            t!(
                "cmd_status_missing",
                source = missing.source,
                detail = missing.detail.as_str()
            )
        };
        said.push(out.line(Mark::Off, &out.dim(&text)));
    }
    if !said.is_empty() {
        lines.push(String::new());
        lines.append(&mut said);
    }
}

/// What is worth a screen, or with `every` all of it: the caller's row, what waits, who is at work, and the counts.
fn render(out: Out, doc: &Document, every: bool) -> String {
    let of = |g: Group| doc.rows.iter().filter(move |r| r.group == g);
    let mut lines = Vec::new();
    if let Some(row) = of(Group::Here).next() {
        here(out, doc, row, &mut lines);
    }
    let mut needs: Vec<&Row> = of(Group::NeedsYou).collect();
    needs.sort_by_key(|r| urgency(r));
    let working: Vec<&Row> = of(Group::Working).collect();
    let (mut waits_shown, mut working_shown) = (needs.len(), working.len());
    if !every {
        waits_shown = waits_shown.min((LIST_LINES - working_shown.min(WORKING_SHOWN)) / 2);
        working_shown = working_shown.min(LIST_LINES - 2 * waits_shown);
    }
    if !needs.is_empty() {
        section(out, &t!("cmd_status_group_needs_you"), &mut lines);
        waits(out, &needs[..waits_shown], &mut lines);
        more(out, needs.len() - waits_shown, &mut lines);
    }
    if !working.is_empty() {
        section(out, &t!("cmd_status_group_working"), &mut lines);
        at_work(out, &working[..working_shown], &mut lines);
        more(out, working.len() - working_shown, &mut lines);
    }
    if every {
        for (group, title) in [
            (Group::Idle, t!("cmd_status_group_idle")),
            (Group::CanGo, t!("cmd_status_group_can_go")),
        ] {
            let rows: Vec<&Row> = of(group).collect();
            if !rows.is_empty() {
                section(out, &title, &mut lines);
                quiet(out, &rows, &mut lines);
            }
        }
    }
    if needs.is_empty() && working.is_empty() && !every {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(out.line(Mark::Done, &t!("cmd_status_quiet")));
    }
    let board = super::work_board::lines(out, &doc.board, every);
    if !board.is_empty() {
        lines.push(String::new());
        lines.extend(board);
    }
    counts(out, doc, every, &mut lines);
    troubles(out, doc, &mut lines);
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_work::status::{Machine, Worktree};

    fn row(branch: String, group: Group, reason: Why) -> Row {
        Row {
            branch: Some(branch.clone()),
            head: "0123456789".into(),
            worktree: Some(Worktree {
                path: format!("/w/{branch}"),
                main: false,
                holder: None,
                mine: false,
                alive: None,
                processes: Some(0),
                dirty: Some(0),
                unpushed: Some(0),
            }),
            behind: None,
            conflicts: None,
            on_base: None,
            pr: None,
            ci: None,
            last_activity: None,
            group,
            proof: None,
            agents: Vec::new(),
            overlaps: Vec::new(),
            next: Some(format!("atlas work land {branch}")),
            why: String::new(),
            why_code: "",
            reason,
            needs_person: group == Group::NeedsYou,
        }
    }

    #[test]
    fn many_worktrees_still_fit_a_screen_with_what_is_one_step_from_done_first() {
        let mut rows: Vec<Row> = (0..30)
            .map(|i| row(format!("stuck-{i}"), Group::NeedsYou, Why::Unreadable))
            .collect();
        rows.push(row("proven".into(), Group::NeedsYou, Why::Proven));
        rows.extend((0..20).map(|i| row(format!("busy-{i}"), Group::Working, Why::Nothing)));
        rows.extend((0..23).map(|i| row(format!("old-{i}"), Group::CanGo, Why::Nothing)));
        let doc = Document {
            ok: true,
            base: None,
            rows,
            machine: Machine {
                heavy_running: 0,
                heavy_queued: 0,
                disk_free_bytes: None,
                failed_services: None,
            },
            missing: Vec::new(),
            board: Vec::new(),
        };

        let said = render(Out::plain(), &doc, false);
        assert!(said.lines().count() <= 27, "{said}");
        let first = said.find("proven").unwrap_or(usize::MAX);
        assert!(first < said.find("stuck-0").unwrap_or(0), "{said}");
        assert!(said.contains("atlas work land proven"), "{said}");
        assert!(said.contains("atlas work clean"), "{said}");

        let every = render(Out::plain(), &doc, true);
        assert!(
            every.contains("stuck-29") && every.contains("old-22"),
            "{every}"
        );
    }
}
