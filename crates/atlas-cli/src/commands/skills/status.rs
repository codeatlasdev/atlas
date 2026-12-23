use anyhow::Result;
use atlas_i18n::t;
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

    let mut outdated = 0;
    let mut leftover_count = 0;
    for (target, skills, leftovers) in &report {
        // Pad the translated header by characters, then style the whole cell: the width is measured
        // on the words, not on the escape codes.
        let (skill, installed) = (t!("cmd_skills_col_skill"), t!("cmd_skills_col_installed"));
        println!(
            "\x1b[1m{skill:<24}\x1b[0m \x1b[1m{installed:<14}\x1b[0m \x1b[1m{}\x1b[0m",
            t!("cmd_skills_col_bundled")
        );
        println!("{}", "─".repeat(56));
        let mut present = 0;
        for (s, state, installed) in skills {
            let have = installed.as_deref().unwrap_or("?");
            let (mark, have) = match state {
                SkillState::UpToDate => ("\x1b[32m✓\x1b[0m", have),
                SkillState::Outdated => {
                    outdated += 1;
                    ("\x1b[33m↑\x1b[0m", have)
                }
                SkillState::Missing => ("\x1b[2m·\x1b[0m", "—"),
            };
            present += usize::from(*state != SkillState::Missing);
            println!("{mark} {:<22} {have:<14} {}", s.name, s.version);
        }
        for l in leftovers {
            leftover_count += 1;
            let note = if l.removable {
                t!("cmd_skills_leftover")
            } else {
                t!("cmd_setup_leftover_kept")
            };
            println!("\x1b[33m!\x1b[0m {:<22} {note}", l.name);
        }
        println!();
        println!(
            "  {}",
            t!(
                "cmd_skills_status_total",
                present = present,
                total = available.len(),
                dir = target.dir.display().to_string()
            )
        );
        println!();
    }
    if outdated > 0 || leftover_count > 0 {
        println!(
            "  \x1b[33m{}\x1b[0m  →  {}",
            t!(
                "cmd_skills_attention_count",
                outdated = outdated,
                leftovers = leftover_count
            ),
            t!(
                "cmd_skills_update_hint",
                command = "\x1b[1matlas skills update\x1b[0m"
            )
        );
    }
    Ok(())
}
