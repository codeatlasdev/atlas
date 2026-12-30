//! `atlas crew update <ssh-target> [--version X] [--rollback]` — bring a crew server's `atlas` to a release
//! (the CLI's own by default), keeping the previous binary as `atlas.prev` and rolling back by itself when
//! hostd does not come back. Only the binary dir changes: the crew home (crewmates, memory, secrets, the paused
//! flag) is never touched, so a paused crew stays paused. Two other things it writes, each only where the server
//! already has them: the capture runner (`runner.mjs` and `detectors.mjs`, on a server with the browsers: the new
//! hostd asks that runner for things an old one does not do) and the unit files of the root helpers that differ from
//! this release's ([`units`]: a helper binary can need a capability its unit must grant, and the units were only ever
//! written by `atlas crew install`).
//!
//! The units are refreshed **after** the swap, once hostd answers with the new binary, and only for an install of this
//! CLI's own release (or an uploaded binary): this CLI writes the units of its own release, so installing another version
//! with it would pair that binary with units that are not its own. A swap that fails never touched a unit, so its
//! rollback restores a binary the units still suit. `--rollback` leaves the units as they are: nothing records which
//! units the previous binary ran under, and the direction that matters is safe, because a unit written for a newer
//! helper grants a superset of what an older one asks for (a capability an older helper never calls is one it never
//! uses; a crewmate's process gets none of it, the bounding set is emptied or `setuid` and `no_new_privs` apply), while
//! putting older units back would restore exactly the pair a newer binary fails closed under.

use anyhow::{Result, bail};
use atlas_i18n::t;
use clap::Args;

use crate::commands::AtlasCommand;
use atlas_deploy::remote::Remote;

use super::binary;
use super::browsers;
use super::install::{self, host_from_target};
use super::layout::SERVICE;
use super::privileged::Priv;
use super::units;

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    /// Release to install (default: this CLI's version)
    #[arg(long, value_name = "X.Y.Z", conflicts_with_all = ["rollback", "binary"])]
    pub version: Option<String>,
    /// Restore the binary the last update kept (`atlas.prev`) instead of installing a release
    #[arg(long, conflicts_with = "binary")]
    pub rollback: bool,
    /// SSH port (default 22)
    #[arg(long, default_value_t = 22)]
    pub port: u16,
    /// Upload this Linux `atlas` instead of downloading a release (same as `atlas crew install --binary`)
    #[arg(long)]
    pub binary: Option<std::path::PathBuf>,
    /// Private key to sign in with (`ssh -i`), instead of the ones ssh finds by itself. Atlas Desktop passes the
    /// key picked in "Add a crew server".
    #[arg(long)]
    pub identity: Option<std::path::PathBuf>,
    /// Read sudo password from stdin instead of requiring passwordless sudo.
    /// Used by Atlas Desktop; the password is NEVER placed on argv.
    #[arg(long, hide = true)]
    pub sudo_password_stdin: bool,
}

/// What an update run does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Restore `atlas.prev`.
    Rollback,
    /// Install this release (`Some`) or the uploaded binary (`None`: its version is not known).
    Install { version: Option<String> },
}

/// Decide the run from the flags. `cli` is this CLI's version.
pub fn plan(args: &UpdateArgs, cli: &str) -> Result<Plan> {
    if args.rollback {
        return Ok(Plan::Rollback);
    }
    if args.binary.is_some() {
        return Ok(Plan::Install { version: None });
    }
    // The version goes into a URL run on the server: only a real semver gets there.
    let version = args
        .version
        .as_deref()
        .map_or(cli, |v| v.strip_prefix('v').unwrap_or(v));
    if semver::Version::parse(version).is_err() {
        bail!(
            "{}",
            t!("cmd_crew_bad_version", version = version, example = cli)
        );
    }
    Ok(Plan::Install {
        version: Some(version.to_owned()),
    })
}

/// Whether this run rewrites the root helpers' units: an install of this CLI's own release or of an uploaded binary
/// (built with this CLI, as `atlas crew install --binary` assumes). Never a rollback, and never another release: the
/// templates are this CLI's.
fn refreshes_units(plan: &Plan, cli: &str) -> bool {
    match plan {
        Plan::Rollback => false,
        Plan::Install { version: None } => true,
        Plan::Install { version: Some(v) } => v == cli,
    }
}

/// After the swap: rewrite the helpers' unit files that differ from this release's and restart the helpers, with the
/// same actions `atlas crew install` runs (`units::refresh_actions`). Nothing on a server without isolation or with
/// every unit current. A failure is said with the command that finishes it: the binary is already the new one.
async fn refresh_units(r: &Remote, p: &Priv<'_>, host: &str, target: &str) -> Result<()> {
    let Some(found) = units::parse(&r.exec(&units::probe_script()).await?.stdout) else {
        return Ok(());
    };
    let actions = units::refresh_actions(&found);
    if actions.is_empty() {
        return Ok(());
    }
    step_marker("units");
    eprintln!(
        "  {} {}",
        atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
        t!(
            "cmd_crew_units_update_step",
            host = host,
            files = units::written(&actions).join(", ")
        )
    );
    for action in &actions {
        install::run_action(p, action).await.map_err(|e| {
            anyhow::anyhow!(
                "{}",
                t!(
                    "cmd_crew_units_update_failed",
                    target = target,
                    reason = format!("{e:#}")
                )
            )
        })?;
    }
    Ok(())
}

/// The `step: <key>` lines Atlas Desktop reads to draw the stages (the sentences next to them are translated, so
/// it never reads those), the same format as `atlas crew install`: `download` (the server fetches the release) or
/// `upload` (this computer sends a binary), `restore` (the rollback), then `swap`, which installs the binary,
/// restarts the unit and waits for hostd to answer in one remote call, and `units` (only when a helper's unit file
/// differs and is rewritten).
fn step_marker(key: &str) {
    println!("step: {key}");
}

/// The `outcome: <key>` line that tells Atlas Desktop how a failed swap ended, in words that never change with the
/// language: `rolled_back` (the old binary runs again, nothing lost) or `down` (the rollback failed too).
fn outcome_marker(code: i32) -> Option<&'static str> {
    match code {
        3 => Some("rolled_back"),
        4 => Some("down"),
        _ => None,
    }
}

/// A script's exit code → what to tell the person (`swap_script` / `rollback_script` codes).
fn outcome(code: i32, stderr: &str, target: &str) -> Result<()> {
    if let Some(key) = outcome_marker(code) {
        println!("outcome: {key}"); // i18n-ignore: a marker Atlas Desktop reads
    }
    match code {
        0 => Ok(()),
        3 => bail!(
            "{}",
            t!(
                "cmd_crew_update_rolled_back",
                secs = binary::HEALTH_TIMEOUT_S,
                target = target
            )
        ),
        4 => bail!("{}", t!("cmd_crew_update_down", target = target)),
        _ => bail!(
            "{}",
            t!(
                "cmd_crew_update_failed",
                target = target,
                reason = stderr.trim()
            )
        ),
    }
}

/// The capture runtime moves with the binary: its pinned Node and browser, then the runner (a new hostd asks it for
/// things an old one does not do). A rollback puts back the runtime the swap kept (`restore_runtime_shell`).
async fn refresh_capture(p: &Priv<'_>, host: &str, target: &str) -> Result<()> {
    let Some(done) = browsers::refresh(p, target).await? else {
        return Ok(());
    };
    if done.failed.is_none() {
        eprintln!(
            "  {} {}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
            t!("cmd_crew_update_step_runner", host = host)
        );
    }
    if done.node_installed {
        eprintln!(
            "  {} {}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
            t!("cmd_crew_update_step_node", host = host)
        );
    }
    if let Some(e) = done.failed {
        eprintln!(
            "  {} {}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Needs),
            t!(
                "cmd_crew_update_capture_failed",
                host = host,
                target = target,
                reason = format!("{e:#}")
            )
        );
    }
    if let Some(mb) = done.kept_mb {
        eprintln!(
            "  {} {}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
            t!("cmd_crew_update_capture_kept", host = host, mb = mb)
        );
    }
    Ok(())
}

impl AtlasCommand for UpdateArgs {
    async fn run(self) -> Result<()> {
        let plan = plan(&self, env!("CARGO_PKG_VERSION"))?;
        let r = Remote::crew(&self.ssh_target, self.port).with_identity(self.identity.clone());
        let host = host_from_target(&self.ssh_target);
        let target = install::preflight(&r, &self.ssh_target).await?;
        let p = Priv::prepare(
            &r,
            &self.ssh_target,
            self.sudo_password_stdin,
            &format!("atlas crew update {}", self.ssh_target),
        )
        .await?;
        let unit = format!("test -f /etc/systemd/system/{SERVICE}.service");
        if r.exec(&unit).await?.code != 0 {
            bail!(
                "{}",
                t!(
                    "cmd_crew_not_a_crew_server",
                    host = host,
                    service = SERVICE,
                    target = self.ssh_target.as_str()
                )
            );
        }

        let script = match &plan {
            Plan::Rollback => {
                step_marker("restore");
                eprintln!(
                    "  {} {}",
                    atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
                    t!("cmd_crew_update_step_restore", host = host)
                );
                binary::rollback_script(binary::HEALTH_TIMEOUT_S)
            }
            Plan::Install { version } => {
                match (version, &self.binary) {
                    (Some(v), _) => {
                        eprintln!(
                            "  {} {}",
                            atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
                            t!(
                                "cmd_crew_update_step_stage",
                                version = v.as_str(),
                                triple = target,
                                host = host
                            )
                        );
                        step_marker("download");
                        install::stage_release(&p, v, target).await?;
                    }
                    (None, Some(path)) => {
                        eprintln!(
                            "  {} {}",
                            atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
                            t!(
                                "cmd_crew_update_step_upload",
                                path = path.display().to_string(),
                                host = host
                            )
                        );
                        step_marker("upload");
                        install::stage_upload(&p, path).await?;
                    }
                    (None, None) => unreachable!("plan() gives no version only for --binary"),
                }
                binary::swap_script(binary::HEALTH_TIMEOUT_S)
            }
        };
        step_marker("swap");
        eprintln!(
            "  {} {}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Live),
            t!("cmd_crew_update_step_restart", service = SERVICE)
        );
        eprintln!("  {}", t!("cmd_crew_update_announced", server = host));
        // `--rollback` flips atlas and atlas.prev: running it twice undoes it, so a dropped ssh link must not
        // retry it (`exec_once`). The swap is guarded against a second run and may be retried.
        let o = match plan {
            Plan::Rollback => r.exec_once(&script).await?,
            Plan::Install { .. } => p.exec(&script).await?,
        };
        outcome(o.code, &o.stderr, &self.ssh_target)?;
        for line in o.stdout.lines() {
            match line.strip_prefix(browsers::RESTORED).map(str::trim) {
                Some("") => println!(
                    "{}",
                    t!("cmd_crew_update_capture_restored_old", host = host)
                ),
                Some(version) => println!(
                    "{}",
                    t!(
                        "cmd_crew_update_capture_restored",
                        host = host,
                        version = version
                    )
                ),
                None => println!("{line}"),
            }
        }
        let expected = match &plan {
            Plan::Install { version } => version.as_deref(),
            Plan::Rollback => None,
        };
        if let Some(warning) = binary::report(&o.stdout, expected) {
            eprintln!(
                "  {} {warning}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Needs)
            );
        }
        // The helpers run the new binary now; their units are made level with it (never before: a failed swap rolled
        // back to a binary the old units still suit).
        if refreshes_units(&plan, env!("CARGO_PKG_VERSION")) {
            refresh_units(&r, &p, host, &self.ssh_target).await?;
        } else if let Plan::Install {
            version: Some(version),
        } = &plan
        {
            eprintln!(
                "  {} {}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Needs),
                t!(
                    "cmd_crew_units_update_skipped",
                    host = host,
                    cli = env!("CARGO_PKG_VERSION"),
                    version = version.as_str(),
                    target = self.ssh_target.as_str()
                )
            );
        }
        if matches!(plan, Plan::Install { .. }) {
            refresh_capture(&p, host, &self.ssh_target).await?;
        }
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!(
                "cmd_crew_update_done",
                host = host,
                target = self.ssh_target.as_str()
            )
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(version: Option<&str>, rollback: bool, binary: bool) -> UpdateArgs {
        UpdateArgs {
            ssh_target: "me@server".into(),
            version: version.map(Into::into),
            rollback,
            port: 22,
            binary: binary.then(|| "/tmp/atlas".into()),
            identity: None,
            sudo_password_stdin: false,
        }
    }

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: UpdateArgs,
    }

    // The flags Atlas Desktop sends: the password is a bool (it comes on stdin), never a value on argv.
    #[test]
    fn the_desktops_flags_parse() {
        use clap::Parser as _;
        let c = Cli::try_parse_from([
            "x",
            "me@server",
            "--sudo-password-stdin",
            "--identity",
            "/k/id_ed25519",
            "--rollback",
        ])
        .unwrap();
        assert!(c.args.sudo_password_stdin && c.args.rollback);
        assert_eq!(c.args.identity.as_deref(), Some("/k/id_ed25519".as_ref()));
        // A value after the flag is not a password: it is read as another positional and refused.
        assert!(
            Cli::try_parse_from(["x", "me@server", "--sudo-password-stdin", "hunter2"]).is_err()
        );
    }

    // Atlas Desktop reads how a swap ended from this line, never from the translated error.
    #[test]
    fn a_rolled_back_or_dead_swap_prints_a_marker_a_good_one_does_not() {
        assert_eq!(outcome_marker(3), Some("rolled_back"));
        assert_eq!(outcome_marker(4), Some("down"));
        for code in [0, 1, 2, 255] {
            assert_eq!(outcome_marker(code), None, "{code}");
        }
    }

    #[test]
    fn sudo_password_never_in_argv() {
        // This struct literal is exhaustive: a password String field added to UpdateArgs breaks it.
        let _args = UpdateArgs {
            ssh_target: "ubuntu@example.com".into(),
            version: None,
            rollback: false,
            port: 22,
            binary: None,
            identity: None,
            sudo_password_stdin: true,
        };
    }

    // Issue #203: an update is pinned to the CLI's version unless told otherwise.
    #[test]
    fn the_default_is_the_clis_own_version() {
        assert_eq!(
            plan(&args(None, false, false), "1.6.0").unwrap(),
            Plan::Install {
                version: Some("1.6.0".into())
            }
        );
    }

    #[test]
    fn a_version_flag_wins_and_a_leading_v_is_accepted() {
        for v in ["1.5.2", "v1.5.2"] {
            assert_eq!(
                plan(&args(Some(v), false, false), "1.6.0").unwrap(),
                Plan::Install {
                    version: Some("1.5.2".into())
                }
            );
        }
        assert_eq!(
            plan(&args(Some("1.7.0-alpha.3"), false, false), "1.6.0").unwrap(),
            Plan::Install {
                version: Some("1.7.0-alpha.3".into())
            }
        );
    }

    // The version ends up in a URL on the server: anything but a semver is refused before any ssh.
    #[test]
    fn a_version_that_is_not_semver_is_refused() {
        for bad in ["latest", "1.6", "1.6.0; rm -rf /", "../x", "", "v"] {
            let e = plan(&args(Some(bad), false, false), "1.6.0").unwrap_err();
            assert!(e.to_string().contains("not a version"), "{bad}: {e}");
        }
    }

    #[test]
    fn rollback_installs_nothing() {
        assert_eq!(
            plan(&args(None, true, false), "1.6.0").unwrap(),
            Plan::Rollback
        );
    }

    // Incident (1.5.0-alpha.29): the update swapped the binary and left the unit of the older install, under which the new helper
    // fails closed. The units are the CLI's own release's, so they follow an install of that release (or an upload), never
    // another version (the binary would get units that are not its own) and never a rollback (nothing says which units the
    // previous binary ran under; the newer unit grants a superset).
    #[test]
    fn units_follow_an_install_of_this_clis_release_or_an_upload_never_a_rollback_or_another_version()
     {
        let cli = "1.5.0-alpha.29";
        let plan_of = |a: &UpdateArgs| plan(a, cli).unwrap();
        assert!(refreshes_units(&plan_of(&args(None, false, false)), cli));
        assert!(refreshes_units(
            &plan_of(&args(Some("v1.5.0-alpha.29"), false, false)),
            cli
        ));
        assert!(refreshes_units(&plan_of(&args(None, false, true)), cli));
        assert!(!refreshes_units(&plan_of(&args(None, true, false)), cli));
        for other in ["1.5.0-alpha.28", "1.6.0"] {
            assert!(
                !refreshes_units(&plan_of(&args(Some(other), false, false)), cli),
                "{other}"
            );
        }
    }

    // An uploaded binary has no known version: the health check accepts any answering hostd.
    #[test]
    fn an_uploaded_binary_has_no_expected_version() {
        assert_eq!(
            plan(&args(None, false, true), "1.6.0").unwrap(),
            Plan::Install { version: None }
        );
    }
}
