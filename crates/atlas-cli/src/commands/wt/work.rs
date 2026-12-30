//! The commands that work with Atlas Desktop closed: parse, call `atlas_work::worktrees`, print.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use atlas_work::worktrees::repo::{self, Caller, Ctx, Refusal, Repo};
use atlas_work::worktrees::{adopt, done, gc, journal, new, save};
use serde::Serialize;
use serde_json::{Value, json};

use super::super::say;
use super::{WtCommands, call, desktop_running};

async fn context(arg: Option<String>) -> Result<(Ctx, Repo, PathBuf), Refusal> {
    let base = atlas_core::paths::atlas_home();
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let at = match &arg {
        Some(a) => repo::folder_of(&base, a)?,
        None => here,
    };
    let repo = Repo::open(&at).await?;
    let ctx = Ctx {
        base,
        caller: Caller::from_env(|k| std::env::var(k).ok()),
        gh: repo::gh_in(repo.root.clone()),
    };
    Ok((ctx, repo, at))
}

fn document(v: &impl Serialize) -> Result<Value, Refusal> {
    let mut doc = serde_json::to_value(v).map_err(|e| e.to_string())?;
    doc["ok"] = true.into();
    Ok(doc)
}

fn print(v: &Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
    );
}

/// Exit 1 with the refusal: a code a program reads, or words a person does.
fn refuse(r: &Refusal, json: bool) -> ! {
    if json {
        print(&json!({"ok": false, "code": r.code, "message": r.message, "next": r.next}));
    } else {
        let said = match r.code {
            "wt.primary" => t!("cmd_link_wt_primary"),
            "wt.locked" => t!("cmd_link_wt_locked"),
            "wt.nested" => t!("cmd_link_wt_nested"),
            "wt.process" => t!("cmd_link_wt_process"),
            "wt.pr_open" => t!("cmd_link_wt_pr_open"),
            "wt.conflict" => t!("cmd_link_wt_conflict"),
            "wt.submodule" => t!("cmd_link_wt_submodule"),
            "wt.staged" => t!("cmd_link_wt_staged"),
            "wt.env" => t!("cmd_link_wt_env"),
            "wt.untracked" => t!("cmd_link_wt_untracked"),
            "wt.dirty" => t!("cmd_link_wt_dirty"),
            "wt.unpushed" => t!("cmd_link_wt_unpushed"),
            "wt.unknown" => t!("cmd_link_wt_unknown"),
            "wt.not_a_repo" => t!("cmd_link_wt_not_a_repo"),
            "wt.no_session" => t!("cmd_link_wt_no_session"),
            "wt.bad_name" => t!("cmd_link_wt_bad_name"),
            "wt.in_primary" => t!("cmd_link_wt_in_primary"),
            "wt.branch_exists" => t!("cmd_link_wt_branch_exists"),
            "wt.push" => t!("cmd_link_wt_push"),
            "wt.exists" => t!("cmd_link_wt_exists"),
            "wt.nothing_to_restore" => t!("cmd_link_wt_nothing_to_restore"),
            "wt.gone" => t!("cmd_link_wt_gone"),
            "wt.setup_failed" => t!("cmd_link_wt_setup_failed"),
            "wt.half_removed" => t!("cmd_link_wt_half_removed"),
            "wt.changed" => t!("cmd_link_wt_changed"),
            _ => t!("cmd_link_wt_failed"),
        };
        let out = Out::stderr();
        eprintln!("{}", out.said(Mark::Failed, &said));
        // What the core adds: the names and files the sentence above is about.
        if !r.message.is_empty() {
            eprintln!("    {}", out.dim(&say::at_home(&r.message)));
        }
        if let Some(next) = &r.next {
            eprintln!("{}", out.next(&say::command(next), ""));
        }
    }
    std::process::exit(1)
}

pub(super) async fn run(command: WtCommands, json: bool) -> Result<()> {
    if let Err(r) = dispatch(command, json).await {
        refuse(&r, json);
    }
    Ok(())
}

/// `✓ name what happened   facts`, with the lines under it.
fn result(out: Out, mark: Mark, name: &str, said: &str, facts: &[String]) -> String {
    let mut text = format!("{} {said}", out.strong(name));
    if !facts.is_empty() {
        text.push_str(&format!("   {}", out.dim(&facts.join(" · "))));
    }
    out.said(mark, &text)
}

fn under(text: &str) -> String {
    format!("    {text}")
}

/// A folder a script may take from stdout: alone there when stdout is not a terminal, so `$(atlas work …)` still works;
/// the sentence about it then goes to stderr.
fn folder(path: &str, said: &str, next: Option<&str>) {
    use std::io::IsTerminal;
    if std::io::stdout().is_terminal() {
        let out = Out::stdout();
        println!("{said}\n{}", under(&say::path(path)));
        if let Some(command) = next {
            println!("{}", out.next(command, ""));
        }
    } else {
        println!("{path}");
        eprintln!("{said}");
    }
}

fn open_command(path: &str) -> String {
    format!("atlas {}", shown_to_type(path))
}

/// `path` as it is typed: with `~` when nothing in it needs quoting.
fn shown_to_type(path: &str) -> String {
    let short = say::path(path);
    if short
        .chars()
        .all(|c| c.is_alphanumeric() || "_-./~".contains(c))
    {
        short
    } else {
        atlas_core::heavy::sh_quote(path)
    }
}

async fn dispatch(command: WtCommands, json: bool) -> Result<(), Refusal> {
    match command {
        WtCommands::New {
            name,
            from,
            repo,
            dry_run,
            open,
            agent,
            prompt,
            ..
        } => {
            let req = new::New {
                name: &name,
                from: from.as_deref(),
                dry_run,
            };
            let shown = open.then_some((agent.as_str(), prompt.as_deref()));
            make(repo, req, shown, json).await?;
        }
        WtCommands::Ls { repo: arg, .. } => {
            let (ctx, repo, _) = context(arg).await?;
            let rows = repo::ls(&ctx.base, &repo).await?;
            if json {
                print(&json!({"ok": true, "worktrees": rows}));
            } else {
                print!("{}", list(Out::stdout(), &rows));
            }
        }
        WtCommands::Path { name, repo, .. } => {
            let (_, repo, _) = context(repo).await?;
            let path = &repo.get(&name)?.path;
            if json {
                print(&json!({"ok": true, "path": path}));
            } else {
                println!("{}", path.display());
            }
        }
        WtCommands::Save {
            name,
            repo,
            local,
            dry_run,
            ..
        } => save_work(repo, name.as_deref(), local, dry_run, json).await?,
        WtCommands::Done {
            name,
            repo,
            dry_run,
            ..
        } => {
            let (ctx, repo, _) = context(repo).await?;
            let waiting = (!json).then(|| atlas_look::busy(t!("cmd_link_wt_removing")));
            let done = done::done(&ctx, &repo, &name, dry_run).await?;
            drop(waiting);
            if json {
                print(&document(&done)?);
            } else {
                print!("{}", removed(Out::stdout(), &done, &name));
            }
        }
        WtCommands::Restore {
            name,
            repo,
            dry_run,
            ..
        } => {
            let (ctx, repo, _) = context(repo).await?;
            let waiting = (!json).then(|| atlas_look::busy(t!("cmd_link_wt_restoring")));
            let back = journal::restore(&ctx, &repo, &name, dry_run).await?;
            drop(waiting);
            if json {
                print(&document(&back)?);
            } else {
                let out = Out::stdout();
                let from = match back.from {
                    "journal" => t!("cmd_link_wt_from_journal"),
                    "backup" => t!("cmd_link_wt_from_backup"),
                    _ => t!("cmd_link_wt_from_interrupted"),
                };
                let (mark, said) = if dry_run {
                    (Mark::Off, t!("cmd_link_wt_can_return"))
                } else {
                    (Mark::Done, t!("cmd_link_wt_back"))
                };
                let said = result(out, mark, &back.name, &said, &[from]);
                let next = (!dry_run).then(|| open_command(&back.path));
                folder(&back.path, &said, next.as_deref());
            }
        }
        WtCommands::Gc {
            repo, apply, idle, ..
        } => {
            let idle = Duration::from_secs(idle.saturating_mul(3600));
            collect(repo, apply, idle, json).await?
        }
        WtCommands::Adopt {
            repo,
            dry_run,
            dead_sessions,
            ..
        } => move_in(repo, dry_run, dead_sessions, json).await?,
        // The rest is `super`'s.
        _ => {}
    }
    Ok(())
}

async fn make(
    arg: Option<String>,
    req: new::New<'_>,
    open: Option<(&str, Option<&str>)>,
    json: bool,
) -> Result<(), Refusal> {
    let (ctx, repo, _) = context(arg).await?;
    let (name, dry_run) = (req.name, req.dry_run);
    let started = Instant::now();
    let waiting = (!json).then(|| atlas_look::busy(t!("cmd_link_wt_making")));
    let made = new::new(&ctx, &repo, req).await?;
    drop(waiting);
    // An install nobody declared is reported, not refused: the worktree is made.
    if made.setup["ok"] == false && made.setup["folders"].is_null() {
        return Err(Refusal::new(
            "wt.setup_failed",
            format!(
                "{}: {}",
                made.path,
                made.setup["output"].as_str().unwrap_or_default()
            ),
            Some(format!("atlas work new {name}")),
        ));
    }
    if json {
        print(&document(&made)?);
    } else {
        let out = if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
            Out::stdout()
        } else {
            Out::stderr()
        };
        let mut facts = vec![say::took(started.elapsed().as_secs_f64())];
        let (mark, said) = if dry_run {
            (Mark::Off, t!("cmd_link_wt_would_make"))
        } else if made.created {
            facts.push(t!("cmd_link_wt_database"));
            if let Some(minutes @ 60..) = made.base_age_secs.map(|s| s / 60) {
                facts.push(t!("cmd_link_wt_base_age", minutes = minutes));
            }
            (Mark::Done, t!("cmd_link_wt_ready"))
        } else {
            (Mark::Done, t!("cmd_link_wt_there"))
        };
        let mut said = result(out, mark, &made.name, &said, &facts);
        if made.setup["ok"] == false {
            let why = made.setup["message"].as_str().unwrap_or_default();
            let failed = format!("{} {why}", t!("cmd_link_wt_setup_failed"));
            said = format!("{said}\n{}", out.said(Mark::Needs, &failed));
        }
        let next = (!dry_run).then(|| open_command(&made.path));
        folder(&made.path, &said, next.as_deref());
    }
    if let Some((agent, prompt)) = open
        && !dry_run
    {
        open_in_desktop(&made.path, agent, prompt)?;
    }
    Ok(())
}

async fn save_work(
    arg: Option<String>,
    name: Option<&str>,
    local: bool,
    dry_run: bool,
    json: bool,
) -> Result<(), Refusal> {
    let (_, repo, here) = context(arg).await?;
    let tree = match name {
        Some(n) => repo.get(n)?,
        None => repo.at(&here).await?,
    };
    let waiting = (!json).then(|| atlas_look::busy(t!("cmd_link_wt_saving")));
    let saved = save::save(tree, local, dry_run).await?;
    drop(waiting);
    if json {
        print(&document(&saved)?);
    } else {
        print!(
            "{}",
            kept_safe(Out::stdout(), &saved, &tree.name(), dry_run)
        );
    }
    Ok(())
}

fn kept_safe(out: Out, saved: &save::Saved, name: &str, dry_run: bool) -> String {
    let reference = saved.reference.trim_start_matches("refs/");
    let place = match &saved.remote {
        Some(remote) => t!(
            "cmd_link_wt_on_remote",
            reference = reference,
            remote = remote.as_str()
        ),
        None => t!("cmd_link_wt_only_disk", reference = reference),
    };
    let (mark, said) = if dry_run {
        (Mark::Off, t!("cmd_link_wt_would_save"))
    } else {
        (Mark::Done, t!("cmd_link_wt_saved"))
    };
    let mut lines = vec![result(out, mark, name, &said, &[place])];
    if !saved.not_sent.is_empty() {
        let files = saved.not_sent.join(", ");
        let text = t!("cmd_link_wt_not_sent", files = files.as_str());
        lines.push(out.said(Mark::Needs, &text));
    }
    if !dry_run {
        let command = format!("atlas work restore {}", atlas_core::heavy::sh_quote(name));
        lines.push(out.next(&command, ""));
    }
    lines.push(String::new());
    lines.join("\n")
}

fn removed(out: Out, done: &done::Done, asked: &str) -> String {
    let why = safe_why(Some(done.proof));
    let (mark, said, command) = if done.removed {
        (Mark::Done, t!("cmd_link_wt_removed"), "restore")
    } else {
        (Mark::Off, t!("cmd_link_wt_can_remove"), "done")
    };
    let mut facts = vec![why];
    if done.removed && done.branch.is_some() {
        facts.push(t!("cmd_link_wt_branch_stays"));
    }
    let command = format!(
        "atlas work {command} {}",
        atlas_core::heavy::sh_quote(asked)
    );
    let lines = [
        result(out, mark, &done.name, &said, &facts),
        under(&out.dim(&say::path(&done.path))),
        out.next(&command, ""),
        String::new(),
    ];
    lines.join("\n")
}

/// Every worktree: a mark for the main checkout, what is not committed, and where it is.
fn list(out: Out, rows: &[Value]) -> String {
    let table: Vec<[String; 3]> = rows
        .iter()
        .map(|r| {
            let text = |k: &str| r[k].as_str().unwrap_or("-");
            let (mark, state) = match r["dirty"].as_bool() {
                Some(true) => (Mark::Needs, t!("cmd_link_wt_not_committed")),
                Some(false) => (Mark::Off, String::new()),
                None => (Mark::Needs, t!("cmd_link_wt_unreadable")),
            };
            [
                format!("{} {}", out.mark(mark), say::cut(text("branch"), 40)),
                out.dim(&state),
                out.dim(&say::path(text("path"))),
            ]
        })
        .collect();
    // A path is there to be copied: the rows are not cut.
    let wide = Out {
        width: usize::MAX,
        ..out
    };
    wide.columns(2, &table)
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
}

/// How long after the start a person's `clean` still measures; the answer is there within ten seconds.
const MEASURE_WITHIN: Duration = Duration::from_millis(6500);

async fn collect(
    arg: Option<String>,
    apply: bool,
    idle: Duration,
    json: bool,
) -> Result<(), Refusal> {
    let waiting = Mutex::new((!json).then(|| atlas_look::busy(t!("cmd_link_wt_gc_looking"))));
    let stop_waiting = || drop(waiting.lock().unwrap_or_else(|e| e.into_inner()).take());
    let (ctx, repo, _) = context(arg).await?;
    let each = |row: &gc::Row| {
        if !json {
            stop_waiting();
            println!("{}", done_line(Out::stdout(), row));
        }
    };
    // A program and `--apply` get whole sizes; a person who only looks gets an answer in time.
    let within = (!json && !apply).then_some(MEASURE_WITHIN);
    let rows = gc::gc(&ctx, &repo, apply, idle, within, &each).await?;
    stop_waiting();
    if json {
        print(&json!({"ok": true, "applied": apply, "worktrees": rows}));
    } else {
        print!("{}", gc_report(Out::stdout(), &rows, apply));
    }
    Ok(())
}

/// A size as far as it is known: nothing, `at least 40 MB`, `40 MB`.
fn measured(bytes: u64, at_least: bool) -> String {
    match (bytes, at_least) {
        // Under a megabyte says nothing a person acts on.
        (..0x10_0000, _) => String::new(),
        (_, true) => t!("cmd_link_wt_gc_at_least", size = say::size(bytes)),
        _ => say::size(bytes),
    }
}

/// One line of `--apply`, as it happens.
fn done_line(out: Out, row: &gc::Row) -> String {
    let size = say::size(row.bytes);
    match row.action {
        gc::Action::Remove => result(
            out,
            Mark::Done,
            &row.name,
            &t!("cmd_link_wt_removed"),
            &Vec::from_iter(Some(measured(row.bytes, false)).filter(|s| !s.is_empty())),
        ),
        gc::Action::Trim => result(
            out,
            Mark::Done,
            &row.name,
            &t!("cmd_link_wt_gc_trimmed", size = size),
            &[],
        ),
        gc::Action::Keep => result(
            out,
            Mark::Needs,
            &row.name,
            &t!("cmd_link_wt_gc_kept_one"),
            &[kept_why(row.reason)],
        ),
    }
}

fn safe_why(proof: Option<done::Proof>) -> String {
    match proof {
        Some(done::Proof::MergedPr) => t!("cmd_link_wt_gc_why_merged"),
        Some(done::Proof::Saved) => t!("cmd_link_wt_gc_why_saved"),
        _ => t!("cmd_link_wt_gc_why_on_base"),
    }
}

fn kept_why(reason: Option<&str>) -> String {
    match reason {
        None => t!("cmd_link_wt_gc_kept_not_landed"),
        Some("wt.locked") => t!("cmd_link_wt_gc_kept_held"),
        Some("wt.process") => t!("cmd_link_wt_gc_kept_process"),
        Some("wt.pr_open") => t!("cmd_link_wt_gc_kept_pr"),
        Some("wt.nested") => t!("cmd_link_wt_gc_kept_nested"),
        Some(
            "wt.dirty" | "wt.untracked" | "wt.unpushed" | "wt.env" | "wt.staged" | "wt.conflict"
            | "wt.submodule",
        ) => t!("cmd_link_wt_gc_kept_work"),
        Some(_) => t!("cmd_link_wt_gc_kept_unknown"),
    }
}

/// The groups a person reads: what can go and why, what gives bytes back, and why the rest stays.
fn gc_report(out: Out, rows: &[gc::Row], applied: bool) -> String {
    let mut lines = Vec::new();
    let of = |action: gc::Action| rows.iter().filter(move |r| r.action == action);
    // With `--apply` each was said as it happened.
    if !applied {
        for (action, mark) in [
            (gc::Action::Remove, Mark::Done),
            (gc::Action::Trim, Mark::Off),
        ] {
            let n = of(action).count();
            if n == 0 {
                continue;
            }
            let title = if action == gc::Action::Remove {
                t!("cmd_link_wt_gc_can_remove", n = n)
            } else {
                t!("cmd_link_wt_gc_gives_back", n = n)
            };
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("  {}", out.strong(&title)));
            let table: Vec<[String; 3]> = of(action)
                .map(|r| {
                    let why = match (action, r.folders.len()) {
                        (gc::Action::Remove, _) => safe_why(r.proof),
                        (_, 0..=3) => r.folders.join(", "),
                        (_, n) => format!("{} +{}", r.folders[..3].join(", "), n - 3),
                    };
                    [
                        format!("{} {}", out.mark(mark), say::cut(&r.name, 36)),
                        out.dim(&say::cut(&why, 40)),
                        out.dim(&measured(r.bytes, r.at_least)),
                    ]
                })
                .collect();
            lines.extend(out.columns(2, &table));
        }
    }
    let mut kept: Vec<(String, usize)> = Vec::new();
    for r in of(gc::Action::Keep) {
        let why = kept_why(r.reason);
        match kept.iter_mut().find(|(w, _)| *w == why) {
            Some((_, n)) => *n += 1,
            None => kept.push((why, 1)),
        }
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    if !kept.is_empty() {
        kept.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let why: Vec<String> = kept.iter().map(|(w, n)| format!("{n} {w}")).collect();
        lines.extend(wrapped(
            out,
            &t!("cmd_link_wt_gc_stay", why = why.join(" · ")),
        ));
    }
    let total: u64 = rows.iter().map(|r| r.bytes).sum();
    if applied {
        let said = t!("cmd_link_wt_gc_freed_total", size = say::size(total));
        lines.push(out.line(Mark::Done, &said));
    } else if rows.iter().any(|r| r.action != gc::Action::Keep) {
        let size = measured(total, rows.iter().any(|r| r.at_least));
        let why = if size.is_empty() {
            String::new()
        } else {
            t!("cmd_link_wt_gc_frees", size = size)
        };
        lines.push(out.next("atlas work clean --apply", &why));
    } else {
        lines.push(out.line(Mark::Done, &t!("cmd_link_wt_gc_nothing")));
    }
    lines.push(String::new());
    lines.join("\n")
}

/// `text` on as many dim lines as the width asks for.
fn wrapped(out: Out, text: &str) -> Vec<String> {
    let room = out.width.saturating_sub(2);
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.is_empty() => line.push_str(word),
            Some(line) if atlas_look::cells(line) + 1 + atlas_look::cells(word) <= room => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines.iter().map(|l| format!("  {}", out.dim(l))).collect()
}

async fn move_in(
    arg: Option<String>,
    dry_run: bool,
    dead_sessions: bool,
    json: bool,
) -> Result<(), Refusal> {
    let (ctx, repo, _) = context(arg).await?;
    let waiting = (!json).then(|| atlas_look::busy(t!("cmd_link_wt_moving")));
    let (home, rows) = adopt::adopt(&ctx, &repo, dry_run, dead_sessions).await?;
    drop(waiting);
    if json {
        print(&json!({"ok": true, "home": home, "worktrees": rows}));
    } else {
        let out = Out::stdout();
        for r in &rows {
            let path = say::path(&r.path);
            if r.reasons.is_empty() {
                let mark = if dry_run { Mark::Off } else { Mark::Done };
                println!("{}", out.said(mark, &path));
                println!("{}", out.next(&say::path(&r.to), ""));
            } else {
                println!("{}", out.said(Mark::Needs, &path));
                println!("    {}", out.dim(&r.reasons.join(" · ")));
            }
        }
        let stay = rows.iter().filter(|r| !r.reasons.is_empty()).count();
        let go = rows.len() - stay;
        println!("\n  {}", t!("cmd_link_wt_adopted", go = go, stay = stay));
    }
    Ok(())
}

/// Shows the worktree in a running Atlas Desktop and starts the agent there; closed, the worktree is ready anyway.
fn open_in_desktop(path: &str, agent: &str, prompt: Option<&str>) -> Result<(), Refusal> {
    if !desktop_running() {
        eprintln!("{}", t!("cmd_link_wt_not_opened"));
        return Ok(());
    }
    let ask = |cmd: &str, args: Value| {
        call(cmd, args, Duration::from_secs(60)).map_err(|e| Refusal::from(e.to_string()))
    };
    ask("project_open", json!({"path": path}))?;
    if agent != "blank" {
        ask(
            "terminal_create",
            json!({"worktree": path, "agent": agent, "prompt": prompt}),
        )?;
    }
    Ok(())
}
