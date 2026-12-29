//! `atlas deploy` and the standalone `atlas-deploy` — local controller. Builds and uploads, then launches the
//! driver (driver.sh) on the host detached from ssh and only tails its log:
//! the host owns the transaction, so Ctrl-C / CI cancel / a dropped
//! connection never leave `current` unverified. See docs/deploy.md.
//!
//! * `ctx`     — resolved project/target + shared helpers
//! * `package` — local build and tarball
//! * `guard`   — refuse a deploy that would roll the host back
//! * `plan`    — the `plan.sh` handed to the host driver
//! * `remote`  — ssh transport
//! * `launch`  — upload, start the driver, follow and report
//! * `inspect` — `status` / `logs` / `history`

mod ctx;
mod guard;
mod inspect;
mod launch;
mod package;
mod plan;
pub mod remote;
mod words;

use anyhow::{Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};

use ctx::{Ctx, deploy_user, step, valid_release_id};
use launch::{RunOpts, launch_and_follow};
use plan::{Plan, render_plan};

static COMMAND: std::sync::OnceLock<&str> = std::sync::OnceLock::new();

/// How the person invoked this, for the commands the messages tell them to run next.
pub(crate) fn command() -> &'static str {
    COMMAND.get().copied().unwrap_or("atlas deploy")
}

/// The standalone binary says its own name ([`command`]).
pub fn set_command(name: &'static str) {
    let _ = COMMAND.set(name);
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct DeployArgs {
    /// Target from `deploy.targets` (optional when there is exactly one).
    pub target: Option<String>,
    #[arg(short, long, default_value = ".", global = true)]
    pub dir: String,
    /// Build and render the plan; touch nothing remote.
    #[arg(long)]
    pub dry_run: bool,
    /// Print one JSON result object on stdout (host log goes to stderr).
    #[arg(long)]
    pub json: bool,
    /// Deploy with uncommitted changes (release id gets a `-dirty` suffix).
    #[arg(long)]
    pub allow_dirty: bool,
    /// Do not run `deploy.build`.
    #[arg(long)]
    pub skip_build: bool,
    /// Redeploy even if HEAD is already current and healthy.
    #[arg(long)]
    pub force: bool,
    /// Ship even if HEAD is older than the deployed commit (use `rollback` to go back on purpose).
    #[arg(long)]
    pub allow_downgrade: bool,
    /// Ship even if HEAD and the deployed commit have diverged.
    #[arg(long)]
    pub allow_diverged: bool,
    /// Ship even if the deployed commit is unknown to this repository.
    #[arg(long)]
    pub allow_unknown_base: bool,
    /// Seconds to wait for another deploy's lock (default: fail at once).
    #[arg(long, default_value_t = 0, value_name = "SECS", global = true)]
    pub lock_wait: u64,
    /// Exit once the driver is running on the host; prints the release id.
    #[arg(long)]
    pub no_follow: bool,
    #[command(subcommand)]
    pub action: Option<DeployAction>,
}

#[derive(Debug, Subcommand)]
pub enum DeployAction {
    /// Swap back to the previous healthy release (or --to <id>) and gate every service
    Rollback {
        target: Option<String>,
        /// Release id to roll back to (default: newest healthy before current).
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show current release, releases, lock holder, last phase and service health
    Status {
        target: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Print (or follow) the driver log of a release (default: newest run)
    Logs {
        target: Option<String>,
        release: Option<String>,
        #[arg(short, long)]
        follow: bool,
    },
    /// Show the deploy audit trail
    History {
        target: Option<String>,
        #[arg(short = 'n', default_value_t = 20)]
        n: usize,
        #[arg(long)]
        json: bool,
    },
}

impl DeployArgs {
    pub async fn run(self) -> Result<()> {
        match self.action {
            None => deploy(&self).await,
            Some(DeployAction::Rollback {
                ref target,
                ref to,
                json,
            }) => {
                let ctx = Ctx::load(&self.dir, target.as_deref())?;
                rollback(&ctx, to.as_deref(), json, self.no_follow, self.lock_wait).await
            }
            Some(DeployAction::Status { ref target, json }) => {
                inspect::status(&Ctx::load(&self.dir, target.as_deref())?, json).await
            }
            Some(DeployAction::Logs {
                ref target,
                ref release,
                follow,
            }) => {
                inspect::logs(
                    &Ctx::load(&self.dir, target.as_deref())?,
                    release.as_deref(),
                    follow,
                )
                .await
            }
            Some(DeployAction::History {
                ref target,
                n,
                json,
            }) => inspect::history(&Ctx::load(&self.dir, target.as_deref())?, n, json).await,
        }
    }
}

async fn rollback(
    ctx: &Ctx,
    to: Option<&str>,
    json: bool,
    no_follow: bool,
    lock_wait: u64,
) -> Result<()> {
    if let Some(id) = to
        && !valid_release_id(id)
    {
        bail!(t!(
            "cmd_deploy_invalid_release_id",
            id = id,
            target = &ctx.name,
            command = crate::command()
        ));
    }
    let run_id = format!("rb-{}", atlas_core::time::utc_compact_now());
    let plan = Plan {
        app: &ctx.app,
        target_name: &ctx.name,
        target: &ctx.target,
        dir: &ctx.dir,
        release: "",
        sha: "",
        sha256: "",
        user: &deploy_user(),
        rollback: true,
        rollback_to: to.unwrap_or(""),
        force: false,
        lock_wait,
    };
    let opts = RunOpts {
        json,
        no_follow,
        release: "",
        sha: "",
    };
    launch_and_follow(ctx, &run_id, &render_plan(&plan), None, &opts).await
}

async fn deploy(a: &DeployArgs) -> Result<()> {
    let ctx = Ctx::load(&a.dir, a.target.as_deref())?;
    let head = package::head(&ctx.root)?;
    let guard::Checked { base, newest } = guard::check(
        &ctx,
        &head,
        guard::Overrides {
            allow_downgrade: a.allow_downgrade,
            allow_diverged: a.allow_diverged,
            allow_unknown_base: a.allow_unknown_base,
        },
    )
    .await?;
    step(&t!(
        "cmd_deploy_step_package",
        root = ctx.root.display().to_string()
    ));
    let rel = package::package(
        &ctx.root,
        &ctx.cfg,
        &head,
        a.allow_dirty,
        a.skip_build,
        newest.as_deref(),
    )?;
    if let Some((dep, ancestry)) = &base {
        step(&guard::announce(
            atlas_i18n::lang(),
            &rel.id,
            &head,
            dep,
            ancestry,
        ));
    }
    let plan = render_plan(&Plan {
        app: &ctx.app,
        target_name: &ctx.name,
        target: &ctx.target,
        dir: &ctx.dir,
        release: &rel.id,
        sha: &rel.sha,
        sha256: &rel.sha256,
        user: &deploy_user(),
        rollback: false,
        rollback_to: "",
        force: a.force,
        lock_wait: a.lock_wait,
    });
    if a.dry_run {
        println!(
            "{}",
            t!(
                "cmd_deploy_dry_target",
                name = &ctx.name,
                host = &ctx.target.host
            )
        );
        println!("{}", t!("cmd_deploy_dry_release", id = &rel.id));
        println!("{}", t!("cmd_deploy_dry_sha256", sha256 = &rel.sha256));
        println!(
            "{}",
            t!(
                "cmd_deploy_dry_driver",
                path = format!("{}/driver.sh", ctx.run_dir(&rel.id))
            )
        );
        // i18n-ignore: `plan.sh` is the name of the file the plan is the content of, then the script itself
        println!("--- plan.sh ---\n{plan}");
        return Ok(());
    }
    let opts = RunOpts {
        json: a.json,
        no_follow: a.no_follow,
        release: &rel.id,
        sha: &rel.sha,
    };
    launch_and_follow(&ctx, &rel.id, &plan, Some(&rel), &opts).await
}
