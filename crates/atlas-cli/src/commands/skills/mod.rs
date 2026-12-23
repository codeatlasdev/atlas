use anyhow::Result;
use clap::Subcommand;
use std::path::PathBuf;

use super::setup::{Env, SkillsDir, skills_dirs};

pub mod install;
mod list;
mod status;

#[derive(Debug, Subcommand)]
pub enum SkillsCommands {
    /// List the skills bundled with this atlas binary
    List,

    /// Install one or more skills (installs all if no names given)
    Install {
        /// Skill names to install (e.g. atlas atlas-desktop)
        names: Vec<String>,
        /// Install locally to .agents/ instead of ~/.agents/skills
        #[arg(long)]
        local: bool,
    },

    /// Rewrite installed skills whose content differs from this binary's bundled copy
    Update {
        /// Update local .agents/ skills instead of ~/.agents/skills
        #[arg(long)]
        local: bool,
    },

    /// Show installed skills vs the bundled copy
    Status {
        /// Show local .agents/ skills instead of ~/.agents/skills
        #[arg(long)]
        local: bool,
        /// Print every copy and leftover as JSON
        #[arg(long)]
        json: bool,
    },
}

pub fn handle(cmd: SkillsCommands) -> Result<()> {
    match cmd {
        SkillsCommands::List => list::handle(),
        SkillsCommands::Install { names, local } => install::handle(names, !local),
        // Skills are embedded in the binary, so update == install (rewrites only on diff).
        SkillsCommands::Update { local } => install::handle(Vec::new(), !local),
        SkillsCommands::Status { local, json } => status::handle(!local, json),
    }
}

/// The places skills live: every user-wide one, or the project's `.agents` with `--local`.
pub fn targets(global: bool) -> Result<Vec<SkillsDir>> {
    Ok(if global {
        skills_dirs(&Env::from_process()?).into()
    } else {
        vec![SkillsDir {
            id: "local",
            dir: skills_dir(false),
            manifest: manifest_path(false),
        }]
    })
}

/// Every user-wide copy that is not what this binary ships: a skill that differs, or a leftover.
pub fn stale() -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for target in targets(true)? {
        for skill in atlas_skills::embedded::all() {
            if skill.state_in(&target.dir) == atlas_skills::SkillState::Outdated {
                out.push(target.dir.join(&skill.name));
            }
        }
        let leftovers = atlas_skills::retired::leftovers(&target.dir, &target.manifest)?;
        out.extend(leftovers.into_iter().map(|l| l.path));
    }
    Ok(out)
}

/// Resolve the skills install directory.
/// global=true  → ~/.agents/skills  (OMP-universal, discovered by omp/claude/codex)
/// global=false → .agents/ in current project dir
pub fn skills_dir(global: bool) -> PathBuf {
    let home = atlas_core::paths::home_dir();
    if global {
        home.join(".agents").join("skills")
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(".agents")
    }
}

/// Resolve the manifest file path.
/// global=true  → ~/.atlas/.atlas-skills.json  (atlas private tracking)
/// global=false → .agents/.atlas-skills.json   (project local)
pub fn manifest_path(global: bool) -> PathBuf {
    if global {
        atlas_core::paths::atlas_home().join(".atlas-skills.json")
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(".agents")
            .join(".atlas-skills.json")
    }
}

impl super::AtlasCommand for SkillsCommands {
    async fn run(self) -> Result<()> {
        handle(self)
    }
}
