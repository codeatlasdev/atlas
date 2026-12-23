use anyhow::Result;
use atlas_i18n::t;
use atlas_skills::{InstallOutcome, embedded, retired};

use super::{manifest_path, skills_dir, targets};

/// Install or refresh skills from the copy embedded in this binary.
/// `names` empty = all. Only skills whose content differs are rewritten, so
/// this doubles as `update`.
pub fn handle(names: Vec<String>, global: bool) -> Result<()> {
    let dir = skills_dir(global);
    let mpath = manifest_path(global);

    let results = embedded::install(&dir, &mpath, &names)?;

    let (mut installed, mut updated) = (0, 0);
    for (name, outcome) in &results {
        let version = embedded::get(name).map(|s| s.version).unwrap_or_default();
        match outcome {
            InstallOutcome::Installed => {
                installed += 1;
                println!(
                    "  {name}  \x1b[32m✓\x1b[0m  {}",
                    t!("cmd_skills_installed", version = version)
                );
            }
            InstallOutcome::Updated => {
                updated += 1;
                println!(
                    "  {name}  \x1b[33m↑\x1b[0m  {}",
                    t!("cmd_skills_updated", version = version)
                );
            }
            InstallOutcome::UpToDate => {
                println!(
                    "  {name}  \x1b[2m─\x1b[0m  {}",
                    t!("cmd_skills_up_to_date", version = version)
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
                    let path = target.dir.join(&name).display().to_string();
                    println!(
                        "\x1b[33m↑\x1b[0m  {}",
                        t!("cmd_skills_copy_updated", path = path)
                    );
                }
            }
        }
    }

    let mut removed = 0;
    for target in &targets {
        for leftover in retired::leftovers(&target.dir, &target.manifest)? {
            let path = leftover.path.display().to_string();
            if leftover.removable {
                retired::remove(&leftover)?;
                removed += 1;
                println!(
                    "\x1b[35m-\x1b[0m  {}",
                    t!("cmd_skills_removed", path = path)
                );
            } else {
                println!("\x1b[33m!\x1b[0m  {}", t!("cmd_skills_kept", path = path));
            }
        }
    }

    let dir = dir.display().to_string();
    if installed + updated + removed == 0 {
        println!("{}", t!("cmd_skills_nothing_changed", dir = &dir));
    } else {
        if installed > 0 {
            println!(
                "\x1b[32m✓\x1b[0m  {}",
                t!("cmd_skills_installed_total", count = installed, dir = &dir)
            );
        }
        if updated > 0 {
            println!(
                "\x1b[33m↑\x1b[0m  {}",
                t!("cmd_skills_updated_total", count = updated, dir = &dir)
            );
        }
    }
    Ok(())
}
