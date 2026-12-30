//! `atlas doctor`: the install checks (plain), `--hygiene` (the processes Atlas tagged whose owner
//! is gone, and the disk it owns, per project) and `--bundle` (`doctor_bundle`).
//! `--data` checks the state files the app keeps, with the rules the app loads them by (`atlas_core::state`);
//! `--fix` repairs them, keeping a copy.
//! `--hygiene` looks by default (`--dry-run`); `--fix` ends the orphans and frees what
//! Atlas created (registered temp dirs and caches over their caps, rotated logs). Never removes
//! `target/`, `node_modules`, worktrees or any file Atlas did not create.

use std::path::PathBuf;

use anyhow::Result;
use atlas_core::hygiene::caches::{self, CacheReport, Cleaner};
use atlas_core::hygiene::{self, Fixed, Registry, Report};
use atlas_core::launch_services;
use atlas_core::state::{FileReport, Status};
use atlas_i18n::t_in;
use atlas_look::Mark;
use clap::Args;

use super::AtlasCommand;

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("scope").args(["hygiene", "data"])))]
pub struct DoctorArgs {
    /// Check the files Atlas Desktop keeps its projects and workspace in
    #[arg(long)]
    pub data: bool,

    /// Orphaned processes and disk use per project (without it: the install checks)
    #[arg(long)]
    pub hygiene: bool,

    /// With --hygiene or --data: say what would be done and change nothing (the default)
    #[arg(long, conflicts_with = "fix", requires = "scope")]
    pub dry_run: bool,

    /// With --hygiene: end the orphaned processes and free the disk Atlas owns. With --data: repair the files
    #[arg(long, requires = "scope")]
    pub fix: bool,

    /// The diagnostics bundle (what Atlas Desktop's "Copy details" copies): distro, session, GPU,
    /// packaging, crashes, versions and the log tails, redacted. Attach it to a bug report.
    /// With `--json`, the app's payload.
    #[arg(long, conflicts_with_all = ["hygiene", "data", "dry_run", "fix"])]
    pub bundle: bool,
    /// Machine-readable output
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for DoctorArgs {
    async fn run(self) -> Result<()> {
        if self.bundle {
            return super::doctor_bundle::run(self.json).await;
        }
        if self.data {
            let reports = data_reports(&atlas_core::paths::atlas_home(), self.fix);
            if self.json {
                let v = serde_json::json!({ "files": reports });
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                print!("{}", render_data(atlas_i18n::lang(), &reports, self.fix));
            }
            if reports.iter().any(|r| r.status.is_problem()) {
                std::process::exit(1);
            }
            return Ok(());
        }
        if !self.hygiene {
            use super::doctor_checks as dc;
            let facts = dc::Facts::gather().await;
            // `--json` is machine output: English whatever the display language.
            let checks = if self.json {
                dc::evaluate(&facts)
            } else {
                dc::evaluate_in(atlas_i18n::lang(), &facts)
            };
            if self.json {
                println!("{}", serde_json::to_string_pretty(&checks)?);
            } else {
                let out = atlas_look::Out::stdout();
                print!("{}", dc::render(out, atlas_i18n::lang(), &checks));
            }
            if checks.iter().any(|c| c.status == dc::Status::Fail) {
                std::process::exit(1);
            }
            return Ok(());
        }
        let registry = Registry::open();
        let base = atlas_core::paths::atlas_home();
        // The scan reads every process's environment and sizes directory trees: not on the runtime.
        let fix = self.fix;
        // Looked at, never changed (`--fix` does not trim a toolchain cache), and beside the report: both walk the disk.
        let toolchains = tokio::task::spawn_blocking(survey_caches);
        // What needs no size is said first: the walk takes seconds, and a reader with a deadline still learns it.
        let (registry, mut report, cleaners) = tokio::task::spawn_blocking(move || {
            let report = hygiene::look(&registry);
            (registry, report, scheduled_cleaners())
        })
        .await?;
        let tag = atlas_i18n::lang();
        if !self.json {
            print!("{}", render_found(tag, &report));
            print!("{}", render_cleaners(tag, cleaners.as_deref()));
        }
        let (report, fixed, stale_apps, unregistered) = tokio::task::spawn_blocking(move || {
            hygiene::measure(&registry, &base, &mut report);
            let fixed = fix.then(|| hygiene::fix(&registry, &base));
            // Here, not in `hygiene::fix`: its tests run it, and they must not reach the system's Launch Services.
            let stale = if cfg!(target_os = "macos") {
                launch_services::missing_atlas_apps(&launch_services::dump(), |p| {
                    // Only "not there" is gone: a path that cannot be asked about stays registered.
                    !matches!(p.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
                })
            } else {
                Vec::new()
            };
            let (removed, stale) = stale
                .into_iter()
                .partition::<Vec<_>, _>(|p| fix && launch_services::unregister(p));
            (report, fixed, stale, removed)
        })
        .await?;
        let caches = toolchains.await?;
        if self.json {
            let v = serde_json::json!({
                "report": report,
                "fixed": fixed,
                "staleApps": stale_apps,
                "unregistered": unregistered,
                "caches": caches,
                "cleaners": cleaners,
            });
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            print!("{}", render_disk(tag, &report, fixed.as_ref()));
            print!("{}", render_apps(tag, &stale_apps, &unregistered));
            print!("{}", render_caches(tag, &caches));
        }
        // A fix that could not end every orphan is an error the caller can script on.
        if fixed.as_ref().is_some_and(|f| !f.survivors.is_empty()) || fix && !stale_apps.is_empty()
        {
            std::process::exit(1);
        }
        Ok(())
    }
}

/// The state files under `base` (`~/.atlas`), checked and, with `fix`, repaired.
fn data_reports(base: &std::path::Path, fix: bool) -> Vec<FileReport> {
    use atlas_core::state::{check, projects, workspace};
    vec![
        check(&projects::path_in(base), &projects::SPEC, fix),
        check(&workspace::path_in(base), &workspace::SPEC, fix),
    ]
}

/// What one repair code did, for a person.
fn fix_text(tag: &str, code: &str) -> String {
    match code {
        "duplicate_project" => t_in!(tag, "cmd_doctor_data_fix_duplicate_project"),
        "bad_project" => t_in!(tag, "cmd_doctor_data_fix_bad_project"),
        "bad_field" => t_in!(tag, "cmd_doctor_data_fix_bad_field"),
        "duplicate_worktree" => t_in!(tag, "cmd_doctor_data_fix_duplicate_worktree"),
        "duplicate_group" => t_in!(tag, "cmd_doctor_data_fix_duplicate_group"),
        "duplicate_tab" => t_in!(tag, "cmd_doctor_data_fix_duplicate_tab"),
        "renamed_tab" => t_in!(tag, "cmd_doctor_data_fix_renamed_tab"),
        "duplicate_entry" => t_in!(tag, "cmd_doctor_data_fix_duplicate_entry"),
        "layout" => t_in!(tag, "cmd_doctor_data_fix_layout"),
        "orphan_tab" => t_in!(tag, "cmd_doctor_data_fix_orphan_tab"),
        "order" => t_in!(tag, "cmd_doctor_data_fix_order"),
        "active_tab" => t_in!(tag, "cmd_doctor_data_fix_active_tab"),
        other => other.to_string(),
    }
}

fn render_data(tag: &str, reports: &[FileReport], fix: bool) -> String {
    let mut o = String::new();
    for r in reports {
        let path = r.path.display().to_string();
        let line = match r.status {
            Status::Ok => t_in!(tag, "cmd_doctor_data_ok", path = path),
            Status::Missing => t_in!(tag, "cmd_doctor_data_missing", path = path),
            Status::Repairable => t_in!(tag, "cmd_doctor_data_repairable", path = path),
            Status::Repaired => t_in!(tag, "cmd_doctor_data_repaired", path = path),
            Status::Unreadable => t_in!(tag, "cmd_doctor_data_unreadable", path = path),
            Status::SetAside => t_in!(tag, "cmd_doctor_data_set_aside", path = path),
            Status::Newer => t_in!(tag, "cmd_doctor_data_newer", path = path),
            Status::Error => t_in!(tag, "cmd_doctor_data_error", path = path),
        };
        let mark = match r.status {
            Status::Ok | Status::Repaired => Mark::Done,
            Status::Missing => Mark::Off,
            Status::Unreadable | Status::Error => Mark::Failed,
            Status::Repairable | Status::SetAside | Status::Newer => Mark::Needs,
        };
        o.push_str(&atlas_look::Out::stdout().said(mark, &line));
        o.push('\n');
        if let Some(e) = &r.error {
            o.push_str(&format!("    {e}\n"));
        }
        for f in &r.fixes {
            o.push_str(&format!("    - {}: {}\n", fix_text(tag, f.code), f.id));
        }
        if let Some(copy) = &r.copy {
            let copy = copy.display().to_string();
            o.push_str(&t_in!(tag, "cmd_doctor_data_copy", path = copy));
            o.push('\n');
        } else {
            for copy in &r.copies {
                let copy = copy.display().to_string();
                o.push_str(&t_in!(tag, "cmd_doctor_data_old_copy", path = copy));
                o.push('\n');
            }
        }
    }
    if !fix
        && reports
            .iter()
            .any(|r| matches!(r.status, Status::Repairable | Status::Unreadable))
    {
        o.push_str(&t_in!(tag, "cmd_doctor_data_run_fix"));
        o.push('\n');
    }
    o
}

fn render_apps(tag: &str, stale: &[PathBuf], removed: &[PathBuf]) -> String {
    let mut o = String::new();
    for (heading, apps) in [
        (t_in!(tag, "cmd_doctor_stale_apps_removed"), removed),
        (t_in!(tag, "cmd_doctor_stale_apps_heading"), stale),
    ] {
        if !apps.is_empty() {
            o.push_str(&format!("{}\n", atlas_look::Out::stdout().strong(&heading)));
            for app in apps {
                o.push_str(&format!("  {}\n", app.display()));
            }
        }
    }
    o
}

/// The scheduled jobs that delete toolchain caches, `None` where jobs are not read.
fn scheduled_cleaners() -> Option<Vec<Cleaner>> {
    let jobs = caches::scheduled_jobs(&dirs::home_dir()?, caches::Os::current())?;
    Some(caches::cleaners(&jobs))
}

/// The toolchain caches of this machine.
fn survey_caches() -> Vec<CacheReport> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let procs = caches::running();
    let env = |name: &str| std::env::var(name).ok();
    let mut found = caches::survey(
        &caches::table(&env, &home, caches::Os::current()),
        &procs,
        hygiene::now_secs(),
        &atlas_core::sys::disk_free_pct,
    );
    if atlas_core::paths::which("docker").is_some() {
        let days = caches::keep_days(atlas_core::sys::disk_free_pct(&home));
        found.push(caches::docker(&procs, days));
    }
    found
}

fn render_cleaners(tag: &str, cleaners: Option<&[Cleaner]>) -> String {
    let mut o = String::new();
    if let Some(cleaners) = cleaners.filter(|c| !c.is_empty()) {
        o.push('\n');
        o.push_str(&atlas_look::Out::stdout().strong(&t_in!(tag, "cmd_doctor_cleaners_heading")));
        o.push('\n');
        for c in cleaners {
            o.push_str(&format!(
                "  {} ({}): {}\n",
                c.name,
                c.source,
                c.caches.join(", ")
            ));
        }
    }
    o
}

fn render_caches(tag: &str, found: &[CacheReport]) -> String {
    let mut o = String::new();
    if !found.is_empty() {
        o.push('\n');
        o.push_str(&atlas_look::Out::stdout().strong(&t_in!(tag, "cmd_doctor_caches_heading")));
        o.push('\n');
    }
    for c in found {
        let size = human(tag, c.bytes.unwrap_or(0));
        let line = match (&c.in_use, &c.candidates, &c.trim) {
            (Some(tool), _, _) => t_in!(tag, "cmd_doctor_cache_busy", id = c.id, tool = tool),
            (None, Some(k), _) => t_in!(
                tag,
                "cmd_doctor_cache_row",
                id = c.id,
                size = size,
                stale = human(tag, k.bytes),
                days = c.keep_days
            ),
            (None, None, trim) => t_in!(
                tag,
                "cmd_doctor_cache_engine",
                id = c.id,
                command = trim.as_deref().unwrap_or_default()
            ),
        };
        o.push_str(&format!("  {line}\n"));
        if c.age_by == Some("write") && c.candidates.as_ref().is_some_and(|k| k.bytes > 0) {
            o.push_str(&format!(
                "    {}\n",
                t_in!(tag, "cmd_doctor_cache_age_write")
            ));
        }
    }
    o
}

fn human(tag: &str, bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{} {}", crate::numfmt::fixed(tag, v, 1), UNITS[i])
    }
}

/// The text `atlas doctor --hygiene` prints, in `tag`.
#[cfg(test)]
pub fn render(tag: &str, r: &Report, fixed: Option<&Fixed>) -> String {
    render_found(tag, r) + &render_disk(tag, r, fixed)
}

/// The processes: what [`hygiene::look`] already knows.
fn render_found(tag: &str, r: &Report) -> String {
    let mut o = String::new();
    o.push_str(&t_in!(
        tag,
        "cmd_doctor_orphans",
        orphans = r.orphans.len(),
        live = r.live
    ));
    o.push('\n');
    for p in &r.orphans {
        o.push_str(&format!(
            "  {:>7}  {}  {}{}\n",
            p.pid,
            p.name,
            p.label.as_deref().unwrap_or(""),
            p.project
                .as_deref()
                .map(|x| format!("  ({x})"))
                .unwrap_or_default(),
        ));
    }
    if !atlas_core::procs::ENV_READABLE {
        o.push_str(&t_in!(tag, "cmd_doctor_env_unreadable"));
        o.push('\n');
    }
    o
}

fn render_disk(tag: &str, r: &Report, fixed: Option<&Fixed>) -> String {
    let mut o = String::new();
    o.push('\n');
    o.push_str(&t_in!(tag, "cmd_doctor_disk_heading"));
    o.push('\n');
    if r.projects.is_empty() {
        o.push_str(&t_in!(tag, "cmd_doctor_no_projects"));
        o.push('\n');
    }
    for p in &r.projects {
        let wt: u64 = p.worktrees.iter().map(|(_, b)| b).sum();
        // The folder names and the worktree term are what the person looks for on disk: not translated.
        o.push_str(&format!(
            "  {}\n    target {}  node_modules {}  .logs {}  worktrees {} ({})\n",
            p.root,
            human(tag, p.target),
            human(tag, p.node_modules),
            human(tag, p.logs),
            human(tag, wt),
            p.worktrees.len()
        ));
    }
    let indexed: Vec<&String> = r.projects.iter().flat_map(|p| &p.indexed).collect();
    if !indexed.is_empty() {
        o.push('\n');
        o.push_str(&t_in!(tag, "cmd_doctor_indexed_heading"));
        o.push('\n');
        for d in &indexed {
            o.push_str(&format!("  {d}\n"));
        }
    }
    if !r.dirs.is_empty() {
        o.push('\n');
        o.push_str(&t_in!(tag, "cmd_doctor_dirs_heading"));
        o.push('\n');
        for d in &r.dirs {
            let (path, size, cap) = (&d.path, human(tag, d.bytes), human(tag, d.cap_bytes));
            o.push_str(&if d.orphaned {
                t_in!(
                    tag,
                    "cmd_doctor_dir_row_orphaned",
                    path = path,
                    size = size,
                    cap = cap
                )
            } else {
                t_in!(
                    tag,
                    "cmd_doctor_dir_row",
                    path = path,
                    size = size,
                    cap = cap
                )
            });
            o.push('\n');
        }
    }
    o + &render_outcome(tag, r, fixed, indexed.len())
}

/// What the run did, or what `--fix` would do.
fn render_outcome(tag: &str, r: &Report, fixed: Option<&Fixed>, indexed: usize) -> String {
    let mut o = String::new();
    o.push('\n');
    match fixed {
        None => {
            let mut sentences = vec![t_in!(
                tag,
                "cmd_doctor_dry_run",
                count = r.orphans.len(),
                size = human(tag, r.freeable.bytes)
            )];
            if indexed > 0 {
                sentences.push(t_in!(tag, "cmd_doctor_dry_run_marker", count = indexed));
            }
            sentences.push(t_in!(tag, "cmd_doctor_dry_run_yours"));
            o.push_str(&sentences.join(" "));
            o.push('\n');
        }
        Some(f) => {
            let mut sentences = vec![t_in!(
                tag,
                "cmd_doctor_fixed",
                count = f.reaped,
                size = human(tag, f.freed.bytes)
            )];
            if !f.marked.is_empty() {
                sentences.push(t_in!(
                    tag,
                    "cmd_doctor_fixed_marked",
                    count = f.marked.len()
                ));
            }
            o.push_str(&sentences.join(" "));
            o.push('\n');
            if !f.survivors.is_empty() {
                o.push_str(&t_in!(
                    tag,
                    "cmd_doctor_survivors",
                    pids = format!("{:?}", f.survivors)
                ));
                o.push('\n');
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's incident file: `--data` says what is wrong and changes nothing, `--fix` repairs it and names the
    /// copy, a second `--fix` finds nothing.
    #[test]
    fn doctor_data_reports_then_repairs_a_repeated_project_and_keeps_a_copy() {
        let home = tempfile::tempdir().unwrap();
        let path = atlas_core::state::projects::path_in(home.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let broken = r#"[{"id":"b7","root":"/atlas","added":"a","branch":"x"},{"id":"b7","root":"/atlas","added":"b"}]"#;
        std::fs::write(&path, broken).unwrap();

        let dry = data_reports(home.path(), false);
        assert_eq!(dry[0].status, Status::Repairable);
        assert_eq!(dry[0].fixes[0].code, "duplicate_project");
        assert_eq!(dry[1].status, Status::Missing);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);

        let fixed = data_reports(home.path(), true);
        assert_eq!(fixed[0].status, Status::Repaired);
        let copy = fixed[0].copy.clone().unwrap();
        assert_eq!(std::fs::read_to_string(copy).unwrap(), broken);
        assert!(render_data("en", &fixed, true).contains("b7"));

        let again = data_reports(home.path(), true);
        assert_eq!(again[0].status, Status::Ok);
        assert!(!again.iter().any(|r| r.status.is_problem()));
    }
    use atlas_core::hygiene::{Freed, Orphan, ProjectDisk};

    #[test]
    fn sizes_are_human_readable_at_every_magnitude() {
        assert_eq!(human("en", 0), "0 B");
        assert_eq!(human("en", 1023), "1023 B");
        assert_eq!(human("en", 1024), "1.0 KiB");
        assert_eq!(human("en", 5 * 1024 * 1024 + 512 * 1024), "5.5 MiB");
        assert_eq!(human("pt-BR", 5 * 1024 * 1024 + 512 * 1024), "5,5 MiB");
        assert_eq!(human("en", 3 << 30), "3.0 GiB");
        assert_eq!(human("en", 5000 << 30), "5000.0 GiB");
    }

    fn report() -> Report {
        Report {
            orphans: vec![Orphan {
                pid: 4242,
                start: 1,
                name: "chrome".into(),
                session: "s".into(),
                kind: None,
                label: Some("agent".into()),
                project: Some("/p".into()),
            }],
            live: 3,
            projects: vec![ProjectDisk {
                root: "/p".into(),
                name: "p".into(),
                target: 2 << 20,
                node_modules: 0,
                logs: 10,
                worktrees: vec![("a".into(), 1 << 20)],
                indexed: vec!["/p/target".into(), "/p/node_modules".into()],
            }],
            dirs: vec![],
            freeable: Freed {
                bytes: 7 << 20,
                ..Freed::default()
            },
        }
    }

    #[test]
    fn a_dry_run_names_the_orphan_the_disk_and_the_promise_not_to_touch_user_files() {
        let t = render("en", &report(), None);
        assert!(
            t.contains("Orphaned processes: 1 (3 processes of live sessions"),
            "{t}"
        );
        assert!(t.contains("4242  chrome  agent  (/p)"), "{t}");
        assert!(t.contains("target 2.0 MiB"), "{t}");
        assert!(t.contains("worktrees 1.0 MiB (1)"), "{t}");
        assert!(
            t.contains("Dry run: --fix would end 1 process and free 7.0 MiB (registered dirs and rotated logs)."),
            "{t}"
        );
        assert!(t.contains("Indexed by Spotlight"), "{t}");
        assert!(t.contains("  /p/target\n"), "{t}");
        assert!(t.contains("marker to 2 folders"), "{t}");
        assert!(t.contains("they are never removed"), "{t}");
    }

    #[test]
    fn a_fix_reports_what_it_ended_and_what_would_not_die() {
        let fixed = Fixed {
            reaped: 2,
            survivors: vec![9],
            freed: Freed {
                bytes: 1024,
                ..Freed::default()
            },
            marked: vec!["/p/target".into()],
        };
        let t = render("en", &report(), Some(&fixed));
        assert!(
            t.contains("Ended 2 processes, freed 1.0 KiB. Added a never-index marker to 1 folder."),
            "{t}"
        );
        assert!(t.contains("Still running after SIGKILL: [9]"), "{t}");
        assert!(!t.contains("Dry run"), "{t}");
    }

    #[test]
    fn the_json_output_carries_the_keys_the_desktop_panel_reads() {
        // The desktop deserializes this same value (`Report` is the one producer).
        let v = serde_json::to_value(report()).unwrap();
        for k in ["orphans", "live", "projects", "dirs", "freeable"] {
            assert!(v.get(k).is_some(), "missing {k}: {v}");
        }
        assert_eq!(v["orphans"][0]["pid"], 4242);
        assert_eq!(v["projects"][0]["node_modules"], 0);
        assert_eq!(v["freeable"]["bytes"], 7 << 20);
        assert_eq!(v["projects"][0]["indexed"][0], "/p/target");
    }
}
