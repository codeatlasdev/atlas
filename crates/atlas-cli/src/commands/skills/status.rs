use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use atlas_skills::{SkillState, embedded, retired};

use super::targets;

pub fn handle(global: bool, json: bool) -> Result<()> {
    let available = embedded::all();
    let mut report = Vec::new();
    for (i, target) in targets(global)?.into_iter().enumerate() {
        let leftovers = retired::leftovers(&target.dir, &target.manifest)?;
        // The first place is where `skills install` writes: always shown. The others only exist
        // once an agent is set up.
        if i > 0 && !target.dir.is_dir() && leftovers.is_empty() {
            continue;
        }
        let skills: Vec<_> = available
            .iter()
            .map(|s| {
                (
                    s,
                    s.state_in(&target.dir),
                    embedded::installed_version(&target.dir, &s.name),
                )
            })
            .collect();
        report.push((target, skills, leftovers));
    }

    if json {
        let targets: Vec<_> = report
            .iter()
            .map(|(target, skills, leftovers)| {
                let skills: Vec<_> = skills
                    .iter()
                    .map(|(s, state, installed)| {
                        let state = match state {
                            SkillState::UpToDate => "up_to_date",
                            SkillState::Outdated => "outdated",
                            SkillState::Missing => "missing",
                        };
                        serde_json::json!({
                            "name": s.name, "bundled": s.version, "installed": installed,
                            "state": state,
                        })
                    })
                    .collect();
                let leftovers: Vec<_> = leftovers
                    .iter()
                    .map(|l| {
                        serde_json::json!({
                            "name": l.name, "path": l.path, "removable": l.removable,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "id": target.id, "dir": target.dir, "skills": skills, "leftovers": leftovers,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "targets": targets })
        );
        return Ok(());
    }

    let out = Out::stdout();
    let mut outdated = 0;
    let mut leftover_count = 0;
    for (target, skills, leftovers) in &report {
        let mut rows = Vec::new();
        let mut present = 0;
        for (s, state, installed) in skills {
            let have = installed.as_deref().unwrap_or("?");
            let (mark, version) = match state {
                SkillState::UpToDate => (Mark::Done, have.to_string()),
                SkillState::Outdated => {
                    outdated += 1;
                    let version = if have == s.version {
                        format!("{have}  {}", t!("cmd_skills_changed"))
                    } else {
                        format!("{have} → {}", s.version)
                    };
                    (Mark::Needs, version)
                }
                SkillState::Missing => (Mark::Off, s.version.clone()),
            };
            present += usize::from(*state != SkillState::Missing);
            rows.push([
                format!("{} {}", out.mark(mark), out.strong(&s.name)),
                out.dim(&version),
            ]);
        }
        for l in leftovers {
            leftover_count += 1;
            let note = if l.removable {
                t!("cmd_skills_leftover")
            } else {
                t!("cmd_setup_leftover_kept")
            };
            rows.push([
                format!("{} {}", out.mark(Mark::Needs), out.strong(&l.name)),
                note,
            ]);
        }
        for line in out.columns(2, &rows) {
            println!("{line}");
        }
        println!();
        let total = t!(
            "cmd_skills_status_total",
            present = present,
            total = available.len(),
            dir = atlas_look::tilde(&target.dir)
        );
        println!("  {}", out.dim(&total));
        println!();
    }
    if outdated > 0 || leftover_count > 0 {
        let count = t!(
            "cmd_skills_attention_count",
            outdated = outdated,
            leftovers = leftover_count
        );
        println!("{}", out.said(Mark::Needs, &count));
        println!("{}", out.next("atlas skills update", ""));
    }
    Ok(())
}
