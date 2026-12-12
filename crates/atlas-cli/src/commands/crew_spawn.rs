//! `atlas crew-spawn`: the two root services behind one-Linux-user-per-crewmate (issue #200). Run by
//! systemd (`atlas-crew-spawn.service`, `atlas-crew-provision.service`), never by hand on a normal day.
//!
//! - default: the spawn helper, which starts each crewmate's agent as its own user
//!   (`atlas_host::crew::spawn::server`).
//! - `--provision`: the provisioning service, which creates and removes a crewmate's user and keeps the
//!   egress rules in step (`atlas_host::crew::spawn::provision`).
//! - `--containers`: the containers helper, which runs the crewmates' rootless Docker daemons and nothing else
//!   (`atlas_host::crew::spawn::containers`, `atlas-crew-containers.service`).
//!
//! All take their socket from systemd (socket activation, fd 3) and serve only the crew user, whose
//! name they read from the socket's group. `--socket` and `--crew-user` run one by hand, for tests.

use anyhow::{Result, bail};
use clap::Args;

use super::AtlasCommand;

#[derive(Debug, Args)]
pub struct CrewSpawnArgs {
    /// Run the provisioning service (users, directories, egress rules) instead of the spawn helper
    #[arg(long)]
    pub provision: bool,
    /// Run the containers helper (`atlas-crew-containers.service`): it starts and ends each crewmate's rootless Docker daemon and
    /// serves nothing else, in a unit that has the relaxed sandbox those daemons need, so the spawn helper keeps its own
    #[arg(long, conflicts_with_all = ["provision", "provision_user", "versions", "net_setup"])]
    pub containers: bool,
    /// Listen on this socket path instead of the one systemd passes (running by hand)
    #[arg(long, value_name = "PATH", requires = "crew_user")]
    pub socket: Option<std::path::PathBuf>,
    /// The only user (besides root) that may connect, when `--socket` is given
    #[arg(long, value_name = "USER", requires = "socket")]
    pub crew_user: Option<String>,
    /// Provision one crewmate's user and directories now, with the plan the provisioning service runs,
    /// then exit: `--provision-user <CREWMATE USER> <CREW USER>`. What `atlas crew install` runs for the
    /// crewmates that exist, so the installer and the service share one code path
    #[arg(
        long,
        num_args = 2,
        value_names = ["CREWMATE_USER", "CREW_USER"],
        conflicts_with_all = ["provision", "socket", "crew_user"]
    )]
    pub provision_user: Option<Vec<String>>,
    /// Ask the two running helpers for their versions, print them as JSON and exit. Not for root: the crew user may ask
    /// (their sockets let only it in). What `atlas crew status` runs to tell a helper that is older than hostd
    #[arg(
        long,
        conflicts_with_all = ["provision", "socket", "crew_user", "provision_user"]
    )]
    pub versions: bool,
    /// Decide whether this server runs crewmates in network namespaces (a self-test on this machine) and record it, then
    /// exit. What `atlas crew install` runs as root
    #[arg(
        long,
        conflicts_with_all = ["provision", "socket", "crew_user", "provision_user", "versions"]
    )]
    pub net_setup: bool,
    /// With `--net-setup`: the address block for the crewmates' `/30`s (default 198.18.0.0/15); an overlap with a route of
    /// this server is an error
    #[arg(long, value_name = "CIDR", requires = "net_setup")]
    pub net_prefix: Option<String>,
    /// With `--net-setup`: the first id of the block the crewmates' subuid ranges come from (`atlas crew install --containers
    /// --subid-base`); cannot change while a crewmate has a range
    #[arg(long, value_name = "ID", requires = "net_setup")]
    pub subid_base: Option<u32>,
    /// With `--net-setup`: turn namespace mode off
    #[arg(long, requires = "net_setup")]
    pub net_off: bool,
}

impl AtlasCommand for CrewSpawnArgs {
    #[cfg(unix)]
    async fn run(self) -> Result<()> {
        use atlas_host::crew::spawn::{containers, exec, provision, server};

        if self.versions {
            println!("{}", helper_versions());
            return Ok(());
        }
        if atlas_core::sys::euid() != 0 {
            // i18n-ignore: output of a systemd unit, read in the journal by an administrator
            bail!(
                "atlas crew-spawn runs as root (it is started by systemd: atlas-crew-spawn.service)"
            );
        }
        if self.net_setup {
            let opts = atlas_host::crew::spawn::netns::SetupOpts {
                prefix: self.net_prefix.clone(),
                off: self.net_off,
                subid_base: self.subid_base,
            };
            let said = atlas_host::crew::spawn::netns::setup(
                &opts,
                std::path::Path::new(atlas_host::crew::spawn::netns::NET_STATE_FILE),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            for line in said {
                println!("{line}");
            }
            return Ok(());
        }
        if let Some(names) = &self.provision_user {
            let (user, crew) = (&names[0], &names[1]);
            return match provision::Service::production(crew, exec::lookup(crew)?.uid)
                .handle(provision::ProvRequest::Provision { user: user.clone() })
            {
                provision::ProvResponse::Error { reason } => bail!("{reason}"),
                _ => Ok(()),
            };
        }
        let (listener, user, uid) = match (&self.socket, &self.crew_user) {
            (Some(path), Some(user)) => {
                let uid = exec::lookup(user)?.uid;
                (server::bind(path)?, user.clone(), uid)
            }
            _ => {
                let l = server::listener_from_systemd().ok_or_else(|| {
                    // i18n-ignore: output of a systemd unit, read in the journal by an administrator
                    anyhow::anyhow!(
                        "no socket from systemd (LISTEN_FDS): start atlas-crew-spawn.socket, or pass --socket and --crew-user"
                    )
                })?;
                let (user, uid) = server::crew_user_of_socket(&l)?;
                (l, user, uid)
            }
        };
        // i18n-ignore: log line of a systemd unit, read in the journal
        eprintln!(
            "atlas crew-spawn{}: serving {user} (uid {uid})",
            if self.provision {
                " --provision"
            } else if self.containers {
                " --containers"
            } else {
                ""
            }
        );
        // The services are plain blocking loops on their own threads: off the async runtime.
        let (provisioning, containers) = (self.provision, self.containers);
        tokio::task::spawn_blocking(move || {
            if provisioning {
                provision::Service::production(&user, uid).serve(listener)
            } else if containers {
                containers::Containers::new(
                    server::Config::production_containers(uid),
                    containers::Seams::production(),
                )
                .serve(listener)
            } else {
                server::Server::new(server::Config::production(uid)).serve(listener)
            }
        })
        .await??;
        Ok(())
    }

    #[cfg(not(unix))]
    async fn run(self) -> Result<()> {
        let _ = self;
        // i18n-ignore: output of a systemd unit, read in the journal by an administrator
        bail!("atlas crew-spawn needs Linux")
    }
}

/// `{"spawn": {"reachable", "version"}, "provision": {...}, "containers": {...}}`: whether each helper's socket takes a connection and what
/// version it answers (`null` for one that does not know the question, which predates it).
#[cfg(unix)]
fn helper_versions() -> serde_json::Value {
    use atlas_host::crew::spawn::{client::Client, layout, provision::ProvClient};
    let spawn = layout::socket_path();
    let provision = layout::provision_socket_path();
    let containers = layout::containers_socket_path();
    let reachable = |p: &std::path::Path| std::os::unix::net::UnixStream::connect(p).is_ok();
    let about = Client::at(&spawn).about().ok();
    serde_json::json!({
        "spawn": {
            "reachable": reachable(&spawn),
            "version": about.as_ref().map(|a| a.version.clone()),
            "caps": about.map(|a| a.caps).unwrap_or_default(),
        },
        "provision": {
            "reachable": reachable(&provision),
            "version": ProvClient::at(&provision).version().ok(),
        },
        // Only a server installed with `--containers` has this unit; `null` otherwise.
        "containers": layout::active_at(&containers).then(|| serde_json::json!({
            "reachable": reachable(&containers),
            "version": Client::at(&containers).about().ok().map(|a| a.version),
        })),
        // `kernel.yama.ptrace_scope`: 0 lets a process attach to any other of its user (#951).
        "hook_binding": {
            "ptrace_scope": std::fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok()),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        a: CrewSpawnArgs,
    }

    #[test]
    fn socket_and_crew_user_go_together_and_provision_is_a_flag() {
        assert!(Cli::try_parse_from(["x"]).is_ok());
        assert!(
            Cli::try_parse_from(["x", "--provision"])
                .unwrap()
                .a
                .provision
        );
        let a = Cli::try_parse_from(["x", "--socket", "/s", "--crew-user", "u"])
            .unwrap()
            .a;
        assert_eq!(a.crew_user.as_deref(), Some("u"));
        assert!(Cli::try_parse_from(["x", "--socket", "/s"]).is_err());
        assert!(Cli::try_parse_from(["x", "--crew-user", "u"]).is_err());
    }

    #[test]
    fn containers_is_a_mode_of_its_own_and_excludes_the_other_modes() {
        assert!(
            Cli::try_parse_from(["x", "--containers"])
                .unwrap()
                .a
                .containers
        );
        assert!(Cli::try_parse_from(["x", "--containers", "--provision"]).is_err());
        assert!(Cli::try_parse_from(["x", "--containers", "--net-setup"]).is_err());
        assert!(Cli::try_parse_from(["x", "--containers", "--versions"]).is_err());
    }

    // The installer's one-shot: a crewmate user and the crew user, and nothing else with it.
    #[test]
    fn provision_user_takes_the_crewmate_and_the_crew_user_and_excludes_the_service_flags() {
        let a = Cli::try_parse_from([
            "x",
            "--provision-user",
            "atlas-cm-3f2a9c1e5b7d",
            "atlas-crew",
        ])
        .unwrap()
        .a;
        assert_eq!(
            a.provision_user.as_deref(),
            Some(
                &[
                    "atlas-cm-3f2a9c1e5b7d".to_string(),
                    "atlas-crew".to_string()
                ][..]
            )
        );
        assert!(Cli::try_parse_from(["x", "--provision-user", "only-one"]).is_err());
        assert!(Cli::try_parse_from(["x", "--provision-user", "a", "b", "--provision"]).is_err());
    }

    // Not root, not under systemd: it refuses with the reason instead of serving a socket nobody gave it.
    #[cfg(unix)]
    #[tokio::test]
    async fn it_refuses_to_run_as_anyone_but_root() {
        if atlas_core::sys::euid() == 0 {
            return;
        }
        let e = CrewSpawnArgs {
            provision: false,
            containers: false,
            socket: None,
            crew_user: None,
            provision_user: None,
            versions: false,
            net_setup: false,
            net_prefix: None,
            net_off: false,
            subid_base: None,
        }
        .run()
        .await
        .unwrap_err();
        assert!(e.to_string().contains("runs as root"), "{e}");
    }
}
