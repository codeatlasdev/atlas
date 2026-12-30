//! `atlas work`, `atlas term`, `atlas app browser`, `atlas app open` — control a running
//! Atlas Desktop window over the control socket (`~/.atlas/desktop.sock`).

use std::time::Duration;

use anyhow::Result;
use atlas_i18n::t;
use atlas_work::worktrees::{registry, tidy};
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::AtlasCommand;

mod work;

pub use atlas_core::desktop_ctl::running as desktop_running;

pub fn call(cmd: &str, args: Value, timeout: Duration) -> Result<Value> {
    atlas_core::desktop_ctl::call(cmd, &args, timeout)
}

fn jprint(v: &Value, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
        );
    } else {
        match v {
            Value::String(s) => println!("{s}"),
            Value::Array(a) => a.iter().for_each(|x| println!("{x}")),
            other => println!("{other}"),
        }
    }
}

// ---------- atlas work ----------

#[derive(Debug, Subcommand)]
pub enum WtCommands {
    /// List worktrees, the ones Atlas did not create too
    #[command(hide = true)]
    Ls {
        #[arg(long)]
        json: bool,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
    },
    /// Make a worktree that is ready to work in, locked for the caller, and print its path
    New {
        #[arg(long)]
        json: bool,
        /// Branch or folder name of the worktree
        name: String,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
        /// Ref a new branch starts from
        #[arg(long)]
        from: Option<String>,
        /// Say what would happen, change nothing
        #[arg(long)]
        dry_run: bool,
        /// Show it in Atlas Desktop when that is running
        #[arg(long)]
        open: bool,
        /// Agent to launch with --open (`omp`, `claude`, `codex`, `blank`)
        #[arg(long, default_value = "blank", requires = "open")]
        agent: String,
        /// First message to the agent
        #[arg(long, requires = "open")]
        prompt: Option<String>,
    },
    /// Print the folder of a worktree
    Path {
        #[arg(long)]
        json: bool,
        /// Branch or folder name of the worktree
        name: String,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
    },
    /// Send the uncommitted work to `backup/<branch>` on the remote (origin); nothing in the worktree moves
    Save {
        #[arg(long)]
        json: bool,
        /// Branch or folder name; default: the worktree of the current folder
        name: Option<String>,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
        /// Keep the save on this disk only, nothing is sent
        #[arg(long)]
        local: bool,
        /// Say what would happen, change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove a worktree, only with proof that nothing is lost; the branch stays
    Done {
        #[arg(long)]
        json: bool,
        /// Branch or folder name of the worktree
        name: String,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
        /// Say what would happen, change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Bring back a removed worktree, or a saved one
    Restore {
        #[arg(long)]
        json: bool,
        /// Branch or folder name of the worktree
        name: String,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
        /// Say what would happen, change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// What can go and what it frees
    #[command(name = "clean")]
    Gc {
        #[arg(long)]
        json: bool,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
        /// Do it
        #[arg(long)]
        apply: bool,
        /// Hours without work before a worktree gives back its build folders
        #[arg(long, default_value_t = 24)]
        idle: u64,
    },
    /// Move worktrees created elsewhere into the home
    #[command(hide = true)]
    Adopt {
        #[arg(long)]
        json: bool,
        /// Repository (path, or a project's name or id); default: the one of the current folder
        #[arg(long)]
        repo: Option<String>,
        /// Say what would happen, change nothing
        #[arg(long)]
        dry_run: bool,
        /// Also move those locked by an agent session that is proven not to be running
        #[arg(long)]
        dead_sessions: bool,
    },
    /// Update name, unread or comment
    #[command(hide = true)]
    Set {
        #[arg(long)]
        json: bool,
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        comment: Option<String>,
        #[arg(long)]
        unread: Option<bool>,
    },
    /// Resolve the worktree containing a path
    #[command(hide = true)]
    Current {
        #[arg(long)]
        json: bool,
        path: Option<String>,
    },
    /// Drop records of worktrees git no longer has (dry run; no folder, branch or worktree is touched)
    #[command(hide = true)]
    Tidy {
        #[arg(long)]
        json: bool,
        /// Write the changes
        #[arg(long)]
        apply: bool,
        /// Also drop projects whose folder is gone for sure
        #[arg(long)]
        projects: bool,
    },
    /// Undo the last applied `tidy`
    #[command(hide = true)]
    Untidy {
        #[arg(long)]
        json: bool,
    },
    /// Clone another checkout's `target/` into a worktree, without the builds of its own code (copy-on-write; prints JSON)
    #[command(hide = true)]
    Seed {
        #[arg(long)]
        json: bool,
        /// The checkout whose `target/` to clone
        #[arg(long)]
        from: std::path::PathBuf,
        /// The worktree to seed
        #[arg(long)]
        to: std::path::PathBuf,
    },
}

impl WtCommands {
    fn json(&self) -> bool {
        match *self {
            Self::Ls { json, .. }
            | Self::New { json, .. }
            | Self::Path { json, .. }
            | Self::Save { json, .. }
            | Self::Done { json, .. }
            | Self::Restore { json, .. }
            | Self::Gc { json, .. }
            | Self::Adopt { json, .. }
            | Self::Set { json, .. }
            | Self::Current { json, .. }
            | Self::Tidy { json, .. }
            | Self::Untidy { json }
            | Self::Seed { json, .. } => json,
        }
    }
}

impl AtlasCommand for WtCommands {
    async fn run(self) -> Result<()> {
        let j = self.json();
        let v = match self {
            WtCommands::Tidy {
                apply, projects, ..
            } => return tidy_cmd(apply, projects, j),
            WtCommands::Untidy { .. } => {
                let report = tidy::undo(&registry::path().map_err(anyhow::Error::msg)?, None)
                    .map_err(anyhow::Error::msg)?;
                if j {
                    return print_tidy(&report, true, j);
                }
                let restored = report.removed.len() + report.moved.len();
                println!("{}", t!("cmd_link_tidy_restored", count = restored));
                return Ok(());
            }
            WtCommands::Seed { from, to, .. } => {
                let target = ["target".to_string()];
                let plan = atlas_core::seed::plan(&from, &to, Some(&target));
                serde_json::to_value(atlas_core::seed::run(&from, &to, plan))?
            }
            WtCommands::Set {
                id,
                name,
                comment,
                unread,
                ..
            } => call(
                "worktree_set",
                json!({"id": id, "name": name, "comment": comment, "unread": unread}),
                Duration::from_secs(10),
            )?,
            WtCommands::Current { path, .. } => {
                let cwd = path.unwrap_or_else(|| {
                    std::env::current_dir()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                call(
                    "worktree_current",
                    json!({"cwd": cwd}),
                    Duration::from_secs(10),
                )?
            }
            command => return work::run(command, j).await,
        };
        jprint(&v, j);
        Ok(())
    }
}

/// Works on the registry file itself, with Atlas Desktop open or closed. SSH repositories are not asked here, so
/// their entries stay.
fn tidy_cmd(apply: bool, projects: bool, json: bool) -> Result<()> {
    let path = registry::path().map_err(anyhow::Error::msg)?;
    let lists = tidy::gather_local(&registry::load_at(&path).map_err(anyhow::Error::msg)?);
    let opts = tidy::Options {
        apply,
        projects,
        ..tidy::Options::default()
    };
    let report = tidy::run(&path, &lists, &opts).map_err(anyhow::Error::msg)?;
    print_tidy(&report, apply, json)
}

fn print_tidy(report: &tidy::Report, applied: bool, json: bool) -> Result<()> {
    if json {
        let mut v = serde_json::to_value(report)?;
        v["applied"] = applied.into();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    for (mark, rows) in [
        ("-", &report.removed),
        ("~", &report.moved),
        ("+", &report.added),
    ] {
        for r in rows {
            println!("{mark} {}", r.root);
        }
    }
    let (removed, moved, kept) = (report.removed.len(), report.moved.len(), report.kept.len());
    println!(
        "{}",
        t!(
            "cmd_link_tidy_summary",
            removed = removed,
            moved = moved,
            kept = kept
        )
    );
    if !applied && report.changed() {
        println!("{}", t!("cmd_link_tidy_dry"));
    }
    Ok(())
}

// Atlas Desktop-side `atlas term` is implemented in hostd.rs; the CLI dispatcher
// re-exports that impl unchanged. `TermArgs` is pub there; just re-export it.
// ---------- atlas app browser ----------

#[derive(Debug, Subcommand)]
pub enum BrowserCommands {
    /// Navigate the embedded browser (or open a new tab)
    Goto {
        url: String,
        #[arg(long)]
        tab: Option<String>,
        #[arg(long)]
        worktree: Option<String>,
    },
    /// Dump an accessibility-ish snapshot of the current page
    Snapshot {
        #[arg(long)]
        tab: Option<String>,
    },
    /// Click a page element by snapshot ref (@e1, @e2, …)
    Click {
        r#ref: String,
        #[arg(long)]
        tab: Option<String>,
    },
    /// Fill a form input by snapshot ref
    Fill {
        r#ref: String,
        text: String,
        #[arg(long)]
        tab: Option<String>,
    },
    /// Screenshot the visible page area (returns the file path)
    Screenshot {
        #[arg(long)]
        tab: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct BrowserArgs {
    #[command(subcommand)]
    pub command: BrowserCommands,
    #[arg(long, global = true)]
    pub json: bool,
}

impl AtlasCommand for BrowserArgs {
    async fn run(self) -> Result<()> {
        let j = self.json;
        let v = match self.command {
            BrowserCommands::Goto { url, tab, worktree } => call(
                "browser_goto",
                json!({"url": url, "tab": tab, "worktree": worktree}),
                Duration::from_secs(30),
            )?,
            BrowserCommands::Snapshot { tab } => call(
                "browser_snapshot",
                json!({"tab": tab}),
                Duration::from_secs(15),
            )?,
            BrowserCommands::Click { r#ref, tab } => call(
                "browser_click",
                json!({"ref": r#ref, "tab": tab}),
                Duration::from_secs(10),
            )?,
            BrowserCommands::Fill { r#ref, text, tab } => call(
                "browser_fill",
                json!({"ref": r#ref, "text": text, "tab": tab}),
                Duration::from_secs(10),
            )?,
            BrowserCommands::Screenshot { tab } => call(
                "browser_screenshot",
                json!({"tab": tab}),
                Duration::from_secs(15),
            )?,
        };
        jprint(&v, j);
        Ok(())
    }
}

// ---------- atlas app open ----------

/// `atlas app open`: a file in the editor tab.
#[derive(Debug, Args)]
pub struct OpenArgs {
    path: String,
    #[arg(long)]
    worktree: Option<String>,
    #[arg(long)]
    json: bool,
}

/// `atlas app diff`: the Diff tab of a worktree.
#[derive(Debug, Args)]
pub struct DiffArgs {
    #[arg(long)]
    worktree: Option<String>,
    #[arg(long)]
    json: bool,
}

fn here_or(worktree: Option<String>) -> String {
    worktree.unwrap_or_else(|| {
        std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

impl AtlasCommand for OpenArgs {
    async fn run(self) -> Result<()> {
        let args = json!({"path": self.path, "worktree": here_or(self.worktree)});
        jprint(
            &call("file_open", args, Duration::from_secs(10))?,
            self.json,
        );
        Ok(())
    }
}

impl AtlasCommand for DiffArgs {
    async fn run(self) -> Result<()> {
        let args = json!({"worktree": here_or(self.worktree)});
        jprint(
            &call("diff_open", args, Duration::from_secs(10))?,
            self.json,
        );
        Ok(())
    }
}
