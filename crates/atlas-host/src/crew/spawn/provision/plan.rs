//! The ordered steps that create and remove a crewmate user: pure, and the one place their order is read.

use super::*;

/// Who owns a path: a crewmate user, or the crew user that runs hostd.
///
/// The group is what lets hostd (the crew user, whose groups are fixed when its process starts) reach a
/// crewmate's files: a group made for a crewmate after hostd started can never be one of hostd's, so what hostd
/// must reach is in the crew user's own primary group instead (found by the real-systemd end-to-end test).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// Owned by root, in root's group: a directory the crewmate must be able to enter but never change.
    Root,
    /// Owned by the crewmate, in the crew user's group: the crewmate uses it and hostd reaches it.
    Crewmate,
    /// Owned and grouped by the crewmate alone: nobody else, hostd included, needs it.
    CrewmatePrivate,
    /// Owned by the crew user (hostd), in the crewmate's group so the agent can read it.
    Crew,
    /// Owned and grouped by the crew user: a directory every crewmate shares (the heavy queue).
    CrewOwn,
}

/// One action of a plan, in the order it must run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `useradd` unless the user exists.
    CreateUser { user: String, dir: PathBuf },
    /// A directory with this mode and owner (and the group [`Who`] says).
    Dir {
        path: PathBuf,
        mode: u32,
        owner: Who,
    },
    /// An empty file with this mode if it does not exist yet.
    File {
        path: PathBuf,
        mode: u32,
        owner: Who,
    },
    /// SIGKILL every process of the user (`userdel` refuses a user with processes).
    KillProcesses { user: String },
    /// `userdel` (and its group) when the user exists.
    DeleteUser { user: String },
    /// Delete the crewmate's directory.
    RemoveTree { path: PathBuf },
    /// Namespace mode: give the user its address (and its subuid range when containers are installed). Does nothing on a
    /// server that is not in namespace mode.
    Net { user: String },
    /// Forget the user's address and delete its namespace and veth.
    NetRemove { user: String },
    /// Rewrite the egress rules from the users that exist now.
    Egress,
}

/// What a plan needs to know about the server.
#[derive(Debug, Clone)]
pub struct PlanCfg {
    /// The crew user (hostd's account).
    pub crew: String,
    pub cm_root: String,
}

/// Create a crewmate's account and directories. The layout is the one `layout::Isolated` names:
///
/// ```text
/// <dir>/              root:root           0711   the crewmate (and hostd) only traverse it; nobody can replace what is in it
/// <dir>/home          crewmate:crewmate   0700   $HOME: the engines' sign-ins
/// <dir>/work          crewmate:crew-group 2770   setgid: hostd (group) writes, files keep the group
/// <dir>/tasks         crewmate:crew-group 2770   a worktree per task when the crewmate runs several at once (#802)
/// <dir>/crew-runtime  crew:crewmate       0750   hostd writes what the agent reads; the agent cannot change it
/// <dir>/crew-runtime/codex-home crew:crewmate 1770   codex's CODEX_HOME: the agent writes its state, never hostd's files (sticky)
/// <dir>/memory.md     crewmate:crew-group 0660   the agent appends, hostd edits
/// <root>/heavy        crew:crew           1777   the heavy queue every crewmate shares (`atlas run --heavy`, #970)
/// ```
pub fn provision_plan(cfg: &PlanCfg, user: &str) -> Result<Vec<Step>, Refused> {
    let slug = slug_of(user)?;
    let dir = Path::new(&cfg.cm_root).join(slug);
    Ok(vec![
        Step::CreateUser {
            user: user.to_string(),
            dir: dir.clone(),
        },
        Step::Dir {
            path: dir.clone(),
            mode: 0o711,
            owner: Who::Root,
        },
        Step::Dir {
            path: dir.join("home"),
            mode: 0o700,
            owner: Who::CrewmatePrivate,
        },
        Step::Dir {
            path: dir.join("work"),
            mode: 0o2770,
            owner: Who::Crewmate,
        },
        Step::Dir {
            path: dir.join("tasks"),
            mode: 0o2770,
            owner: Who::Crewmate,
        },
        Step::Dir {
            path: dir.join("crew-runtime"),
            mode: 0o750,
            owner: Who::Crew,
        },
        Step::Dir {
            path: dir.join("run"),
            mode: 0o700,
            owner: Who::CrewmatePrivate,
        },
        // codex's own `CODEX_HOME` (R16): codex writes its state there (sessions, sqlite, sign-in), so the crewmate's
        // group may write; the sticky bit keeps it from changing, deleting or renaming what hostd renders there
        // (`config.toml`, `hooks.json`), so no hook file it plants can ever be loaded. The parent is not writable
        // for the crewmate, so it cannot swap the directory itself.
        Step::Dir {
            path: dir.join("crew-runtime").join("codex-home"),
            mode: 0o1770,
            owner: Who::Crew,
        },
        Step::File {
            path: dir.join("memory.md"),
            mode: 0o660,
            owner: Who::Crewmate,
        },
        Step::Net {
            user: user.to_string(),
        },
        // The one heavy queue of the server (`atlas_core::heavy::shared_dir`): sticky and world-writable so every
        // crewmate, whatever its `$HOME`, takes its place in the same line and none can remove another's entry.
        Step::Dir {
            path: Path::new(&cfg.cm_root).join("heavy"),
            mode: 0o1777,
            owner: Who::CrewOwn,
        },
        Step::Egress,
    ])
}

/// Remove a crewmate's account. Processes first, the account second, the files only on `purge`
/// (without it they stay, owned by a uid that is about to be reusable: the caller says so).
pub fn deprovision_plan(cfg: &PlanCfg, user: &str, purge: bool) -> Result<Vec<Step>, Refused> {
    let slug = slug_of(user)?;
    let mut steps = vec![
        Step::KillProcesses {
            user: user.to_string(),
        },
        Step::DeleteUser {
            user: user.to_string(),
        },
    ];
    if purge {
        steps.push(Step::RemoveTree {
            path: Path::new(&cfg.cm_root).join(slug),
        });
    }
    steps.push(Step::NetRemove {
        user: user.to_string(),
    });
    steps.push(Step::Egress);
    Ok(steps)
}

/// The process and filesystem boundary: the real [`System`] touches the machine, a test's recorder
/// does not.
pub trait Host {
    fn user_exists(&self, user: &str) -> bool;
    fn run(&self, argv: &[&str]) -> io::Result<()>;
    fn dir(&self, path: &Path, mode: u32, owner: &Who, crewmate: &str) -> io::Result<()>;
    fn file(&self, path: &Path, mode: u32, owner: &Who, crewmate: &str) -> io::Result<()>;
    fn kill_user(&self, user: &str) -> io::Result<()>;
    fn remove_tree(&self, path: &Path) -> io::Result<()>;
    fn egress(&self) -> io::Result<()>;
    /// Remember what `user` may reach, resolve its hosts, rewrite the rules; what was applied.
    fn set_egress(&self, user: &str, spec: &Spec) -> io::Result<Applied>;
    /// Namespace mode: the user's address and subuid range ([`Step::Net`]). Nothing when the mode is off.
    fn net(&self, _user: &str) -> io::Result<()> {
        Ok(())
    }
    fn net_remove(&self, _user: &str) -> io::Result<()> {
        Ok(())
    }
    /// Where the user sits, `None` when the server is not in namespace mode.
    fn net_info(&self, _user: &str) -> io::Result<Option<NetInfo>> {
        Ok(None)
    }
    /// A descriptor of the user's namespace, made if needed.
    fn net_fd(&self, _user: &str) -> io::Result<OwnedFd> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Give the user the subuid/subgid range its rootless containers map.
    fn subids(&self, _user: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Whether the crewmates' firewall tables are loaded: a namespace is handed out only while they are (the helpers that join it
    /// cannot look: `nft list` needs `CAP_NET_ADMIN`, which this service has and the containers unit must not).
    fn egress_ready(&self) -> io::Result<()> {
        Ok(())
    }
}

/// Run `steps` in order; the first failure stops the plan and is returned with the step named.
pub fn execute(host: &dyn Host, cfg: &PlanCfg, crewmate: &str, steps: &[Step]) -> io::Result<()> {
    for step in steps {
        run_step(host, cfg, crewmate, step)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", describe(step))))?;
    }
    Ok(())
}

fn run_step(host: &dyn Host, cfg: &PlanCfg, crewmate: &str, step: &Step) -> io::Result<()> {
    match step {
        Step::CreateUser { user, dir } => {
            if host.user_exists(user) {
                return Ok(());
            }
            // The parent of the crewmates' directories exists before any of them (`atlas crew
            // install`); `--home-dir` is only recorded, never created.
            host.run(&[
                "useradd",
                "--system",
                "--user-group",
                "--no-create-home",
                "--home-dir",
                &dir.join("home").to_string_lossy(),
                "--shell",
                "/usr/sbin/nologin",
                user,
            ])
        }
        Step::Dir { path, mode, owner } => host.dir(path, *mode, owner, crewmate),
        Step::File { path, mode, owner } => host.file(path, *mode, owner, crewmate),
        Step::KillProcesses { user } => {
            if host.user_exists(user) {
                host.kill_user(user)?;
            }
            Ok(())
        }
        Step::DeleteUser { user } => {
            if host.user_exists(user) {
                host.run(&["userdel", user])?;
            }
            Ok(())
        }
        Step::RemoveTree { path } => {
            // Only ever a crewmate directory directly under the root.
            if path.parent() != Some(Path::new(&cfg.cm_root)) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "not a crewmate directory",
                ));
            }
            host.remove_tree(path)
        }
        Step::Egress => host.egress(),
        Step::Net { user } => host.net(user),
        Step::NetRemove { user } => host.net_remove(user),
    }
}

fn describe(step: &Step) -> String {
    match step {
        Step::CreateUser { user, .. } => format!("creating user {user}"),
        Step::Dir { path, .. } => format!("preparing {}", path.display()),
        Step::File { path, .. } => format!("preparing {}", path.display()),
        Step::KillProcesses { user } => format!("ending the processes of {user}"),
        Step::DeleteUser { user } => format!("removing user {user}"),
        Step::RemoveTree { path } => format!("deleting {}", path.display()),
        Step::Egress => "updating the egress rules".to_string(),
        Step::Net { user } => format!("giving {user} its network namespace"),
        Step::NetRemove { user } => format!("removing the network namespace of {user}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    // ---- per-crewmate egress (#693) ---------------------------------------------------------------

    use super::egress::tests::FakeResolver;

    #[test]
    fn provisioning_creates_the_user_then_its_directories_with_the_documented_modes() {
        let rec = Rec::default();
        run_plan(&rec, &provision_plan(&cfg(), USER).unwrap()).unwrap();
        let log = rec.log.lock().clone();
        assert_eq!(
            log,
            [
                "useradd --system --user-group --no-create-home --home-dir /var/lib/atlas-cm/3f2a9c1e5b7d/home --shell /usr/sbin/nologin atlas-cm-3f2a9c1e5b7d",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d 711 Root",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d/home 700 CrewmatePrivate",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d/work 2770 Crewmate",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d/tasks 2770 Crewmate",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d/crew-runtime 750 Crew",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d/run 700 CrewmatePrivate",
                "dir /var/lib/atlas-cm/3f2a9c1e5b7d/crew-runtime/codex-home 1770 Crew",
                "file /var/lib/atlas-cm/3f2a9c1e5b7d/memory.md 660 Crewmate",
                "net atlas-cm-3f2a9c1e5b7d",
                "dir /var/lib/atlas-cm/heavy 1777 CrewOwn",
                "egress",
            ]
        );
    }

    // Idempotent: provisioning a user that exists must not run useradd again (it would fail),
    // and still repairs directories and modes.
    #[test]
    fn provisioning_an_existing_user_skips_useradd_and_still_repairs_the_directories() {
        let rec = Rec {
            exists: true,
            ..Rec::default()
        };
        run_plan(&rec, &provision_plan(&cfg(), USER).unwrap()).unwrap();
        let log = rec.log.lock();
        assert!(!log.iter().any(|l| l.starts_with("useradd")), "{log:?}");
        assert!(log.iter().any(|l| l.starts_with("dir ")));
        assert_eq!(log.last().unwrap(), "egress");
    }

    #[test]
    fn deprovisioning_kills_then_deletes_the_user_and_keeps_the_files_unless_purged() {
        let rec = Rec {
            exists: true,
            ..Rec::default()
        };
        run_plan(&rec, &deprovision_plan(&cfg(), USER, false).unwrap()).unwrap();
        assert_eq!(
            *rec.log.lock(),
            [
                "kill atlas-cm-3f2a9c1e5b7d",
                "userdel atlas-cm-3f2a9c1e5b7d",
                "net_remove atlas-cm-3f2a9c1e5b7d",
                "egress"
            ]
        );
        let rec = Rec {
            exists: true,
            ..Rec::default()
        };
        run_plan(&rec, &deprovision_plan(&cfg(), USER, true).unwrap()).unwrap();
        assert_eq!(
            *rec.log.lock(),
            [
                "kill atlas-cm-3f2a9c1e5b7d",
                "userdel atlas-cm-3f2a9c1e5b7d",
                "rm /var/lib/atlas-cm/3f2a9c1e5b7d",
                "net_remove atlas-cm-3f2a9c1e5b7d",
                "egress"
            ]
        );
    }

    // Deleting a crewmate whose user is already gone (a retry, a half-finished delete) must finish,
    // not fail on `userdel`.
    #[test]
    fn deprovisioning_a_user_that_is_already_gone_still_cleans_up() {
        let rec = Rec::default(); // exists: false
        run_plan(&rec, &deprovision_plan(&cfg(), USER, true).unwrap()).unwrap();
        assert_eq!(
            *rec.log.lock(),
            [
                "rm /var/lib/atlas-cm/3f2a9c1e5b7d",
                "net_remove atlas-cm-3f2a9c1e5b7d",
                "egress"
            ]
        );
    }

    #[test]
    fn a_failing_step_stops_the_plan_and_names_what_failed() {
        let rec = Rec {
            fail_on: Some("useradd"),
            ..Rec::default()
        };
        let e = run_plan(&rec, &provision_plan(&cfg(), USER).unwrap()).unwrap_err();
        assert!(
            e.to_string()
                .contains("creating user atlas-cm-3f2a9c1e5b7d"),
            "{e}"
        );
        assert_eq!(rec.log.lock().len(), 1, "nothing ran after the failure");
    }

    // The service interpolates nothing into a shell, but the names still become paths and argv:
    // every plan refuses what is not exactly a crewmate user.
    #[test]
    fn plans_refuse_anything_that_is_not_a_crewmate_user() {
        for bad in [
            "root",
            "atlas-crew",
            "",
            "atlas-cm-../../etc",
            "atlas-cm-3f2a9c1e5b7d/x",
            "-r",
        ] {
            assert!(provision_plan(&cfg(), bad).is_err(), "{bad:?}");
            assert!(deprovision_plan(&cfg(), bad, true).is_err(), "{bad:?}");
        }
    }

    // RemoveTree is the one step that deletes recursively as root: a plan edited to point
    // anywhere but a direct child of the crewmates' root is refused at execution too.
    #[test]
    fn remove_tree_only_deletes_a_direct_child_of_the_crewmates_root() {
        let rec = Rec::default();
        for bad in [
            "/",
            "/var/lib",
            "/var/lib/atlas-cm",
            "/var/lib/atlas-cm/x/y",
            "/etc",
        ] {
            let e = run_plan(&rec, &[Step::RemoveTree { path: bad.into() }]).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{bad}");
        }
        assert!(rec.log.lock().is_empty());
    }
}
