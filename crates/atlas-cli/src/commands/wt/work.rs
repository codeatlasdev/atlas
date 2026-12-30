//! The commands that work with Atlas Desktop closed: parse, call `atlas_work::worktrees`, print.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use atlas_i18n::t;
use atlas_work::worktrees::repo::{self, Caller, Ctx, Refusal, Repo};
use atlas_work::worktrees::{adopt, done, gc, journal, new, save};
use serde::Serialize;
use serde_json::{Value, json};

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
        eprintln!("{said}\n  {}", r.message);
        if let Some(next) = &r.next {
            eprintln!("{}", t!("cmd_link_wt_next", command = next.as_str()));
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
                for r in rows {
                    let text = |k: &str| r[k].as_str().unwrap_or("-").to_string();
                    let dirty = match r["dirty"].as_bool() {
                        Some(true) => "*",
                        Some(false) => " ",
                        None => "?",
                    };
                    println!("{dirty} {}\t{}", text("branch"), text("path"));
                }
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
            let out = done::done(&ctx, &repo, &name, dry_run).await?;
            if json {
                print(&document(&out)?);
            } else if out.removed {
                println!("{}", t!("cmd_link_wt_removed", path = out.path.as_str()));
            } else {
                println!("{}", t!("cmd_link_wt_can_remove", path = out.path.as_str()));
            }
        }
        WtCommands::Restore {
            name,
            repo,
            dry_run,
            ..
        } => {
            let (ctx, repo, _) = context(repo).await?;
            let back = journal::restore(&ctx, &repo, &name, dry_run).await?;
            if json {
                print(&document(&back)?);
            } else {
                println!("{}", back.path);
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
    let made = new::new(&ctx, &repo, req).await?;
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
        println!("{}", made.path);
        if made.setup["ok"] == false {
            let why = made.setup["message"].as_str().unwrap_or_default();
            eprintln!("{}\n{why}", t!("cmd_link_wt_setup_failed"));
        }
        if made.created {
            eprintln!("{}", t!("cmd_link_wt_database"));
            if let Some(secs) = made.base_age_secs {
                eprintln!("{}", t!("cmd_link_wt_base_age", minutes = secs / 60));
            }
        }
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
    let saved = save::save(tree, local, dry_run).await?;
    if json {
        print(&document(&saved)?);
    } else {
        println!(
            "{}",
            t!("cmd_link_wt_saved", reference = saved.reference.as_str())
        );
        if saved.remote.is_none() {
            println!("{}", t!("cmd_link_wt_only_disk"));
        }
        if !saved.not_sent.is_empty() {
            let files = saved.not_sent.join(", ");
            println!("{}", t!("cmd_link_wt_not_sent", files = files.as_str()));
        }
    }
    Ok(())
}

async fn collect(
    arg: Option<String>,
    apply: bool,
    idle: Duration,
    json: bool,
) -> Result<(), Refusal> {
    let (ctx, repo, _) = context(arg).await?;
    let each = |row: &gc::Row| {
        if !json {
            println!("{}", done_line(row));
        }
    };
    let rows = gc::gc(&ctx, &repo, apply, idle, &each).await?;
    if json {
        print(&json!({"ok": true, "applied": apply, "worktrees": rows}));
    } else {
        print!("{}", gc_report(&rows, apply));
    }
    Ok(())
}

fn size(bytes: u64) -> String {
    match bytes >> 20 {
        mb if mb < 1024 => format!("{mb} MB"),
        mb => format!(
            "{} GB",
            crate::numfmt::fixed(atlas_i18n::lang(), mb as f64 / 1024.0, 1)
        ),
    }
}

/// One line of `--apply`, as it happens.
fn done_line(row: &gc::Row) -> String {
    let (name, size) = (row.name.as_str(), size(row.bytes));
    match row.action {
        gc::Action::Remove => t!("cmd_link_wt_gc_removed", name = name, size = size),
        gc::Action::Trim => t!("cmd_link_wt_gc_trimmed", name = name, size = size),
        gc::Action::Keep => t!(
            "cmd_link_wt_gc_kept_one",
            name = name,
            why = kept_why(row.reason)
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
fn gc_report(rows: &[gc::Row], applied: bool) -> String {
    let mut out = Vec::new();
    let of = |action: gc::Action| rows.iter().filter(move |r| r.action == action);
    // With `--apply` each was said as it happened.
    if !applied {
        let remove = of(gc::Action::Remove).count();
        if remove > 0 {
            out.push(t!("cmd_link_wt_gc_can_remove", n = remove));
            for r in of(gc::Action::Remove) {
                out.push(format!(
                    "  {}  {}  {}",
                    r.name,
                    safe_why(r.proof),
                    size(r.bytes)
                ));
            }
        }
        let trim = of(gc::Action::Trim).count();
        if trim > 0 {
            out.push(t!("cmd_link_wt_gc_gives_back", n = trim));
            for r in of(gc::Action::Trim) {
                let folders = match r.folders.len() {
                    0..=3 => r.folders.join(", "),
                    n => format!("{} +{}", r.folders[..3].join(", "), n - 3),
                };
                out.push(format!("  {}  {folders}  {}", r.name, size(r.bytes)));
            }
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
    if !kept.is_empty() {
        kept.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let why: Vec<String> = kept.iter().map(|(w, n)| format!("{n} {w}")).collect();
        out.push(t!("cmd_link_wt_gc_stay", why = why.join(", ")));
    }
    let total: u64 = rows.iter().map(|r| r.bytes).sum();
    let total = size(total);
    if applied {
        out.push(t!("cmd_link_wt_gc_freed_total", size = total));
    } else if rows.iter().any(|r| r.action != gc::Action::Keep) {
        out.push(t!("cmd_link_wt_gc_to_do", size = total));
    } else {
        out.push(t!("cmd_link_wt_gc_nothing"));
    }
    out.join("\n") + "\n"
}

async fn move_in(
    arg: Option<String>,
    dry_run: bool,
    dead_sessions: bool,
    json: bool,
) -> Result<(), Refusal> {
    let (ctx, repo, _) = context(arg).await?;
    let (home, rows) = adopt::adopt(&ctx, &repo, dry_run, dead_sessions).await?;
    if json {
        print(&json!({"ok": true, "home": home, "worktrees": rows}));
    } else {
        for r in &rows {
            if r.reasons.is_empty() {
                println!("{} -> {}", r.path, r.to);
            } else {
                // i18n-ignore: a mark, a path and the reasons
                println!("x {}\n  {}", r.path, r.reasons.join("\n  "));
            }
        }
        let stay = rows.iter().filter(|r| !r.reasons.is_empty()).count();
        let go = rows.len() - stay;
        println!("{}", t!("cmd_link_wt_adopted", go = go, stay = stay));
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
