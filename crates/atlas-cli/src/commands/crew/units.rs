//! Whether the unit files of the root helpers on a crew server are the ones this atlas writes, and what `atlas crew
//! update` does when they are not.
//!
//! `atlas crew update` swaps the binary; the units (`/etc/systemd/system/atlas-crew-*.{socket,service}`) were only ever
//! written by `atlas crew install`. A helper binary can need something its unit must grant (1.5.0-alpha.29 empties the
//! bounding set and needs `CAP_SETPCAP`; the unit of an older install lacks it), so a server updated without reinstalling
//! ran a helper under a unit older than that binary expects, and every task failed. The server's files are compared by
//! hash with the text this atlas writes ([`isolation::unit_files`], [`isolation::containers_unit_files`]), for `status`
//! (a stale unit is said, never "up to date") and for `update` (a differing unit is rewritten and the helpers restarted,
//! through the same functions and steps `install` uses).
//!
//! Pure functions, like the rest of this folder: what the server printed goes in, state and actions come out.

use std::collections::BTreeMap;

use atlas_core::crew::{LEGACY_USER, USER};
use sha2::{Digest, Sha256};

use super::isolation::{
    Action, CONTAINERS_UNIT, SPAWN_UNIT, containers_start_steps, containers_unit_files,
    start_steps, unit_files,
};
use super::layout::{Account, WHICH_USER};

/// Whether a helper's unit files are the ones this atlas writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UnitState {
    Current,
    /// A file of the helper's unit differs from this atlas's text, or is missing.
    Stale,
    /// Nothing to say: the server was not asked, has no isolation, or the helper is not installed there.
    #[default]
    Unknown,
}

impl UnitState {
    pub fn name(self) -> &'static str {
        match self {
            UnitState::Current => "current",
            UnitState::Stale => "stale",
            UnitState::Unknown => "unknown",
        }
    }
}

/// What the server holds: the crew user its sockets belong to and the SHA-256 of each unit file this atlas writes that
/// exists there (`path` to hex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    account: Account,
    hashes: BTreeMap<String, String>,
}

/// The account of a server by its user name: the unit files name the crew user (the group of the sockets).
fn account_of(user: &str) -> Account {
    let user = if user == LEGACY_USER {
        LEGACY_USER
    } else {
        USER
    };
    Account {
        user,
        home: format!("/var/lib/{user}"),
        create: false,
    }
}

/// Every path this atlas may write, whatever the server: the helpers' units and the containers helper's.
fn all_paths() -> Vec<String> {
    let a = account_of(USER);
    unit_files(&a)
        .into_iter()
        .chain(containers_unit_files(&a))
        .map(|(path, _)| path)
        .collect()
}

/// Shell, on the server, that prints `user <crew user>` and then `sha256sum`'s line for every unit file that exists
/// (a missing one prints nothing). The files are world-readable (0644), so it needs no sudo and `status` runs it as is.
pub fn probe_script() -> String {
    format!(
        "echo \"user $({WHICH_USER})\"; sha256sum {} 2>/dev/null; true",
        all_paths().join(" ")
    )
}

/// What [`probe_script`] printed; `None` when it is not that report.
pub fn parse(text: &str) -> Option<Found> {
    let mut lines = text.lines();
    let user = lines.next()?.trim().strip_prefix("user ")?;
    let hashes = lines
        .filter_map(|l| {
            let (hash, path) = l.trim().split_once(char::is_whitespace)?;
            let path = path.trim_start_matches([' ', '*']);
            (hash.len() == 64).then(|| (path.to_owned(), hash.to_owned()))
        })
        .collect();
    Some(Found {
        account: account_of(user.trim()),
        hashes,
    })
}

fn sha(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn path_of(unit: &str, suffix: &str) -> String {
    format!("/etc/systemd/system/{unit}.{suffix}")
}

impl Found {
    /// The server has isolation (the spawn helper's unit exists); without it there is nothing to compare or refresh.
    fn isolated(&self) -> bool {
        self.hashes.contains_key(&path_of(SPAWN_UNIT, "service"))
    }

    /// The containers helper is installed (`--containers`): its units exist, and are refreshed like the others.
    fn has_containers(&self) -> bool {
        self.hashes
            .contains_key(&path_of(CONTAINERS_UNIT, "socket"))
    }

    /// The files this atlas would write on this server, in the order install writes them: the helpers' units, and the
    /// containers helper's only where it is installed. Nothing here depends on `--no-namespaces`: the namespace mode
    /// lives in the state file `crew-spawn --net-setup` writes, never in a unit.
    fn expected(&self) -> Vec<(String, String)> {
        let mut v = unit_files(&self.account).to_vec();
        if self.has_containers() {
            v.extend(containers_unit_files(&self.account));
        }
        v
    }

    /// The files whose text on the server is not the text this atlas writes (a missing one included), with that text.
    fn stale(&self) -> Vec<(String, String)> {
        if !self.isolated() {
            return vec![];
        }
        self.expected()
            .into_iter()
            .filter(|(path, text)| self.hashes.get(path) != Some(&sha(text)))
            .collect()
    }
}

/// The state of the unit files of one helper (`unit` is its systemd unit: [`SPAWN_UNIT`], [`PROVISION_UNIT`] or
/// [`CONTAINERS_UNIT`]) on a server that was probed.
pub fn state(found: Option<&Found>, unit: &str) -> UnitState {
    let Some(f) = found.filter(|f| f.isolated()) else {
        return UnitState::Unknown;
    };
    if unit == CONTAINERS_UNIT && !f.has_containers() {
        return UnitState::Unknown;
    }
    let mine = [path_of(unit, "socket"), path_of(unit, "service")];
    if f.stale().iter().any(|(path, _)| mine.contains(path)) {
        UnitState::Stale
    } else {
        UnitState::Current
    }
}

/// Whether any unit file this atlas writes differs on the server (the cue for `status` to name the fix).
pub fn any_stale(found: Option<&Found>) -> bool {
    found.is_some_and(|f| !f.stale().is_empty())
}

/// What `atlas crew update` does to the units after the binary is swapped and hostd answers: write each file that
/// differs, reload systemd and restart the helpers exactly as `install` does ([`start_steps`], and
/// [`containers_start_steps`] when the containers helper's files changed). Nothing on a server without isolation or
/// with every file current: an update never installs isolation, it only keeps the units level with the binary.
pub fn refresh_actions(found: &Found) -> Vec<Action> {
    let stale = found.stale();
    if stale.is_empty() {
        return vec![];
    }
    let is_containers = |path: &str| {
        path == path_of(CONTAINERS_UNIT, "socket") || path == path_of(CONTAINERS_UNIT, "service")
    };
    let core = stale.iter().any(|(p, _)| !is_containers(p));
    let containers = stale.iter().any(|(p, _)| is_containers(p));
    let mut v: Vec<Action> = stale
        .into_iter()
        .map(|(file, contents)| Action::Write { file, contents })
        .collect();
    if core {
        v.extend(start_steps().into_iter().map(Action::Run));
    } else {
        v.push(Action::Run("sudo systemctl daemon-reload".to_string()));
    }
    if containers {
        v.extend(containers_start_steps().into_iter().map(Action::Run));
    }
    v
}

/// The files `actions` write, by name (for the line `update` prints).
pub fn written(actions: &[Action]) -> Vec<&str> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Write { file, .. } => Some(file.rsplit('/').next().unwrap_or(file)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::isolation::{self, NetOpts, PROVISION_UNIT};
    use super::*;

    const HELPER_UNITS: [&str; 3] = [SPAWN_UNIT, PROVISION_UNIT, CONTAINERS_UNIT];

    /// What `probe_script` prints on a server whose units are exactly `files`.
    fn report(user: &str, files: &[(String, String)]) -> String {
        let mut s = format!("user {user}\n");
        for (path, text) in files {
            s.push_str(&format!("{}  {path}\n", sha(text)));
        }
        s
    }

    fn current_server(user: &'static str, containers: bool) -> Vec<(String, String)> {
        let a = account_of(user);
        let mut v = unit_files(&a).to_vec();
        if containers {
            v.extend(containers_unit_files(&a));
        }
        v
    }

    fn the<'a>(path_end: &str, files: &'a mut [(String, String)]) -> &'a mut String {
        &mut files
            .iter_mut()
            .find(|(p, _)| p.ends_with(path_end))
            .unwrap()
            .1
    }

    // The incident: a server installed before network namespaces kept the spawn unit it had (no CAP_SETPCAP), and the 1.5.0-alpha.29
    // helper fails closed without it. The old file differs, so the update rewrites it and restarts the helpers like install does.
    #[test]
    fn a_stale_spawn_unit_is_rewritten_and_the_helpers_restarted_the_way_install_does() {
        let mut files = current_server(USER, false);
        *the("atlas-crew-spawn.service", &mut files) = "[Service]\nCapabilityBoundingSet=CAP_SETUID CAP_SETGID CAP_CHOWN CAP_KILL CAP_DAC_OVERRIDE CAP_SYS_PTRACE CAP_NET_ADMIN\n".into();
        let found = parse(&report(USER, &files)).unwrap();
        let acts = refresh_actions(&found);
        let writes: Vec<_> = acts
            .iter()
            .filter_map(|a| match a {
                Action::Write { file, contents } => Some((file.as_str(), contents.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            writes,
            [(
                "/etc/systemd/system/atlas-crew-spawn.service",
                isolation::service_unit().as_str()
            )],
            "only the file that differs is written, with this release's text"
        );
        assert!(isolation::service_unit().contains("CAP_SETPCAP"));
        // The writes come first, then exactly install's start steps: reload, enable, restart, try-restart.
        let runs: Vec<_> = acts
            .iter()
            .skip(1)
            .map(|a| match a {
                Action::Run(sh) => sh.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(runs, start_steps());
        assert!(matches!(acts[0], Action::Write { .. }));
        assert_eq!(written(&acts), ["atlas-crew-spawn.service"]);
    }

    #[test]
    fn units_that_match_this_release_need_nothing() {
        for containers in [false, true] {
            let found = parse(&report(USER, &current_server(USER, containers))).unwrap();
            assert!(refresh_actions(&found).is_empty(), "{containers}");
            assert!(!any_stale(Some(&found)));
            for u in HELPER_UNITS {
                let want = if u == CONTAINERS_UNIT && !containers {
                    UnitState::Unknown
                } else {
                    UnitState::Current
                };
                assert_eq!(state(Some(&found), u), want, "{u} {containers}");
            }
        }
    }

    // A server with no spawn unit has no isolation: an update never installs it, and status has nothing to compare.
    #[test]
    fn a_server_without_isolation_is_left_alone() {
        for text in ["user atlas-crew\n", "", "error: sha256sum: not found"] {
            let found = parse(text);
            assert_eq!(found.as_ref().map(refresh_actions).unwrap_or_default(), []);
            assert!(!any_stale(found.as_ref()));
            assert_eq!(state(found.as_ref(), SPAWN_UNIT), UnitState::Unknown);
        }
        // Only the oneshots of the firewall exist: still no isolation.
        let only_net: Vec<_> = current_server(USER, false)
            .into_iter()
            .filter(|(p, _)| p.contains("-net"))
            .collect();
        let found = parse(&report(USER, &only_net)).unwrap();
        assert!(refresh_actions(&found).is_empty());
    }

    // The containers helper's units are refreshed where they exist and never created by an update.
    #[test]
    fn the_containers_units_are_refreshed_only_where_they_exist() {
        // Absent: not written, not restarted, even though this atlas could write them.
        let mut files = current_server(USER, false);
        *the("atlas-crew-provision.service", &mut files) = "old".into();
        let acts = refresh_actions(&parse(&report(USER, &files)).unwrap());
        assert!(
            written(&acts)
                .iter()
                .all(|f| !f.starts_with("atlas-crew-containers"))
        );
        assert!(
            !acts
                .iter()
                .any(|a| matches!(a, Action::Run(s) if s.contains("atlas-crew-containers")))
        );
        // Present and stale: written, and the containers socket and service are restarted after the reload.
        let mut files = current_server(USER, true);
        *the("atlas-crew-containers.service", &mut files) = "old".into();
        let acts = refresh_actions(&parse(&report(USER, &files)).unwrap());
        assert_eq!(written(&acts), ["atlas-crew-containers.service"]);
        let runs: Vec<_> = acts
            .iter()
            .filter_map(|a| match a {
                Action::Run(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(runs[0], "sudo systemctl daemon-reload");
        assert_eq!(&runs[1..], containers_start_steps());
        assert_eq!(
            state(
                Some(&parse(&report(USER, &files)).unwrap()),
                CONTAINERS_UNIT
            ),
            UnitState::Stale
        );
    }

    // `--no-namespaces` is a state file, not a unit: the files the update writes are the same on every server, so it can
    // not turn namespaces on. What it must not do is write or run anything of the namespace mode itself.
    #[test]
    fn the_namespace_choice_is_not_in_any_unit_and_the_update_never_decides_it() {
        let off = isolation::install_actions_with(
            &account_of(USER),
            &[],
            &[],
            &NetOpts {
                off: true,
                ..NetOpts::default()
            },
        );
        let on = isolation::install_actions_with(&account_of(USER), &[], &[], &NetOpts::default());
        let units = |acts: &[Action]| {
            acts.iter()
                .filter(|a| matches!(a, Action::Write { .. }))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(units(&off), units(&on), "a unit would encode the choice");
        let mut files = current_server(USER, false);
        *the("atlas-crew-spawn.socket", &mut files) = "old".into();
        let acts = refresh_actions(&parse(&report(USER, &files)).unwrap());
        for a in &acts {
            if let Action::Run(sh) = a {
                assert!(
                    !sh.contains("--net-setup") && !sh.contains("--net-off"),
                    "{sh}"
                );
            }
        }
    }

    // A server installed under the old name keeps its crew user: the sockets name it, and a stale file is judged against
    // that user's text.
    #[test]
    fn a_server_that_kept_the_old_user_is_compared_with_that_users_text() {
        let found = parse(&report("atlas-bot", &current_server(LEGACY_USER, false))).unwrap();
        assert!(refresh_actions(&found).is_empty());
        let wrong = parse(&report("atlas-bot", &current_server(USER, false))).unwrap();
        assert_eq!(
            written(&refresh_actions(&wrong)),
            ["atlas-crew-spawn.socket", "atlas-crew-provision.socket"]
        );
    }

    // `status`: a helper's unit is stale when either of its two files differs or is missing, and the other helpers keep their own
    // state.
    #[test]
    fn status_names_the_helper_whose_unit_differs_and_only_that_one() {
        let mut files = current_server(USER, false);
        *the("atlas-crew-spawn.service", &mut files) = "old".into();
        let found = parse(&report(USER, &files)).unwrap();
        assert_eq!(state(Some(&found), SPAWN_UNIT), UnitState::Stale);
        assert_eq!(state(Some(&found), PROVISION_UNIT), UnitState::Current);
        assert!(any_stale(Some(&found)));
        // A file that is gone is as stale as one that differs.
        let missing: Vec<_> = files
            .iter()
            .filter(|(p, _)| !p.ends_with("atlas-crew-provision.socket"))
            .cloned()
            .collect();
        let found = parse(&report(USER, &missing)).unwrap();
        assert_eq!(state(Some(&found), PROVISION_UNIT), UnitState::Stale);
        // Never asked: nothing is said.
        assert_eq!(state(None, SPAWN_UNIT), UnitState::Unknown);
    }

    #[test]
    fn the_report_is_read_from_sha256sum_lines_and_the_probe_asks_for_every_file() {
        let h = "a".repeat(64);
        let found = parse(&format!(
            "user atlas-crew\n{h}  /etc/systemd/system/atlas-crew-spawn.service\nnot a hash line\n{h} *{}\n",
            "/etc/systemd/system/atlas-crew-spawn.socket"
        ))
        .unwrap();
        assert_eq!(found.hashes.len(), 2, "{found:?}");
        assert!(
            found
                .hashes
                .contains_key("/etc/systemd/system/atlas-crew-spawn.socket")
        );
        let sh = probe_script();
        for (path, _) in current_server(USER, true) {
            assert!(sh.contains(&path), "{path}");
        }
        assert!(parse("no user line\n").is_none());
    }
}
