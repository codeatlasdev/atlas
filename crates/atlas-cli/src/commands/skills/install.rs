use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use atlas_skills::{InstallOutcome, embedded, retired};

use super::{manifest_path, skills_dir, targets};

/// Install or refresh skills from the copy embedded in this binary.
/// `names` empty = all. Only skills whose content differs are rewritten, so
/// this doubles as `update`.
pub fn handle(names: Vec<String>, global: bool) -> Result<()> {
    let dir = skills_dir(global);
    let mpath = manifest_path(global);

    let results = embedded::install(&dir, &mpath, &names)?;

    let out = Out::stdout();
    let row = |mark: Mark, name: &str, what: String| {
        println!(
            "{}",
            out.said(mark, &format!("{}  {}", out.strong(name), out.dim(&what)))
        );
    };
    let (mut installed, mut updated) = (0, 0);
    for (name, outcome) in &results {
        let version = embedded::get(name).map(|s| s.version).unwrap_or_default();
        match outcome {
            InstallOutcome::Installed => {
                installed += 1;
                row(
                    Mark::Done,
                    name,
                    t!("cmd_skills_installed", version = version),
                );
            }
            InstallOutcome::Updated => {
                updated += 1;
                row(
                    Mark::Done,
                    name,
                    t!("cmd_skills_updated", version = version),
                );
            }
            InstallOutcome::UpToDate => {
                row(
                    Mark::Off,
                    name,
                    t!("cmd_skills_up_to_date", version = version),
                );
            }
        }
    }

    println!();
    let targets = targets(global)?;
    // The other copies (Claude Code, the omp plugin) are written by `atlas setup`; one that exists
    // follows here, so no copy is left behind on an older version.
    for target in targets.iter().skip(1) {
        if target.dir.join("atlas").join("SKILL.md").is_file() {
            for (name, outcome) in embedded::install(&target.dir, &target.manifest, &names)? {
                if outcome != InstallOutcome::UpToDate {
                    updated += 1;
                    let path = atlas_look::tilde(&target.dir.join(&name));
                    let note = t!("cmd_skills_copy_updated", path = path);
                    println!("{}", out.said(Mark::Done, &note));
                }
            }
        }
    }

    let mut removed = 0;
    for target in &targets {
        for leftover in retired::leftovers(&target.dir, &target.manifest)? {
            let path = atlas_look::tilde(&leftover.path);
            if leftover.removable {
                retired::remove(&leftover)?;
                removed += 1;
                let note = t!("cmd_skills_removed", path = path);
                println!("{}", out.said(Mark::Done, &note));
            } else {
                let note = t!("cmd_skills_kept", path = path);
                println!("{}", out.said(Mark::Needs, &note));
            }
        }
    }

    let dir = atlas_look::tilde(&dir);
    if installed + updated + removed == 0 {
        let note = t!("cmd_skills_nothing_changed", dir = &dir);
        println!("{}", out.said(Mark::Done, &note));
    } else {
        if installed > 0 {
            let note = t!("cmd_skills_installed_total", count = installed, dir = &dir);
            println!("{}", out.said(Mark::Done, &note));
        }
        if updated > 0 {
            let note = t!("cmd_skills_updated_total", count = updated, dir = &dir);
            println!("{}", out.said(Mark::Done, &note));
        }
    }
    Ok(())
}
