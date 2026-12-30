//! Harness-agnostic plan model: what a setup run would do to each artifact.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use atlas_i18n::t;
use atlas_look::{Mark, Out, Tone};
use atlas_skills::{embedded, retired, retired::Leftover};

/// What a plan item will do (or did) to its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Update,
    UpToDate,
    /// A foreign artifact occupies the slot; refuse unless `--force`.
    Conflict,
    Remove,
    /// Uninstall: nothing atlas-owned to remove.
    Absent,
    /// A prerequisite is missing (e.g. `omp` not on PATH); the item is reported but neither
    /// changes anything nor blocks the rest of the plan.
    Skipped,
    /// Something Atlas no longer ships that the user edited or wrote: reported, never deleted.
    Kept,
}

impl Action {
    pub fn label(self) -> String {
        match self {
            Action::Create => t!("cmd_setup_action_create"),
            Action::Update => t!("cmd_setup_action_update"),
            Action::UpToDate => t!("cmd_setup_action_up_to_date"),
            Action::Conflict => t!("cmd_setup_action_conflict"),
            Action::Remove => t!("cmd_setup_action_remove"),
            Action::Absent => t!("cmd_setup_action_absent"),
            Action::Skipped => t!("cmd_setup_action_skipped"),
            Action::Kept => t!("cmd_setup_action_kept"),
        }
    }

    fn tone(self) -> Tone {
        match self {
            Action::Create => Tone::Good,
            Action::Update | Action::Kept | Action::Remove => Tone::Warn,
            Action::UpToDate | Action::Absent | Action::Skipped => Tone::Dim,
            Action::Conflict => Tone::Bad,
        }
    }

    /// Whether applying this item changes anything on disk.
    pub fn is_change(self) -> bool {
        matches!(self, Action::Create | Action::Update | Action::Remove)
    }
}

/// The concrete write an item performs on apply. Computed at plan time so the
/// dry-run output and `--apply` can never disagree.
#[derive(Debug, Clone)]
pub enum Op {
    /// Nothing to do.
    None,
    /// Atomically write `content` to the item's path.
    WriteFile(String),
    /// Delete a retired skill or file, after `retired` verified every file is Atlas's.
    RemoveLeftover(Leftover),
    /// Delete the item's path, then remove parent directories that became empty,
    /// walking up but never removing `boundary` itself (`None` = leave parents alone).
    RemoveFile { boundary: Option<PathBuf> },
    /// Install the embedded skills (names empty = all).
    InstallSkills,
    /// Remove the embedded skills recorded in the manifest.
    UninstallSkills,
    /// Delete the item's path recursively (atlas-owned directories only).
    RemoveDir,
    /// Run an external program (inherits stdio); a non-zero exit fails the apply.
    Exec { program: String, args: Vec<String> },
}

impl Op {
    /// The stable name of the operation in `--json` output.
    fn name(&self) -> &'static str {
        match self {
            Op::None => "none",
            Op::WriteFile(_) => "write_file",
            Op::RemoveLeftover(_) => "remove_leftover",
            Op::RemoveFile { .. } => "remove_file",
            Op::InstallSkills => "install_skills",
            Op::UninstallSkills => "uninstall_skills",
            Op::RemoveDir => "remove_dir",
            Op::Exec { .. } => "exec",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub path: PathBuf,
    pub action: Action,
    /// Short human diff summary, e.g. `+ mcpServers.atlas`.
    pub detail: String,
    pub op: Op,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub items: Vec<Item>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn has_conflict(&self) -> bool {
        self.items.iter().any(|i| i.action == Action::Conflict)
    }

    pub fn has_changes(&self) -> bool {
        self.items.iter().any(|i| i.action.is_change())
    }

    pub fn has_kept(&self) -> bool {
        self.items.iter().any(|i| i.action == Action::Kept)
    }

    /// `--json`: what a run would do to each artifact. Never translated.
    pub fn to_json(&self) -> serde_json::Value {
        let items: Vec<_> = self
            .items
            .iter()
            .map(|i| {
                let action = match i.action {
                    Action::Create => "create",
                    Action::Update => "update",
                    Action::UpToDate => "up_to_date",
                    Action::Conflict => "conflict",
                    Action::Remove => "remove",
                    Action::Absent => "absent",
                    Action::Skipped => "skipped",
                    Action::Kept => "kept",
                };
                serde_json::json!({ "action": action, "op": i.op.name(), "path": i.path })
            })
            .collect();
        serde_json::json!({
            "changes": self.has_changes(),
            "conflict": self.has_conflict(),
            "kept": self.has_kept(),
            "items": items,
        })
    }

    /// Render the plan. `applied` switches tenses (`would create` → `created`).
    pub fn render(&self, applied: bool) -> String {
        let look = Out::stdout();
        let mut out = String::new();
        for w in &self.warnings {
            out.push_str(&look.said(Mark::Needs, w));
            out.push('\n');
        }
        if !self.warnings.is_empty() {
            out.push('\n');
        }
        // The path is what a person checks before `--apply`: a line of its own, never cut.
        let rows: Vec<[String; 2]> = self
            .items
            .iter()
            .map(|i| {
                let verb = if applied {
                    match i.action {
                        Action::Create => t!("cmd_setup_done_created"),
                        Action::Update => t!("cmd_setup_done_updated"),
                        Action::Remove => t!("cmd_setup_done_removed"),
                        a => a.label(),
                    }
                } else {
                    i.action.label()
                };
                [look.paint(i.action.tone(), &verb), look.strong(&i.label)]
            })
            .collect();
        for (line, i) in look.columns(2, &rows).into_iter().zip(&self.items) {
            out.push_str(&line);
            out.push('\n');
            out.push_str(&format!(
                "      {}\n",
                look.dim(&atlas_look::tilde(&i.path))
            ));
            for detail in i.detail.lines() {
                for line in look.wrapped(6, detail) {
                    out.push_str(&look.dim(&line));
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// Where a harness keeps the bundled skills and the manifest that records ownership.
#[derive(Debug, Clone)]
pub struct SkillsTarget {
    pub dir: PathBuf,
    pub manifest: PathBuf,
}

/// Execute every changing item of a plan.
pub fn apply(plan: &Plan, skills: &SkillsTarget) -> Result<()> {
    for item in &plan.items {
        if !item.action.is_change() {
            continue;
        }
        match &item.op {
            Op::None => {}
            Op::WriteFile(content) => atlas_core::fs::write_atomic(
                &item.path,
                content.as_bytes(),
                atlas_core::fs::Mode::Default,
            )
            .with_context(|| {
                t!(
                    "cmd_setup_ctx_writing",
                    path = item.path.display().to_string()
                )
            })?,
            Op::RemoveLeftover(leftover) => retired::remove(leftover)?,
            Op::RemoveFile { boundary } => {
                std::fs::remove_file(&item.path).with_context(|| {
                    t!(
                        "cmd_setup_ctx_removing",
                        path = item.path.display().to_string()
                    )
                })?;
                if let Some(b) = boundary {
                    prune_empty_parents(&item.path, b);
                }
            }
            Op::InstallSkills => {
                embedded::install(&skills.dir, &skills.manifest, &[])?;
            }
            Op::UninstallSkills => {
                embedded::uninstall(&skills.dir, &skills.manifest)?;
            }
            Op::RemoveDir => std::fs::remove_dir_all(&item.path).with_context(|| {
                t!(
                    "cmd_setup_ctx_removing",
                    path = item.path.display().to_string()
                )
            })?,
            Op::Exec { program, args } => {
                let status = std::process::Command::new(program)
                    .args(args)
                    .status()
                    .with_context(|| t!("cmd_setup_ctx_running", program = program))?;
                if !status.success() {
                    return Err(anyhow!(t!(
                        "cmd_setup_exec_failed",
                        program = program,
                        args = args.join(" "),
                        status = status.to_string()
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Remove directories left empty by deleting `removed`, from its parent up to (not
/// including) `boundary`. Stops at the first non-empty directory.
fn prune_empty_parents(removed: &Path, boundary: &Path) {
    let mut dir = removed.parent();
    while let Some(d) = dir {
        if d == boundary || !d.starts_with(boundary) || std::fs::remove_dir(d).is_err() {
            return;
        }
        dir = d.parent();
    }
}

/// Outcome of merging the atlas MCP entry into a config file (JSON or TOML).
#[derive(Debug, PartialEq)]
pub enum MergeOutcome {
    Create(String),
    Update(String),
    UpToDate,
    /// Foreign `atlas` entry present; carries a description of it.
    Conflict(String),
}

/// Outcome of removing the atlas MCP entry from a config file.
#[derive(Debug, PartialEq)]
pub enum RemoveOutcome {
    /// No `atlas` entry (or no file).
    Absent,
    /// Entry exists but is not atlas-owned.
    Foreign,
    /// Owned entry removed; new document text, or `None` when the file only
    /// ever held atlas-created content and should be deleted.
    Removed(Option<String>),
}
