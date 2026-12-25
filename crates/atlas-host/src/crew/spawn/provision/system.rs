//! The real host: users, subordinate ids and the egress state, as root.

use super::*;

// ---- the real host ----------------------------------------------------------------------------

/// The machine: `useradd`, `userdel`, `chown`, `nft`. Root only.
pub struct System {
    pub cfg: PlanCfg,
    /// Where `useradd` and friends are looked up (root's `PATH` is not trusted).
    pub sbin: Vec<String>,
    /// [`EGRESS_STATE_FILE`]; a test keeps its own.
    pub state: PathBuf,
    /// [`EGRESS_FILE`], the rules the boot-time unit replays.
    pub rules: PathBuf,
    /// `/etc/passwd`: the crewmate users that exist, which the rules are built from.
    pub passwd: PathBuf,
    /// `/etc/resolv.conf`: where the machine's DNS resolvers are read from.
    pub resolv: PathBuf,
    /// Where the names of `deny_hosts` get their addresses.
    pub resolver: Box<dyn Resolver>,
    /// [`super::super::netns::NET_STATE_FILE`]; a test keeps its own.
    pub net_state: PathBuf,
    /// [`super::super::netns::NET_RULES_FILE`], the rules `atlas-crew-net.service` replays.
    pub net_rules: PathBuf,
    /// systemd-resolved's own list of servers, read when `/etc/resolv.conf` names only a loopback stub.
    pub resolved: PathBuf,
    /// `/etc/subuid` and `/etc/subgid`, read to keep a crewmate's range from overlapping anyone's.
    pub subuid: PathBuf,
    pub subgid: PathBuf,
    /// The ranges are written through `usermod`; a test turns that off.
    pub subids_enabled: bool,
    /// `/etc/group`, `/etc/nsswitch.conf`, `/etc/sssd/sssd.conf` and `/etc/samba/smb.conf`: what a block of subuids is checked
    /// against (the files' own accounts, a directory service named in NSS, the id ranges SSSD and winbind map into).
    pub group: PathBuf,
    pub nsswitch: PathBuf,
    pub sssd_conf: PathBuf,
    pub smb_conf: PathBuf,
    /// `extrausers`' passwd and group files (libnss-extrausers), whose accounts `nsswitch.conf` may add to the local ones.
    pub extrausers: PathBuf,
    /// The directories of systemd userdb's JSON records ([`super::super::layout::USERDB_DIRS`]): a record can carry any uid or gid.
    pub userdb: Vec<PathBuf>,
    /// The network namespaces this service holds.
    pub nets: netns::Namespaces,
}

impl System {
    pub fn new(cfg: PlanCfg) -> Self {
        Self {
            cfg,
            sbin: vec![
                "/usr/sbin".into(),
                "/sbin".into(),
                "/usr/bin".into(),
                "/bin".into(),
            ],
            state: PathBuf::from(EGRESS_STATE_FILE),
            rules: PathBuf::from(EGRESS_FILE),
            passwd: PathBuf::from("/etc/passwd"),
            resolv: PathBuf::from("/etc/resolv.conf"),
            resolver: Box::new(egress::SystemResolver),
            net_state: PathBuf::from(netns::NET_STATE_FILE),
            net_rules: PathBuf::from(netns::NET_RULES_FILE),
            resolved: PathBuf::from("/run/systemd/resolve/resolv.conf"),
            subuid: PathBuf::from("/etc/subuid"),
            subgid: PathBuf::from("/etc/subgid"),
            subids_enabled: true,
            group: PathBuf::from("/etc/group"),
            nsswitch: PathBuf::from("/etc/nsswitch.conf"),
            sssd_conf: PathBuf::from("/etc/sssd/sssd.conf"),
            smb_conf: PathBuf::from("/etc/samba/smb.conf"),
            extrausers: PathBuf::from("/var/lib/extrausers"),
            userdb: super::super::layout::USERDB_DIRS
                .iter()
                .map(PathBuf::from)
                .collect(),
            nets: Default::default(),
        }
    }

    fn bin(&self, name: &str) -> io::Result<String> {
        self.sbin
            .iter()
            .map(|d| format!("{d}/{name}"))
            .find(|p| Path::new(p).is_file())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{name} not found")))
    }
}

/// What the service remembers of one crewmate's egress.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Entry {
    pub spec: Spec,
    pub applied: Applied,
}

/// [`EGRESS_STATE_FILE`]: the egress of every crewmate that has a policy of its own. A crewmate that is not in it has
/// [`Policy::default`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    pub users: std::collections::BTreeMap<String, Entry>,
}

impl State {
    const VERSION: u32 = 1;

    /// The file at `path`: no file is an empty state; a file that cannot be used is an error, never an empty state
    /// (an unreadable record must not quietly lift every owner's rules the next time the table is written).
    pub fn load(path: &Path) -> io::Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let state: Self = serde_json::from_str(&text).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: {e} (remove the file to start from the defaults)",
                    path.display()
                ),
            )
        })?;
        if state.version != Self::VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: version {} is not one this service reads",
                    path.display(),
                    state.version
                ),
            ));
        }
        Ok(state)
    }

    pub(super) fn save(&self, path: &Path) -> io::Result<()> {
        let mut data = serde_json::to_vec_pretty(&Self {
            version: Self::VERSION,
            users: self.users.clone(),
        })
        .map_err(io::Error::other)?;
        data.push(b'\n');
        atlas_core::fs::write_atomic(path, &data, atlas_core::fs::Mode::OwnerOnly)
    }

    /// The chain of each of `users`, in the order given.
    pub fn policies(&self, users: &[String], dns: &[String]) -> Vec<(String, Policy)> {
        users
            .iter()
            .map(|u| {
                let mut p = self
                    .users
                    .get(u)
                    .map_or_else(Policy::default, |e| Policy::of(&e.applied));
                p.dns = dns.to_vec();
                (u.clone(), p)
            })
            .collect()
    }
}

/// uid and gid of `name`, a crewmate user or the crew user.
fn ids_of(name: &str) -> io::Result<super::super::exec::Ids> {
    super::super::exec::lookup(name)
}

impl Host for System {
    fn user_exists(&self, user: &str) -> bool {
        ids_of(user).is_ok()
    }

    fn run(&self, argv: &[&str]) -> io::Result<()> {
        let bin = self.bin(argv[0])?;
        retry_locked(LOCK_TRIES, std::thread::sleep, || {
            let st = std::process::Command::new(&bin)
                .args(&argv[1..])
                .env_clear()
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|e| format!("{}: {e}", argv[0]))?;
            if st.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&st.stderr).trim().to_owned())
            }
        })
        .map_err(|why| io::Error::other(format!("{} failed: {why}", argv[0])))
    }

    fn dir(&self, path: &Path, mode: u32, owner: &Who, crewmate: &str) -> io::Result<()> {
        ensure(path, Kind::Dir, mode, &self.owner_ids(owner, crewmate)?)
    }

    fn file(&self, path: &Path, mode: u32, owner: &Who, crewmate: &str) -> io::Result<()> {
        ensure(path, Kind::File, mode, &self.owner_ids(owner, crewmate)?)
    }

    fn subids(&self, user: &str) -> io::Result<()> {
        self.give_subids(user)
    }

    fn kill_user(&self, user: &str) -> io::Result<()> {
        // Its containers' processes run as ids of its subuid range, not as the crewmate: they go too, or they outlive the
        // account and the next crewmate to own those ids inherits them.
        if let Some((start, count)) = netns::NetState::load(&self.net_state)?.subids_of(user) {
            super::super::server::kill_uid_range(start, count)?;
        }
        super::super::server::kill_uid(ids_of(user)?.uid).map(|_| ())
    }

    fn remove_tree(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_dir_all(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    fn egress(&self) -> io::Result<()> {
        let users = self.users()?;
        let mut state = State::load(&self.state)?;
        // A crewmate that is gone takes its record with it, so a new user that gets the name does not inherit it.
        let before = state.users.len();
        state.users.retain(|u, _| users.contains(u));
        if state.users.len() != before {
            state.save(&self.state)?;
        }
        let dns: Vec<String> = self.resolvers().iter().map(|ip| ip.to_string()).collect();
        self.install(&egress_ruleset(&state.policies(&users, &dns)))?;
        self.apply_net(&state, &users)
    }

    fn set_egress(&self, user: &str, spec: &Spec) -> io::Result<Applied> {
        slug_of(user).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        spec.check()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        if !self.users()?.iter().any(|u| u == user) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{user} does not exist"),
            ));
        }
        let mut state = State::load(&self.state)?;
        let applied = egress::resolve_with(
            spec,
            self.resolver.as_ref(),
            state.users.get(user).map(|e| &e.applied),
            &self.resolvers(),
        );
        state.users.insert(
            user.to_string(),
            Entry {
                spec: spec.clone(),
                applied: applied.clone(),
            },
        );
        state.save(&self.state)?;
        self.egress()?;
        Ok(applied)
    }

    fn net(&self, user: &str) -> io::Result<()> {
        let _lock = netns::NetState::lock(&self.net_state)?;
        slug_of(user).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        let mut net = netns::NetState::load(&self.net_state)?;
        if !net.enabled {
            return Ok(());
        }
        let had = net.slots.contains_key(user);
        net.slot_for(user).map_err(io::Error::other)?;
        if !had {
            net.save(&self.net_state)?;
        }
        Ok(())
    }

    fn net_remove(&self, user: &str) -> io::Result<()> {
        let _lock = netns::NetState::lock(&self.net_state)?;
        let mut net = netns::NetState::load(&self.net_state)?;
        let addr = net.addr_of(user);
        self.nets.remove(user, addr.as_ref())?;
        if net.slots.remove(user).is_some() {
            net.save(&self.net_state)?;
        }
        Ok(())
    }

    fn net_info(&self, user: &str) -> io::Result<Option<NetInfo>> {
        let _lock = netns::NetState::lock(&self.net_state)?;
        slug_of(user).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        let mut net = netns::NetState::load(&self.net_state)?;
        if !net.enabled {
            return Ok(None);
        }
        if !net.slots.contains_key(user) {
            net.slot_for(user).map_err(io::Error::other)?;
            net.save(&self.net_state)?;
        }
        Ok(net.addr_of(user).map(|a| NetInfo {
            enabled: true,
            gateway: Some(a.gateway),
            peer: Some(a.peer),
            prefix: Some(net.prefix.clone()),
        }))
    }

    fn egress_ready(&self) -> io::Result<()> {
        super::super::server::egress_loaded_via(&self.bin("nft")?, &self.net_state)
    }

    fn net_fd(&self, user: &str) -> io::Result<OwnedFd> {
        let net = netns::NetState::load(&self.net_state)?;
        let addr = net.addr_of(user).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "the crewmate has no network address yet",
            )
        })?;
        let res = self.resolvers_split();
        self.nets.ensure(user, &addr, &res)?;
        self.nets.fd(user)
    }
}

impl System {
    /// The crewmate users that exist now, from the passwd database.
    fn users(&self) -> io::Result<Vec<String>> {
        Ok(crewmate_users_in(&std::fs::read_to_string(&self.passwd)?))
    }

    /// The `nameserver` addresses of the machine's resolver configuration.
    fn resolvers(&self) -> Vec<std::net::IpAddr> {
        let text = std::fs::read_to_string(&self.resolv).unwrap_or_default();
        let mut v: Vec<std::net::IpAddr> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix("nameserver"))
            .filter_map(|a| a.trim().split('%').next()?.parse().ok())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Write `rules` where the boot-time unit replays them and load them into the kernel. The new text is written next to
    /// the rules file and checked there (`nft -c`); only a text that passed replaces the file the boot-time unit replays, so
    /// a broken one never does.
    fn install(&self, rules: &str) -> io::Result<()> {
        self.install_to(rules, &self.rules)
    }

    /// [`Self::install`] for the rules file at `target`.
    fn install_to(&self, rules: &str, target: &Path) -> io::Result<()> {
        let mut name = target.as_os_str().to_owned();
        name.push(".new");
        let new = PathBuf::from(name);
        atlas_core::fs::write_atomic(&new, rules.as_bytes(), atlas_core::fs::Mode::Default)?;
        let nft = self.bin("nft")?;
        let run = |file: &Path, check: bool| -> io::Result<()> {
            let mut c = std::process::Command::new(&nft);
            if check {
                c.arg("-c");
            }
            let out = c
                .arg("-f")
                .arg(file)
                .stdin(std::process::Stdio::null())
                .output()?;
            if out.status.success() {
                return Ok(());
            }
            Err(io::Error::other(format!(
                "nft {}-f {}: {}",
                if check { "-c " } else { "" },
                file.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        };
        if let Err(e) = run(&new, true) {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
        std::fs::rename(&new, target)?;
        run(target, false)
    }

    /// The subuid/subgid range rootless containers map, given to `user` only now, when its containers are being started: a
    /// crewmate with none has none. The range comes from the counter above [`netns::SUBID_BASE`] (never given twice) and overlaps
    /// nothing in `/etc/subuid` or `/etc/subgid`; `usermod`'s failure is the caller's, not ignored.
    fn give_subids(&self, user: &str) -> io::Result<()> {
        let _lock = netns::NetState::lock(&self.net_state)?;
        slug_of(user).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        let mut net = netns::NetState::load(&self.net_state)?;
        if !net.enabled {
            return Err(io::Error::other(
                "this server does not run crewmates in network namespaces",
            ));
        }
        let (uids, gids) = (
            std::fs::read_to_string(&self.subuid).unwrap_or_default(),
            std::fs::read_to_string(&self.subgid).unwrap_or_default(),
        );
        let mut taken = netns::subid_ranges_of(&uids, user);
        taken.extend(netns::subid_ranges_of(&gids, user));
        // Proved free from files, not sampled: every local account and group, and the id ranges a directory service maps.
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let extra = |f: &str| read(&self.extrausers.join(f));
        taken.extend(netns::account_ids(
            &format!("{}\n{}", read(&self.passwd), extra("passwd")),
            &format!("{}\n{}", read(&self.group), extra("group")),
        ));
        taken.extend(netns::idmap_ranges(
            &netns::read_sssd(&self.sssd_conf),
            &netns::read_smb(&self.smb_conf),
        ));
        // Accounts a file cannot list: the default base is given only where all of them are local. With a directory service in
        // NSS, NIS accounts behind a `+` line of a compat file, or systemd userdb records, the admin names a base
        // (`atlas crew install --containers --subid-base`) that lies outside their ids.
        if net.subid_base.is_none()
            && !net.subid_ranges.contains_key(user)
            && let Some(why) = netns::unlisted_accounts(
                &read(&self.nsswitch),
                &read(&self.passwd),
                &read(&self.group),
                &self.userdb,
            )
        {
            return Err(io::Error::other(format!(
                "this server takes accounts from {why}, whose ids cannot be proved free of \
                 the default subuid base {:#x}: name a base outside them with `atlas crew install <server> --containers --subid-base <N>` \
                 (a multiple of 65536, below 2^31)",
                netns::SUBID_BASE
            )));
        }
        let had = net.subid_ranges.contains_key(user);
        let (start, count) = net.subids_for(user, &taken).map_err(io::Error::other)?;
        if !had {
            // Recorded before `usermod` runs: a range is never given twice, whatever happens next.
            net.save(&self.net_state)?;
        }
        if !self.subids_enabled {
            return Ok(());
        }
        let range = format!("{start}-{}", start + count - 1);
        let mut args = vec!["usermod"];
        let have_uids = netns::has_subid_range(&uids, user, start, count);
        let have_gids = netns::has_subid_range(&gids, user, start, count);
        if !have_uids {
            args.extend(["--add-subuids", &range]);
        }
        if !have_gids {
            args.extend(["--add-subgids", &range]);
        }
        if have_uids && have_gids {
            return Ok(());
        }
        args.push(user);
        self.run(&args)
            .map_err(|e| io::Error::other(format!("usermod {range}: {e}")))
    }

    /// Remove from `/etc/subuid` and `/etc/subgid` every range of a crewmate user that lies outside the block this service hands out
    /// ([`netns::SUBID_BASE`] to 2^31): the slot-based ranges (from 600 000 up) of the build that offered containers. Those
    /// overlap what a person's account can be given, and no code of this build owns them. A person's lines and ranges inside the
    /// block are never touched.
    ///
    /// A line of a user that no longer exists cannot be given to `usermod`: it is cut out of the file, which is rewritten whole (a
    /// temporary file of the same owner and mode, renamed over it). A failure for one line does not stop the others; the failures
    /// come back as one error, so they are logged once.
    pub fn purge_legacy_subids(&self) -> io::Result<()> {
        if !self.subids_enabled {
            return Ok(());
        }
        let users = self.users().unwrap_or_default();
        let base =
            netns::NetState::load(&self.net_state).map_or(netns::SUBID_BASE, |n| n.subid_base());
        let mut failed = vec![];
        for (file, del) in [
            (&self.subuid, "--del-subuids"),
            (&self.subgid, "--del-subgids"),
        ] {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            let (gone, present): (Vec<_>, Vec<_>) = netns::legacy_subid_lines(&text, base)
                .into_iter()
                .partition(|(user, _, _)| !users.iter().any(|u| u == user));
            for (user, start, count) in present {
                let range = format!("{start}-{}", start.saturating_add(count).saturating_sub(1));
                if let Err(e) = self.run(&["usermod", del, &range, &user]) {
                    failed.push(format!("usermod {del} {range} {user}: {e}"));
                }
            }
            if !gone.is_empty()
                && let Err(e) = rewrite_without(file, &text, &gone)
            {
                failed.push(format!("{}: {e}", file.display()));
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(failed.join("; ")))
        }
    }

    /// The machine's resolvers split for a namespace: what a crewmate's `resolv.conf` names on loopback, and where those
    /// lookups really go.
    fn resolvers_split(&self) -> netns::Resolvers {
        let etc = std::fs::read_to_string(&self.resolv).unwrap_or_default();
        let resolved = std::fs::read_to_string(&self.resolved).ok();
        netns::resolvers_of(&etc, resolved.as_deref())
    }

    /// Write and load the namespace mode's table for every crewmate that has an address, and make sure the host's own
    /// firewall lets their traffic through. A server that is not in namespace mode has no such table.
    fn apply_net(&self, state: &State, users: &[String]) -> io::Result<()> {
        let net = netns::NetState::load(&self.net_state)?;
        if !net.enabled {
            return Ok(());
        }
        let res = self.resolvers_split();
        self.nets.set_upstream(res.upstream.clone());
        let dns: Vec<String> = res.upstream.iter().map(|a| a.to_string()).collect();
        let mut rules = vec![];
        for u in users {
            let Some(addr) = net.addr_of(u) else {
                continue;
            };
            let mut policy = state
                .users
                .get(u)
                .map_or_else(Policy::default, |e| Policy::of(&e.applied));
            policy.dns = dns.clone();
            rules.push((u.clone(), policy, addr));
        }
        let prefix = net.prefix().map_err(io::Error::other)?;
        self.install_to(&netns::netns_ruleset(&rules, &prefix), &self.net_rules)?;
        self.docker_user()
    }

    /// Docker's `FORWARD` policy is drop and a drop in any base chain is final, so what our own table lets through is
    /// dropped again unless Docker's documented extension chain, `DOCKER-USER`, accepts it. Our table has already refused
    /// everything it does not allow, at a priority before Docker's. A server without Docker has no such chain.
    fn docker_user(&self) -> io::Result<()> {
        let Ok(ipt) = self.bin("iptables") else {
            return Ok(());
        };
        let run = |args: &[&str]| -> io::Result<std::process::Output> {
            std::process::Command::new(&ipt)
                .args(["-w", "5"])
                .args(args)
                .env_clear()
                .stdin(std::process::Stdio::null())
                .output()
        };
        // The chain is missing: nothing to extend.
        if !run(&["-S", "DOCKER-USER"])?.status.success() {
            return Ok(());
        }
        let iface = format!("{}+", netns::HOST_IF_PREFIX);
        // The mark our forward chains put on what they accept (`netns::marked`): with our table gone nothing carries it and
        // Docker's drop applies.
        for rule in [
            vec![
                "-i",
                &iface,
                "-m",
                "connmark",
                "--mark",
                netns::NET_MARK,
                "-j",
                "ACCEPT",
            ],
            vec![
                "-o",
                &iface,
                "-m",
                "connmark",
                "--mark",
                netns::NET_MARK,
                "-j",
                "ACCEPT",
            ],
        ] {
            let mut check = vec!["-C", "DOCKER-USER"];
            check.extend(&rule);
            if run(&check)?.status.success() {
                continue;
            }
            let mut add = vec!["-I", "DOCKER-USER", "1"];
            add.extend(&rule);
            let out = run(&add)?;
            if !out.status.success() {
                return Err(io::Error::other(format!(
                    "iptables -I DOCKER-USER: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
        }
        Ok(())
    }
}

impl System {
    fn owner_ids(&self, owner: &Who, crewmate: &str) -> io::Result<(u32, u32)> {
        let cm = ids_of(crewmate)?;
        let crew = ids_of(&self.cfg.crew)?;
        Ok(match owner {
            Who::Root => (0, 0),
            Who::Crewmate => (cm.uid, crew.gid),
            Who::CrewmatePrivate => (cm.uid, cm.gid),
            // The crew user owns it; the group stays the crewmate's, so the agent can read it.
            Who::Crew => (crew.uid, cm.gid),
            Who::CrewOwn => (crew.uid, crew.gid),
        })
    }
}

/// `file` (whose text is `text`) without the lines `name:start:count` of `gone`: written whole to a temporary file beside it with
/// the same owner and mode, then renamed over it.
fn rewrite_without(file: &Path, text: &str, gone: &[(String, u32, u32)]) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let meta = std::fs::metadata(file)?;
    let kept: String = text
        .split_inclusive('\n')
        .filter(|l| {
            !gone
                .iter()
                .any(|(n, s, c)| l.trim_end() == format!("{n}:{s}:{c}"))
        })
        .collect();
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".atlas-new");
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        std::fs::write(&tmp, kept.as_bytes())?;
        std::os::unix::fs::chown(&tmp, Some(meta.uid()), Some(meta.gid()))?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(meta.mode() & 0o7777))?;
        std::fs::rename(&tmp, file)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Tries of a `useradd`/`userdel` whose lock on `/etc/passwd` or `/etc/group` is busy (~3 s in all).
const LOCK_TRIES: u32 = 5;

/// Run `attempt` again while it fails because another process holds the shadow-utils lock ("cannot lock
/// /etc/passwd; try again later.": an apt run, another `useradd`), waiting 200 ms, 400 ms, 800 ms, …; any other
/// failure, or the last busy one, is returned as the tool reported it.
fn retry_locked(
    tries: u32,
    mut sleep: impl FnMut(std::time::Duration),
    mut attempt: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let mut wait = std::time::Duration::from_millis(200);
    for n in 1..=tries {
        match attempt() {
            Err(why)
                if n < tries && why.contains("cannot lock") && why.contains("try again later") =>
            {
                sleep(wait);
                wait *= 2;
            }
            r => return r,
        }
    }
    unreachable!("the last try returns")
}

#[cfg(test)]
mod tests;
