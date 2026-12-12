//! The second root service (`atlas crew-spawn --provision`): the one thing that creates and removes
//! a crewmate's Linux user, and keeps the egress rules in step with the users that exist.
//!
//! It is a separate process from the spawn helper on purpose. Starting a process as a crewmate needs
//! five capabilities and a read-only filesystem; creating an account rewrites `/etc/passwd`. Giving
//! the spawn helper that would turn a bug in its (hostile-input-facing) spawn path into "write any
//! system file", so the account work lives here, with a protocol that has two operations and no
//! free-form text: a user of the exact `atlas-cm-<12 hex>` shape, and a flag.
//!
//! A request becomes a [`Step`] list ([`provision_plan`], [`deprovision_plan`]: pure, tested without
//! root), and a [`Host`] runs the steps (the real one calls `useradd`, `userdel`, `chown`, `nft`).

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::egress::{self, Applied, Resolver, Spec};
use super::netns;
use super::peer;
use super::validate::{CM_ROOT, Refused, USER_PREFIX, slug_of};
use super::wire;

/// What hostd may ask the provisioning service for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ProvRequest {
    /// Create the user and its directories (idempotent: running it again changes nothing).
    Provision { user: String },
    /// Remove the user, its processes and its group. `purge` also deletes its directory.
    Deprovision { user: String, purge: bool },
    /// Set what the user may reach (#693): the ports it may use and the hosts it may not. The service resolves the
    /// names now, writes the user's chain and answers with what it applied. Idempotent, and asked again every few
    /// minutes (the addresses of a name change).
    SetEgress { user: String, spec: Spec },
    /// Where `user` sits in namespace mode (its gateway and its own address), for hostd to listen on and to build the
    /// crewmate's environment from. `enabled: false` when the server runs crewmates on the host's loopback.
    NetInfo { user: String },
    /// A descriptor of `user`'s network namespace (made first if this service holds none), for the spawn helper, which
    /// joins it in the child it forks. Answered only to root: the helper is the one process that may join.
    NetnsFd { user: String },
    /// Give `user` the subuid/subgid range its rootless containers map (idempotent). Answered only to root, like `NetnsFd`: the
    /// ranges are a finite counter, and only the containers helper asks, when a daemon is started.
    Subids { user: String },
    /// The version of this service, so `atlas crew status` can say a helper is older than hostd.
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProvResponse {
    Done,
    /// Answer to `SetEgress`: the set the rules were written from.
    Applied(Applied),
    /// Answer to `NetInfo` and `NetnsFd` (the descriptor rides next to this message).
    Net(NetInfo),
    Version {
        version: String,
    },
    Error {
        reason: String,
    },
}

/// Where a crewmate sits when the server runs crewmates in namespaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetInfo {
    pub enabled: bool,
    /// The host's end of the crewmate's veth: where hostd listens for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<std::net::Ipv4Addr>,
    /// The crewmate's own address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<std::net::Ipv4Addr>,
    /// The block every crewmate's address is cut from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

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

// ---- egress -----------------------------------------------------------------------------------

pub use super::layout::{EGRESS_FILE, EGRESS_STATE_FILE, GUARD_PORTS, HOOK_PORT};

/// What one crewmate's processes may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// TCP ports open to the internet (git over ssh and https, package registries, model APIs).
    pub tcp_ports: Vec<u16>,
    /// Extra destinations (`10.1.2.3`, `10.0.5.0/24`) allowed on top, e.g. a private model gateway.
    pub allow: Vec<String>,
    /// Destinations that are refused first of all (the owner's `deny_hosts`, resolved), IPv4 and IPv6 apart, none
    /// inside another (`egress::deny_sets`).
    pub deny4: Vec<String>,
    pub deny6: Vec<String>,
    /// Refuse a connection to TCP 22 at once (`ssh` denied), instead of letting it wait for a timeout.
    pub reject_ssh: bool,
    /// The machine's DNS resolvers: name lookups (port 53) are accepted to these and no other address. Empty: any
    /// address, as before (a machine whose resolvers cannot be read must not lose DNS).
    pub dns: Vec<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            tcp_ports: vec![22, 80, 443],
            allow: vec![],
            deny4: vec![],
            deny6: vec![],
            reject_ssh: false,
            dns: vec![],
        }
    }
}

impl Policy {
    /// The chain of a crewmate whose [`Spec`] came to `applied`.
    pub fn of(applied: &Applied) -> Self {
        let (deny4, deny6) = egress::deny_sets(applied);
        Self {
            tcp_ports: applied.ports.clone(),
            allow: vec![],
            deny4,
            deny6,
            reject_ssh: !applied.ssh,
            dns: vec![],
        }
    }
}

pub(crate) use super::egress::{NEVER, NEVER6};

/// The nftables ruleset: a table that is replaced as a whole (atomic: `nft -f` applies the file or
/// none of it) with one chain per crewmate user, selected by `meta skuid`.
///
/// Per user, in order: anything sent from one of the capture proxies' ports (hostd's, never a crewmate's), the hosts the owner denied and TCP 22 when ssh is denied (refused at once, an established
/// connection included), replies to what it started, DNS (resolvers may be private), the hook port and the capture
/// proxies' ports on loopback, its own `allow` list, a drop for loopback and every private range, then its open
/// ports, then drop. Users the rule names must exist when it loads, so [`System::egress`] builds it from the
/// passwd database, never from a stale list.
pub fn egress_ruleset(users: &[(String, Policy)]) -> String {
    let mut out = String::from(
        "table inet atlas_crew\ndelete table inet atlas_crew\ntable inet atlas_crew {\n",
    );
    for (user, policy) in users {
        let chain = chain_name(user);
        out.push_str(&format!("  chain {chain} {{\n"));
        // hostd holds every one of the capture proxy's ports, and a crewmate has no reason to send from one: a process of
        // its own that bound one (a bind with no listen is invisible to hostd's table) would be a channel to the others,
        // whose chains let a connection to these ports through. `tcp` of an `inet` table is IPv4 and IPv6.
        out.push_str(&format!(
            "    tcp sport {}-{} drop\n",
            GUARD_PORTS.start(),
            GUARD_PORTS.end()
        ));
        out.push_str(&deny_rules(policy));
        out.push_str("    ct state established,related accept\n");
        out.push_str(&dns_rules(policy));
        out.push_str(&format!(
            "    ip daddr 127.0.0.1 tcp dport {HOOK_PORT} accept\n"
        ));
        out.push_str(&format!(
            "    ip daddr 127.0.0.1 tcp dport {}-{} accept\n",
            GUARD_PORTS.start(),
            GUARD_PORTS.end()
        ));
        for dest in &policy.allow {
            let fam = if dest.contains(':') { "ip6" } else { "ip" };
            out.push_str(&format!("    {fam} daddr {dest} accept\n"));
        }
        out.push_str("    ip daddr 127.0.0.0/8 drop\n    ip6 daddr ::1 drop\n");
        out.push_str(&format!("    ip daddr {{ {} }} drop\n", NEVER.join(", ")));
        out.push_str(&format!("    ip6 daddr {{ {} }} drop\n", NEVER6.join(", ")));
        out.push_str(&port_rules(policy));
        out.push_str("    drop\n  }\n");
    }
    out.push_str("  chain output {\n    type filter hook output priority 0; policy accept;\n");
    if !users.is_empty() {
        let map: Vec<String> = users
            .iter()
            .map(|(u, _)| format!("\"{u}\" : jump {}", chain_name(u)))
            .collect();
        out.push_str(&format!("    meta skuid vmap {{ {} }}\n", map.join(", ")));
    }
    out.push_str("  }\n}\n");
    out
}

/// What a chain refuses first: the owner's denied hosts (each family apart) and TCP 22 when ssh is denied.
pub(crate) fn deny_rules(policy: &Policy) -> String {
    let mut out = String::new();
    for (family, set) in [("ip", &policy.deny4), ("ip6", &policy.deny6)] {
        if !set.is_empty() {
            out.push_str(&format!(
                "    {family} daddr {{ {} }} reject\n",
                set.join(", ")
            ));
        }
    }
    if policy.reject_ssh {
        out.push_str("    tcp dport 22 reject with tcp reset\n");
    }
    out
}

/// Name lookups: accepted to the machine's resolvers only (or to any address on a machine whose resolvers cannot be read).
pub(crate) fn dns_rules(policy: &Policy) -> String {
    let mut out = String::new();
    if policy.dns.is_empty() {
        out.push_str("    udp dport 53 accept\n    tcp dport 53 accept\n");
    } else {
        // Name lookups go to the machine's resolvers only: port 53 to any other address (a DNS tunnel, an internal DNS
        // server the private drop below is meant to hide) is not a lookup.
        for (family, v6) in [("ip", false), ("ip6", true)] {
            let set: Vec<&str> = policy
                .dns
                .iter()
                .filter(|a| a.contains(':') == v6)
                .map(String::as_str)
                .collect();
            if !set.is_empty() {
                out.push_str(&format!(
                    "    {family} daddr {{ {} }} meta l4proto {{ udp, tcp }} th dport 53 accept\n",
                    set.join(", ")
                ));
            }
        }
    }
    out
}

/// The TCP ports open to public addresses.
pub(crate) fn port_rules(policy: &Policy) -> String {
    let ports: Vec<String> = policy.tcp_ports.iter().map(u16::to_string).collect();
    if ports.is_empty() {
        return String::new();
    }
    format!("    tcp dport {{ {} }} accept\n", ports.join(", "))
}

fn chain_name(user: &str) -> String {
    format!("cm_{}", user.trim_start_matches(USER_PREFIX))
}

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
    /// [`super::netns::NET_STATE_FILE`]; a test keeps its own.
    pub net_state: PathBuf,
    /// [`super::netns::NET_RULES_FILE`], the rules `atlas-crew-net.service` replays.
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
    /// The directories of systemd userdb's JSON records ([`super::layout::USERDB_DIRS`]): a record can carry any uid or gid.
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
            userdb: super::layout::USERDB_DIRS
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

    fn save(&self, path: &Path) -> io::Result<()> {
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
fn ids_of(name: &str) -> io::Result<super::exec::Ids> {
    super::exec::lookup(name)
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
            super::server::kill_uid_range(start, count)?;
        }
        super::server::kill_uid(ids_of(user)?.uid).map(|_| ())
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
        super::server::egress_loaded_via(&self.bin("nft")?, &self.net_state)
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

/// What an entry of a crewmate's directory must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Dir,
    File,
}

/// Create `path` if it is missing, then [`apply`] owner and mode to it.
fn ensure(path: &Path, kind: Kind, mode: u32, ids: &(u32, u32)) -> io::Result<()> {
    let (parent, name) = split(path)?;
    let parent = open_dir(parent)?;
    // SAFETY: valid fd and NUL-terminated name; 0700/0600 until `apply` sets the real mode.
    let made = unsafe {
        match kind {
            Kind::Dir => libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700),
            Kind::File => {
                let fd = libc::openat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_WRONLY
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600,
                );
                if fd >= 0 {
                    libc::close(fd);
                    0
                } else {
                    -1
                }
            }
        }
    };
    if made != 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
        return Err(io::Error::last_os_error());
    }
    apply_at(&parent, &name, path, kind, mode, ids)
}

/// Give `path` this owner and mode, **without following a link**. The crewmate controls what is in
/// its directory (and, before [`Who::Root`], the directory itself), and this runs as root: a plain
/// `chown(path)` or `chmod(path)` on `memory.md -> /etc/passwd` would change `/etc/passwd`. The entry
/// is opened relative to its parent with `O_NOFOLLOW`, its type is checked on the open fd, and
/// `fchown`/`fchmod` act on that fd, so nothing can be swapped between the check and the change.
fn apply_at(
    parent: &OwnedFd,
    name: &std::ffi::CStr,
    path: &Path,
    kind: Kind,
    mode: u32,
    (uid, gid): &(u32, u32),
) -> io::Result<()> {
    // `O_NONBLOCK`: a FIFO planted here must not hang the (serial) service on open.
    // SAFETY: valid fd and NUL-terminated name.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return Err(if e.raw_os_error() == Some(libc::ELOOP) {
            refuse(path, "is a symbolic link")
        } else {
            e
        });
    }
    // SAFETY: openat returned a fresh fd we own.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: zeroed stat is a valid out-parameter.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: valid fd and out-pointer.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (want, label) = match kind {
        Kind::Dir => (libc::S_IFDIR, "is not a directory"),
        Kind::File => (libc::S_IFREG, "is not a regular file"),
    };
    if st.st_mode & libc::S_IFMT != want {
        return Err(refuse(path, label));
    }
    // A second name for a file is a way to reach something else with the same change.
    if kind == Kind::File && st.st_nlink > 1 {
        return Err(refuse(path, "has more than one hard link"));
    }
    // `chown` first: it clears the setuid and setgid bits that the `chmod` after it sets.
    // SAFETY: valid fd.
    if unsafe { libc::fchown(fd.as_raw_fd(), *uid, *gid) } != 0
        || unsafe { libc::fchmod(fd.as_raw_fd(), mode as libc::mode_t) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn refuse(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} {why}: refusing to change it", path.display()),
    )
}

fn split(path: &Path) -> io::Result<(&Path, std::ffi::CString)> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "not a path of an entry");
    let name = path.file_name().ok_or_else(bad)?;
    let name = std::ffi::CString::new(name.as_encoded_bytes()).map_err(|_| bad())?;
    Ok((path.parent().ok_or_else(bad)?, name))
}

/// A directory by path, never through a link at its last component.
fn open_dir(path: &Path) -> io::Result<OwnedFd> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))?;
    // SAFETY: valid NUL-terminated path.
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: open returned a fresh fd we own.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `atlas-cm-<12 hex>` account names in the text of a passwd file, sorted.
pub fn crewmate_users_in(passwd: &str) -> Vec<String> {
    let mut v: Vec<String> = passwd
        .lines()
        .filter_map(|l| l.split(':').next())
        .filter(|n| slug_of(n).is_ok())
        .map(str::to_string)
        .collect();
    v.sort();
    v
}

// ---- the service ------------------------------------------------------------------------------

/// The provisioning service's loop. Sequential: account changes are rare, and two `useradd`s at once
/// would fight over `/etc/passwd`'s lock anyway.
pub struct Service {
    pub cfg: PlanCfg,
    pub crew_uid: u32,
    host: Box<dyn Host + Send + Sync>,
    serial: Mutex<()>,
}

impl Service {
    pub fn new(cfg: PlanCfg, crew_uid: u32, host: Box<dyn Host + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            crew_uid,
            host,
            serial: Mutex::new(()),
        })
    }

    /// The production service for crew user `crew` (uid `crew_uid`).
    pub fn production(crew: &str, crew_uid: u32) -> Arc<Self> {
        let cfg = PlanCfg {
            crew: crew.to_string(),
            cm_root: CM_ROOT.to_string(),
        };
        let system = System::new(cfg.clone());
        // A state file from the build that offered containers loses that switch (#1003).
        let _ = netns::drop_legacy_containers(&system.net_state);
        // (the lock file of the first build that had one, created world-readable)
        let _ = std::fs::remove_file(system.net_state.with_extension("json.lock"));
        // ... and the subuid ranges it wrote into /etc/subuid and /etc/subgid.
        if let Err(e) = system.purge_legacy_subids() {
            // i18n-ignore: log
            eprintln!("atlas crew-spawn --provision: {e}");
        }
        // The namespaces systemd kept across a restart of this service: agents running in them keep their network.
        system.nets.adopt_recovered();
        Self::new(cfg, crew_uid, Box::new(system))
    }

    pub fn serve(self: &Arc<Self>, listener: UnixListener) -> io::Result<()> {
        for conn in listener.incoming() {
            let conn = conn?;
            let me = self.clone();
            std::thread::spawn(move || {
                if let Err(e) = me.connection(conn) {
                    // i18n-ignore: log
                    eprintln!("atlas crew-spawn --provision: connection ended: {e}");
                }
            });
        }
        Ok(())
    }

    fn connection(&self, conn: UnixStream) -> io::Result<()> {
        let who = atlas_core::sys::peer_cred(&conn)?;
        if !peer::allowed(who, self.crew_uid) {
            return Ok(());
        }
        while let Some(f) = wire::recv::<ProvRequest>(&conn)? {
            let (resp, fd) = self.handle_from(who.uid, f.msg);
            let fds: Vec<_> = fd.iter().map(|f| f.as_raw_fd()).collect();
            wire::send(&conn, &resp, &fds)?;
        }
        Ok(())
    }

    /// One request from the crew user (hostd). What only root may ask is refused.
    pub fn handle(&self, req: ProvRequest) -> ProvResponse {
        self.handle_from(self.crew_uid, req).0
    }

    /// One request from `peer_uid`. A reply may carry a descriptor ([`ProvRequest::NetnsFd`]).
    pub fn handle_from(&self, peer_uid: u32, req: ProvRequest) -> (ProvResponse, Option<OwnedFd>) {
        let _one_at_a_time = self.serial.lock();
        let error = |reason: String| (ProvResponse::Error { reason }, None);
        let (user, plan) = match &req {
            ProvRequest::Version => {
                return (
                    ProvResponse::Version {
                        version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                    None,
                );
            }
            ProvRequest::SetEgress { user, spec } => {
                return match self.host.set_egress(user, spec) {
                    Ok(applied) => (ProvResponse::Applied(applied), None),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::NetInfo { user } => {
                return match self.host.net_info(user) {
                    Ok(info) => (
                        ProvResponse::Net(info.unwrap_or(NetInfo {
                            enabled: false,
                            gateway: None,
                            peer: None,
                            prefix: None,
                        })),
                        None,
                    ),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::NetnsFd { user } => {
                if peer_uid != 0 {
                    return error("only the spawn helper may ask for a namespace".to_string());
                }
                let info = match self.host.net_info(user) {
                    Ok(Some(i)) => i,
                    Ok(None) => {
                        return (
                            ProvResponse::Net(NetInfo {
                                enabled: false,
                                gateway: None,
                                peer: None,
                                prefix: None,
                            }),
                            None,
                        );
                    }
                    Err(e) => return error(e.to_string()),
                };
                // Both tables, before any helper joins the namespace: a crewmate (or its containers) in a namespace nothing judges
                // would reach the other crewmates' namespaces and the services on the host's side of the veth.
                if let Err(e) = self.host.egress_ready() {
                    return error(e.to_string());
                }
                return match self.host.net_fd(user) {
                    Ok(fd) => (ProvResponse::Net(info), Some(fd)),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::Subids { user } => {
                if peer_uid != 0 {
                    return error(
                        "only the containers helper may ask for a subuid range".to_string(),
                    );
                }
                return match self.host.subids(user) {
                    Ok(()) => (ProvResponse::Done, None),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::Provision { user } => (user, provision_plan(&self.cfg, user)),
            ProvRequest::Deprovision { user, purge } => {
                (user, deprovision_plan(&self.cfg, user, *purge))
            }
        };
        let steps = match plan {
            Ok(s) => s,
            Err(r) => return error(r.to_string()),
        };
        match execute(self.host.as_ref(), &self.cfg, user, &steps) {
            Ok(()) => (ProvResponse::Done, None),
            Err(e) => error(e.to_string()),
        }
    }
}

/// hostd's side: ask the provisioning service. One connection per call.
#[derive(Debug, Clone)]
pub struct ProvClient {
    path: PathBuf,
}

impl ProvClient {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn request(&self, req: &ProvRequest) -> io::Result<ProvResponse> {
        let conn = UnixStream::connect(&self.path)?;
        // `useradd` and `nft` are quick; a minute is a hung service.
        let t = Some(std::time::Duration::from_secs(60));
        conn.set_read_timeout(t)?;
        wire::send(&conn, req, &[])?;
        match wire::recv::<ProvResponse>(&conn)? {
            Some(f) => match f.msg {
                ProvResponse::Error { reason } => Err(io::Error::other(reason)),
                ok => Ok(ok),
            },
            None => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the provisioning service closed the connection (is this user allowed to use it?)",
            )),
        }
    }

    fn call(&self, req: &ProvRequest) -> io::Result<()> {
        self.request(req).map(|_| ())
    }

    pub fn provision(&self, user: &str) -> io::Result<()> {
        self.call(&ProvRequest::Provision {
            user: user.to_string(),
        })
    }

    pub fn deprovision(&self, user: &str, purge: bool) -> io::Result<()> {
        self.call(&ProvRequest::Deprovision {
            user: user.to_string(),
            purge,
        })
    }

    /// Set what `user` may reach and learn what came of it. Blocking: the service resolves names.
    pub fn set_egress(&self, user: &str, spec: &Spec) -> io::Result<Applied> {
        match self.request(&ProvRequest::SetEgress {
            user: user.to_string(),
            spec: spec.clone(),
        })? {
            ProvResponse::Applied(a) => Ok(a),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to an egress request"
            ))),
        }
    }

    /// The version of the running service (an older one answers with an error: it does not know the question).
    pub fn version(&self) -> io::Result<String> {
        match self.request(&ProvRequest::Version)? {
            ProvResponse::Version { version } => Ok(version),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a version request"
            ))),
        }
    }

    /// Where `user` sits in namespace mode; `enabled: false` when the server is not in it. An older service does not know
    /// the question and answers with an error (or hangs up): that is "not in namespace mode" for hostd.
    pub fn net_info(&self, user: &str) -> io::Result<NetInfo> {
        match self.request(&ProvRequest::NetInfo {
            user: user.to_string(),
        })? {
            ProvResponse::Net(info) => Ok(info),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a network request"
            ))),
        }
    }

    /// The containers helper's call: give `user` its subuid/subgid range.
    pub fn subids(&self, user: &str) -> io::Result<()> {
        match self.request(&ProvRequest::Subids {
            user: user.to_string(),
        })? {
            ProvResponse::Done => Ok(()),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a subuid request"
            ))),
        }
    }

    /// The spawn helper's call: the namespace of `user`, `None` when the server is not in namespace mode.
    pub fn netns_fd(&self, user: &str) -> io::Result<Option<OwnedFd>> {
        let conn = UnixStream::connect(&self.path)?;
        conn.set_read_timeout(Some(std::time::Duration::from_secs(60)))?;
        wire::send(
            &conn,
            &ProvRequest::NetnsFd {
                user: user.to_string(),
            },
            &[],
        )?;
        let Some(frame) = wire::recv::<ProvResponse>(&conn)? else {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the provisioning service closed the connection (is it older than the spawn helper?)",
            ));
        };
        match frame.msg {
            ProvResponse::Net(info) if !info.enabled => Ok(None),
            ProvResponse::Net(_) => frame.fds.into_iter().next().map(Some).ok_or_else(|| {
                io::Error::other("the provisioning service sent no namespace descriptor")
            }),
            ProvResponse::Error { reason } => Err(io::Error::other(reason)),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a namespace request"
            ))),
        }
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
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const USER: &str = "atlas-cm-3f2a9c1e5b7d";

    // CI (Rust Linux, root tests, 2026-11-17): `userdel` failed with "cannot lock /etc/passwd; try again later."
    // while another test held the lock. Another process holding it (an apt run, a second useradd) is ordinary
    // on a real server too, and shadow-utils itself says to try again: a busy lock is retried, anything else is not.
    #[test]
    fn a_busy_passwd_lock_is_retried_and_any_other_failure_is_not() {
        let busy = "userdel: cannot lock /etc/passwd; try again later.";
        let mut tries = 0;
        let r = retry_locked(
            5,
            |_| {},
            || {
                tries += 1;
                if tries < 3 {
                    Err(busy.to_owned())
                } else {
                    Ok(())
                }
            },
        );
        assert!(r.is_ok() && tries == 3, "{r:?} after {tries}");

        let mut tries = 0;
        let r = retry_locked(
            5,
            |_| {},
            || {
                tries += 1;
                Err("userdel: user 'x' does not exist".to_owned())
            },
        );
        assert_eq!(
            (r.unwrap_err(), tries),
            ("userdel: user 'x' does not exist".to_owned(), 1)
        );

        // Bounded: a lock that never frees fails with the tool's own message after the last try.
        let mut tries = 0;
        let mut waited = std::time::Duration::ZERO;
        let r = retry_locked(
            5,
            |d| waited += d,
            || {
                tries += 1;
                Err("useradd: cannot lock /etc/group; try again later.".to_owned())
            },
        );
        assert_eq!(tries, 5);
        assert!(r.unwrap_err().contains("cannot lock /etc/group"));
        assert!(
            waited >= std::time::Duration::from_secs(1)
                && waited <= std::time::Duration::from_secs(10),
            "{waited:?}"
        );
    }

    fn cfg() -> PlanCfg {
        PlanCfg {
            crew: "atlas-crew".into(),
            cm_root: "/var/lib/atlas-cm".into(),
        }
    }

    // Records what a plan would do; `exists` says which users are already there.
    #[derive(Default)]
    struct Rec {
        log: Mutex<Vec<String>>,
        exists: bool,
        fail_on: Option<&'static str>,
    }
    impl Host for Rec {
        fn user_exists(&self, _: &str) -> bool {
            self.exists
        }
        fn run(&self, argv: &[&str]) -> io::Result<()> {
            self.log.lock().push(argv.join(" "));
            if self.fail_on == Some(argv[0]) {
                return Err(io::Error::other("boom"));
            }
            Ok(())
        }
        fn dir(&self, p: &Path, m: u32, o: &Who, _: &str) -> io::Result<()> {
            self.log
                .lock()
                .push(format!("dir {} {m:o} {o:?}", p.display()));
            Ok(())
        }
        fn file(&self, p: &Path, m: u32, o: &Who, _: &str) -> io::Result<()> {
            self.log
                .lock()
                .push(format!("file {} {m:o} {o:?}", p.display()));
            Ok(())
        }
        fn kill_user(&self, u: &str) -> io::Result<()> {
            self.log.lock().push(format!("kill {u}"));
            Ok(())
        }
        fn remove_tree(&self, p: &Path) -> io::Result<()> {
            self.log.lock().push(format!("rm {}", p.display()));
            Ok(())
        }
        fn egress(&self) -> io::Result<()> {
            self.log.lock().push("egress".into());
            Ok(())
        }
        fn net(&self, user: &str) -> io::Result<()> {
            self.log.lock().push(format!("net {user}"));
            Ok(())
        }
        fn net_remove(&self, user: &str) -> io::Result<()> {
            self.log.lock().push(format!("net_remove {user}"));
            Ok(())
        }
        fn set_egress(&self, user: &str, spec: &Spec) -> io::Result<Applied> {
            self.log.lock().push(format!("set_egress {user}"));
            Ok(egress::resolve(
                spec,
                &egress::tests::FakeResolver::default(),
                None,
            ))
        }
    }

    fn run_plan(rec: &Rec, steps: &[Step]) -> io::Result<()> {
        execute(rec, &cfg(), USER, steps)
    }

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

    // Service level: a request is validated, planned and executed, and the answer is Done or a reason.
    #[test]
    fn the_service_answers_done_or_a_reason_and_refuses_bad_users_without_running_anything() {
        let svc = Service::new(cfg(), 990, Box::new(Rec::default()));
        assert_eq!(
            svc.handle(ProvRequest::Provision { user: USER.into() }),
            ProvResponse::Done
        );
        match svc.handle(ProvRequest::Deprovision {
            user: "root".into(),
            purge: true,
        }) {
            ProvResponse::Error { reason } => {
                assert!(reason.contains("not a provisioned"), "{reason}")
            }
            other => panic!("{other:?}"),
        }
    }

    // ---- egress ---------------------------------------------------------------------------

    fn pol() -> Policy {
        Policy::default()
    }

    #[test]
    fn the_ruleset_replaces_its_own_table_and_gives_each_user_its_own_chain() {
        let r = egress_ruleset(&[
            ("atlas-cm-aaaaaaaaaaaa".into(), pol()),
            ("atlas-cm-bbbbbbbbbbbb".into(), pol()),
        ]);
        // Replace-whole idiom: create (no error if missing), delete, define.
        assert!(r.starts_with(
            "table inet atlas_crew\ndelete table inet atlas_crew\ntable inet atlas_crew {\n"
        ));
        assert!(r.contains("chain cm_aaaaaaaaaaaa {"));
        assert!(r.contains("chain cm_bbbbbbbbbbbb {"));
        assert!(r.contains("\"atlas-cm-aaaaaaaaaaaa\" : jump cm_aaaaaaaaaaaa"));
        assert!(r.contains("\"atlas-cm-bbbbbbbbbbbb\" : jump cm_bbbbbbbbbbbb"));
        assert!(r.contains("type filter hook output priority 0; policy accept;"));
    }

    // The order is the policy: an `accept` after a `drop` never fires.
    #[test]
    fn within_a_chain_replies_dns_and_the_hook_port_come_before_the_private_range_drops() {
        let r = egress_ruleset(&[("atlas-cm-aaaaaaaaaaaa".into(), pol())]);
        let at = |needle: &str| {
            r.find(needle)
                .unwrap_or_else(|| panic!("missing {needle}\n{r}"))
        };
        let established = at("ct state established,related accept");
        let dns = at("udp dport 53 accept");
        let hook = at(&format!("ip daddr 127.0.0.1 tcp dport {HOOK_PORT} accept"));
        let loopback_drop = at("ip daddr 127.0.0.0/8 drop");
        let private_drop = at("10.0.0.0/8");
        let ports = at("tcp dport { 22, 80, 443 } accept");
        let last_drop = r.rfind("    drop\n").unwrap();
        assert!(established < dns && dns < hook && hook < loopback_drop);
        assert!(loopback_drop < private_drop && private_drop < ports && ports < last_drop);
        // The cloud metadata service and the private ranges are named.
        for must in [
            "169.254.0.0/16",
            "192.168.0.0/16",
            "172.16.0.0/12",
            "100.64.0.0/10",
            "fc00::/7",
            // NAT64 carries any IPv4 address, private ones included.
            "64:ff9b::/96",
            "64:ff9b:1::/48",
        ] {
            assert!(r.contains(must), "{must}");
        }
    }

    #[test]
    fn a_users_extra_allowed_destinations_come_before_the_drops_and_use_the_right_family() {
        let r = egress_ruleset(&[(
            "atlas-cm-aaaaaaaaaaaa".into(),
            Policy {
                tcp_ports: vec![443],
                allow: vec!["10.1.2.3".into(), "10.9.0.0/24".into(), "fd00::5".into()],
                ..Policy::default()
            },
        )]);
        let allow = r.find("ip daddr 10.1.2.3 accept").unwrap();
        assert!(r.contains("ip daddr 10.9.0.0/24 accept"));
        assert!(r.contains("ip6 daddr fd00::5 accept"));
        assert!(allow < r.find("ip daddr { 10.0.0.0/8").unwrap());
        assert!(r.contains("tcp dport { 443 } accept"));
    }

    #[test]
    fn no_users_means_a_table_with_an_output_chain_and_no_verdict_map() {
        let r = egress_ruleset(&[]);
        assert!(r.contains("chain output"));
        assert!(!r.contains("vmap"), "nothing to select: {r}");
        assert!(!r.contains("chain cm_"));
    }

    #[test]
    fn users_come_from_the_passwd_text_and_only_crewmate_shaped_names_count() {
        let passwd = "root:x:0:0::/root:/bin/bash\n\
atlas-crew:x:990:990::/var/lib/atlas-crew:/bin/bash\n\
atlas-cm-bbbbbbbbbbbb:x:992:992::/var/lib/atlas-cm/bbbbbbbbbbbb/home:/usr/sbin/nologin\n\
atlas-cm-aaaaaaaaaaaa:x:991:991::/var/lib/atlas-cm/aaaaaaaaaaaa/home:/usr/sbin/nologin\n\
atlas-cm-tooshort:x:993:993::/x:/bin/false\n\
atlas-cm-AAAAAAAAAAAA:x:994:994::/x:/bin/false\n";
        assert_eq!(
            crewmate_users_in(passwd),
            ["atlas-cm-aaaaaaaaaaaa", "atlas-cm-bbbbbbbbbbbb"]
        );
    }

    // ---- per-crewmate egress (#693) ---------------------------------------------------------------

    use super::egress::tests::FakeResolver;

    const A: &str = "atlas-cm-aaaaaaaaaaaa";
    const B: &str = "atlas-cm-bbbbbbbbbbbb";

    fn spec(ssh: bool, hosts: &[&str], ports: &[u16]) -> Spec {
        Spec {
            ssh,
            deny_hosts: hosts.iter().map(|s| s.to_string()).collect(),
            allow_ports: ports.to_vec(),
        }
    }

    /// The policy of `spec` once its names resolve through `r`.
    fn policy_of(spec: &Spec, r: &FakeResolver) -> Policy {
        Policy::of(&egress::resolve(spec, r, None))
    }

    /// The text of one user's chain.
    fn chain(rules: &str, user: &str) -> String {
        let name = chain_name(user);
        let start = rules
            .find(&format!("  chain {name} {{"))
            .unwrap_or_else(|| panic!("no chain {name}\n{rules}"));
        let end = rules[start..].find("\n  }\n").unwrap();
        rules[start..start + end].to_string()
    }

    #[test]
    fn ssh_denied_refuses_port_22_at_once_and_does_not_open_it() {
        let p = policy_of(&spec(false, &[], &[]), &FakeResolver::default());
        let r = egress_ruleset(&[(A.into(), p)]);
        let c = chain(&r, A);
        assert!(c.contains("tcp dport 22 reject with tcp reset"), "{c}");
        assert!(
            c.contains("tcp dport { 80, 443 } accept"),
            "22 is not an open port: {c}"
        );
        // Refused first: before anything accepts, so an established connection to port 22 ends too.
        assert!(
            c.find("tcp dport 22 reject").unwrap() < c.find("ct state established").unwrap(),
            "{c}"
        );
    }

    #[test]
    fn ssh_allowed_is_what_every_crewmate_had_before() {
        let p = policy_of(&spec(true, &[], &[]), &FakeResolver::default());
        assert_eq!(p.tcp_ports, Policy::default().tcp_ports);
        let c = chain(&egress_ruleset(&[(A.into(), p)]), A);
        assert!(c.contains("tcp dport { 22, 80, 443 } accept"), "{c}");
        assert!(!c.contains("reject"), "{c}");
    }

    #[test]
    fn extra_ports_are_opened_to_public_addresses_only_after_the_private_drops() {
        let p = policy_of(&spec(true, &[], &[8443, 3000]), &FakeResolver::default());
        let c = chain(&egress_ruleset(&[(A.into(), p)]), A);
        assert!(
            c.contains("tcp dport { 22, 80, 443, 3000, 8443 } accept"),
            "{c}"
        );
        assert!(
            c.find("10.0.0.0/8").unwrap() < c.find("tcp dport { 22").unwrap(),
            "{c}"
        );
    }

    #[test]
    fn denied_hosts_are_refused_by_every_address_their_names_resolve_to_before_anything_is_accepted()
     {
        let r = FakeResolver::with(&[(
            "prod.example.com",
            &["203.0.113.7", "203.0.113.9", "2001:db8::7"],
        )]);
        let p = policy_of(
            &spec(true, &["prod.example.com", "198.51.100.0/24"], &[]),
            &r,
        );
        let c = chain(&egress_ruleset(&[(A.into(), p)]), A);
        assert!(
            c.contains("ip daddr { 198.51.100.0/24, 203.0.113.7, 203.0.113.9 } reject"),
            "{c}"
        );
        assert!(c.contains("ip6 daddr { 2001:db8::7 } reject"), "{c}");
        let deny = c.find("203.0.113.7").unwrap();
        for later in [
            "ct state established",
            "udp dport 53 accept",
            "ip daddr 127.0.0.1 tcp dport",
            "tcp dport { 22",
        ] {
            assert!(
                deny < c.find(later).unwrap(),
                "{later} comes after the denied hosts: {c}"
            );
        }
    }

    // One crewmate's rules never reach another's chain: the policy is per user.
    #[test]
    fn each_users_chain_holds_only_its_own_policy() {
        let r = FakeResolver::with(&[("prod.example.com", &["203.0.113.7"])]);
        let strict = policy_of(&spec(false, &["prod.example.com"], &[9000]), &r);
        let rules = egress_ruleset(&[(A.into(), strict), (B.into(), Policy::default())]);
        let (a, b) = (chain(&rules, A), chain(&rules, B));
        assert!(
            a.contains("203.0.113.7") && a.contains("tcp dport 22 reject") && a.contains("9000"),
            "{a}"
        );
        assert!(
            !b.contains("203.0.113.7") && !b.contains("reject") && !b.contains("9000"),
            "{b}"
        );
        assert!(b.contains("tcp dport { 22, 80, 443 } accept"), "{b}");
    }

    // The capture proxy of a crewmate's own captures is on loopback; the chain drops loopback, so it has an exception, for
    // the proxy's ports and nothing else, before the drop.
    #[test]
    fn every_chain_lets_a_capture_browser_reach_the_proxy_ports_and_no_other_loopback_port() {
        let rules = egress_ruleset(&[(A.into(), Policy::default()), (B.into(), Policy::default())]);
        for user in [A, B] {
            let c = chain(&rules, user);
            let guard = format!(
                "ip daddr 127.0.0.1 tcp dport {}-{} accept",
                GUARD_PORTS.start(),
                GUARD_PORTS.end()
            );
            assert!(c.contains(&guard), "{c}");
            assert!(
                c.find(&guard).unwrap() < c.find("ip daddr 127.0.0.0/8 drop").unwrap(),
                "{c}"
            );
            assert_eq!(
                c.matches("ip daddr 127.0.0.1 tcp dport").count(),
                2,
                "the hook port and the proxy ports: {c}"
            );
        }
    }

    // Before: a crewmate that bound a proxy port without listening (invisible in `/proc/net/tcp`) could send from it, and the
    // other crewmates' chains, which let a connection to these ports through, were the way in. Now the first rule of every
    // chain drops what leaves from them.
    #[test]
    fn every_chain_starts_by_dropping_what_is_sent_from_a_proxy_port() {
        let rules = egress_ruleset(&[(A.into(), Policy::default()), (B.into(), Policy::default())]);
        let drop = format!(
            "tcp sport {}-{} drop",
            GUARD_PORTS.start(),
            GUARD_PORTS.end()
        );
        for user in [A, B] {
            let c = chain(&rules, user);
            assert_eq!(c.matches(&drop).count(), 1, "{c}");
            let first = c
                .lines()
                .find(|l| !l.trim().is_empty() && !l.contains("chain "))
                .unwrap();
            assert_eq!(first.trim(), drop, "it is the first rule: {c}");
        }
    }

    // A deny list is a set nft loads or refuses whole: overlapping elements make `nft -c` fail and no rule is replaced.
    #[test]
    fn a_denied_range_and_an_address_inside_it_make_one_loadable_set() {
        let r = FakeResolver::with(&[("db.example.com", &["203.0.113.5"])]);
        let p = policy_of(&spec(true, &["db.example.com", "203.0.113.0/24"], &[]), &r);
        assert_eq!(p.deny4, ["203.0.113.0/24"]);
    }

    /// A System over temp files: passwd, state, rules, and an `nft` that records what it is asked.
    struct Sandbox {
        _dir: tempfile::TempDir,
        system: System,
        nft_log: PathBuf,
        resolver: Arc<FakeResolver>,
    }

    struct Shared(Arc<FakeResolver>);
    impl Resolver for Shared {
        fn lookup(&self, name: &str) -> io::Result<Vec<std::net::IpAddr>> {
            self.0.lookup(name)
        }
    }

    fn sandbox(users: &[&str]) -> Sandbox {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("sbin");
        std::fs::create_dir_all(&bin).unwrap();
        let nft_log = dir.path().join("nft.log");
        let nft = bin.join("nft");
        std::fs::write(
            &nft,
            format!(
                "#!/bin/sh\necho \"$*\" >> {log}\n[ \"$1\" = -c ] && [ -e {fail} ] && {{ echo 'syntax error' >&2; exit 1; }}\n[ \"$1 $2\" = 'list tables' ] && [ ! -e {missing} ] && {{ echo 'table inet atlas_crew'; echo 'table inet atlas_crew_net'; }}\nexit 0\n",
                log = nft_log.display(),
                fail = dir.path().join("nft-fails").display(),
                missing = dir.path().join("table-missing").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&nft, std::fs::Permissions::from_mode(0o755)).unwrap();
        let passwd = dir.path().join("passwd");
        let text: String = users
            .iter()
            .map(|u| format!("{u}:x:999:999::/x:/usr/sbin/nologin\n"))
            .collect();
        std::fs::write(&passwd, format!("root:x:0:0::/root:/bin/bash\n{text}")).unwrap();
        let resolver = Arc::new(FakeResolver::default());
        let mut system = System::new(cfg());
        system.sbin = vec![bin.to_string_lossy().into_owned()];
        system.state = dir.path().join("egress-state.json");
        system.rules = dir.path().join("egress.nft");
        system.passwd = passwd;
        // What a block of subuids is checked against: nothing of this machine's own.
        system.group = dir.path().join("group");
        system.nsswitch = dir.path().join("nsswitch.conf");
        system.sssd_conf = dir.path().join("sssd.conf");
        system.smb_conf = dir.path().join("smb.conf");
        system.extrausers = dir.path().join("extrausers");
        system.userdb = vec![dir.path().join("userdb-etc"), dir.path().join("userdb-run")];
        system.resolv = dir.path().join("resolv.conf");
        system.net_state = dir.path().join("netns.json");
        system.net_rules = dir.path().join("netns.nft");
        system.resolved = dir.path().join("resolved.conf");
        system.subids_enabled = false;
        system.subuid = dir.path().join("subuid");
        system.subgid = dir.path().join("subgid");
        system.resolver = Box::new(Shared(resolver.clone()));
        Sandbox {
            _dir: dir,
            system,
            nft_log,
            resolver,
        }
    }

    impl Sandbox {
        fn rules(&self) -> String {
            std::fs::read_to_string(&self.system.rules).unwrap()
        }
        fn nft_calls(&self) -> Vec<String> {
            std::fs::read_to_string(&self.nft_log)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    // What the service does for one request: resolves, remembers, writes the file and loads it (checked first).
    #[test]
    fn setting_a_users_egress_resolves_remembers_writes_and_loads_the_rules() {
        let sb = sandbox(&[A, B]);
        sb.resolver.set("prod.example.com", &["203.0.113.7"]);
        let applied = sb
            .system
            .set_egress(A, &spec(false, &["prod.example.com"], &[8080]))
            .unwrap();
        assert!(!applied.ssh);
        assert_eq!(applied.hosts["prod.example.com"], ["203.0.113.7"]);
        assert_eq!(applied.ports, [80, 443, 8080]);
        let rules = sb.rules();
        assert!(
            chain(&rules, A).contains("ip daddr { 203.0.113.7 } reject"),
            "{rules}"
        );
        assert!(chain(&rules, A).contains("tcp dport 22 reject"), "{rules}");
        // B has none of it.
        assert!(!chain(&rules, B).contains("203.0.113.7"), "{rules}");
        let file = sb.system.rules.to_string_lossy().into_owned();
        assert_eq!(
            sb.nft_calls(),
            [format!("-c -f {file}.new"), format!("-f {file}")],
            "the new text checked beside the file, then the file loaded"
        );
        assert!(!sb.system.rules.with_extension("nft.new").exists());
    }

    // The rules of every other user survive the next change: they are rebuilt from the state file, not from what one
    // request carried (which is also what a restart of the service and the next `useradd` do).
    #[test]
    fn another_users_change_and_a_new_user_keep_what_was_set_for_the_first() {
        let sb = sandbox(&[A, B]);
        sb.resolver.set("prod.example.com", &["203.0.113.7"]);
        sb.system
            .set_egress(A, &spec(false, &["prod.example.com"], &[]))
            .unwrap();
        sb.system.set_egress(B, &spec(true, &[], &[9000])).unwrap();
        // A fresh service over the same files (a restart), asked to rewrite the rules the way a provision does.
        let mut again = System::new(cfg());
        again.sbin = sb.system.sbin.clone();
        again.state = sb.system.state.clone();
        again.rules = sb.system.rules.clone();
        again.passwd = sb.system.passwd.clone();
        again.resolv = sb.system.resolv.clone();
        again.egress().unwrap();
        let rules = sb.rules();
        assert!(
            chain(&rules, A).contains("203.0.113.7")
                && chain(&rules, A).contains("tcp dport 22 reject"),
            "{rules}"
        );
        assert!(
            chain(&rules, B).contains("tcp dport { 22, 80, 443, 9000 } accept"),
            "{rules}"
        );
    }

    // A deleted crewmate takes its record with it: the next user that gets the name starts from the defaults.
    #[test]
    fn a_user_that_is_gone_loses_its_record_and_its_chain() {
        let sb = sandbox(&[A]);
        sb.system.set_egress(A, &spec(false, &[], &[])).unwrap();
        std::fs::write(&sb.system.passwd, "root:x:0:0::/root:/bin/bash\n").unwrap();
        sb.system.egress().unwrap();
        assert!(!sb.rules().contains("chain cm_"), "{}", sb.rules());
        assert!(State::load(&sb.system.state).unwrap().users.is_empty());
    }

    // The resolver is down for this refresh: the addresses seen last stay denied.
    #[test]
    fn a_refresh_while_the_resolver_fails_keeps_the_denied_addresses() {
        let sb = sandbox(&[A]);
        sb.resolver.set("prod.example.com", &["203.0.113.7"]);
        let s = spec(true, &["prod.example.com"], &[]);
        sb.system.set_egress(A, &s).unwrap();
        sb.resolver.forget("prod.example.com");
        let again = sb.system.set_egress(A, &s).unwrap();
        assert_eq!(again.hosts["prod.example.com"], ["203.0.113.7"]);
        assert_eq!(again.unresolved, ["prod.example.com"]);
        assert!(chain(&sb.rules(), A).contains("203.0.113.7"));
        // Its address moved: the new one replaces the old.
        sb.resolver.set("prod.example.com", &["203.0.113.8"]);
        sb.system.set_egress(A, &s).unwrap();
        let c = chain(&sb.rules(), A);
        assert!(
            c.contains("203.0.113.8") && !c.contains("203.0.113.7"),
            "{c}"
        );
    }

    #[test]
    fn a_request_that_cannot_be_applied_changes_nothing() {
        let sb = sandbox(&[A]);
        // Not a crewmate user, a user that does not exist, a spec that does not check.
        assert!(sb.system.set_egress("root", &Spec::default()).is_err());
        assert!(
            sb.system
                .set_egress(B, &Spec::default())
                .unwrap_err()
                .to_string()
                .contains("does not exist")
        );
        assert!(sb.system.set_egress(A, &spec(false, &[], &[22])).is_err());
        assert!(
            sb.system
                .set_egress(A, &spec(true, &["https://prod"], &[]))
                .is_err()
        );
        assert!(
            !sb.system.state.exists() && !sb.system.rules.exists() && sb.nft_calls().is_empty()
        );
    }

    // F11: a text nft refuses never replaces the rules file the boot-time unit replays, and the kernel keeps what it had.
    #[test]
    fn a_ruleset_that_fails_the_check_never_replaces_the_good_file() {
        let sb = sandbox(&[A]);
        sb.system.set_egress(A, &spec(true, &[], &[])).unwrap();
        let good = sb.rules();
        std::fs::write(sb._dir.path().join("nft-fails"), "").unwrap();
        let e = sb
            .system
            .set_egress(A, &spec(false, &[], &[9000]))
            .unwrap_err()
            .to_string();
        assert!(e.contains("syntax error"), "{e}");
        assert_eq!(
            sb.rules(),
            good,
            "the file the unit replays is the old, good one"
        );
        assert!(
            !sb.system.rules.with_extension("nft.new").exists(),
            "no temp file is left"
        );
        assert_eq!(
            sb.nft_calls()
                .iter()
                .filter(|c| !c.starts_with("-c"))
                .count(),
            1,
            "only the first set was loaded: {:?}",
            sb.nft_calls()
        );
    }

    // F10: what each crewmate may reach is the owner's business; the state file is root's alone.
    #[test]
    fn the_state_file_is_owner_only() {
        let sb = sandbox(&[A]);
        sb.system
            .set_egress(A, &spec(true, &["203.0.113.0/24"], &[]))
            .unwrap();
        assert_eq!(mode_of(&sb.system.state), 0o600);
    }

    // F9: name lookups go to the machine's own resolvers; port 53 to any other address is not a lookup.
    #[test]
    fn dns_is_accepted_only_to_the_resolvers_the_machine_is_configured_with() {
        let sb = sandbox(&[A]);
        std::fs::write(
            &sb.system.resolv,
            "# c\nnameserver 127.0.0.53\nnameserver 2001:db8::53\nsearch x\n",
        )
        .unwrap();
        sb.system.set_egress(A, &spec(true, &[], &[])).unwrap();
        let c = chain(&sb.rules(), A);
        assert!(
            c.contains("ip daddr { 127.0.0.53 } meta l4proto { udp, tcp } th dport 53 accept"),
            "{c}"
        );
        assert!(
            c.contains("ip6 daddr { 2001:db8::53 } meta l4proto { udp, tcp } th dport 53 accept"),
            "{c}"
        );
        assert!(
            !c.contains("    udp dport 53 accept"),
            "no lookup to any address: {c}"
        );
        assert!(
            c.find("th dport 53").unwrap() < c.find("ip daddr 127.0.0.0/8 drop").unwrap(),
            "{c}"
        );
        // No readable resolver configuration: lookups keep working, as before.
        std::fs::remove_file(&sb.system.resolv).unwrap();
        sb.system.set_egress(A, &spec(true, &[], &[])).unwrap();
        assert!(chain(&sb.rules(), A).contains("udp dport 53 accept"));
    }

    // A state file that cannot be read is an error, never an empty state: rewriting the table from nothing would lift
    // every owner's rules.
    #[test]
    fn an_unreadable_state_file_stops_the_rules_from_being_rewritten() {
        let sb = sandbox(&[A]);
        std::fs::write(&sb.system.state, "{ not json").unwrap();
        let e = sb
            .system
            .set_egress(A, &Spec::default())
            .unwrap_err()
            .to_string();
        assert!(e.contains("remove the file"), "{e}");
        assert!(sb.system.egress().is_err());
        assert!(!sb.system.rules.exists() && sb.nft_calls().is_empty());
        std::fs::write(&sb.system.state, r#"{"version": 9, "users": {}}"#).unwrap();
        assert!(
            sb.system
                .egress()
                .unwrap_err()
                .to_string()
                .contains("version 9")
        );
    }

    // The wire: a request the service answers over its socket, the way hostd asks.
    #[test]
    fn the_service_answers_an_egress_request_with_what_it_applied_and_a_version() {
        let host = super::super::testing::TreeHost::for_egress_test(&[A]);
        host.resolver.set("prod.example.com", &["203.0.113.7"]);
        let svc = Service::new(cfg(), atlas_core::sys::euid(), Box::new(host));
        let ProvResponse::Applied(a) = svc.handle(ProvRequest::SetEgress {
            user: A.into(),
            spec: spec(false, &["prod.example.com"], &[]),
        }) else {
            panic!("no Applied")
        };
        assert_eq!(a.hosts["prod.example.com"], ["203.0.113.7"]);
        assert!(matches!(
            svc.handle(ProvRequest::SetEgress {
                user: "root".into(),
                spec: Spec::default()
            }),
            ProvResponse::Error { .. }
        ));
        assert_eq!(
            svc.handle(ProvRequest::Version),
            ProvResponse::Version {
                version: env!("CARGO_PKG_VERSION").to_string()
            }
        );
    }

    // ---- a crewmate that owns its directory must not steer root's chown/chmod --------------------

    fn my_ids() -> (u32, u32) {
        (atlas_core::sys::euid(), atlas_core::sys::egid())
    }

    fn mode_of(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    // Regression (security review of #448, B1): the provisioning service runs as root with CAP_CHOWN and
    // CAP_FOWNER on every task, and the crewmate owned `<dir>`, so it could `ln -s /etc/passwd memory.md`
    // and have root chown/chmod the target. A link at any entry is refused and its target is untouched.
    #[test]
    fn apply_refuses_a_symlink_planted_at_an_entry_and_leaves_its_target_alone() {
        let t = tempfile::tempdir().unwrap();
        let secret_file = t.path().join("secret");
        std::fs::write(&secret_file, b"x").unwrap();
        std::fs::set_permissions(&secret_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let secret_dir = t.path().join("secretdir");
        std::fs::create_dir(&secret_dir).unwrap();
        std::fs::set_permissions(&secret_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        for (name, kind, target, mode, before) in [
            ("memory.md", Kind::File, &secret_file, 0o660, 0o600),
            ("work", Kind::Dir, &secret_dir, 0o2770, 0o700),
            ("tasks", Kind::Dir, &secret_dir, 0o2770, 0o700),
            ("home", Kind::Dir, &secret_dir, 0o700, 0o700),
            ("crew-runtime", Kind::Dir, &secret_dir, 0o750, 0o700),
        ] {
            let link = t.path().join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            let e = ensure(&link, kind, mode, &my_ids()).unwrap_err();
            assert!(e.to_string().contains("symbolic link"), "{name}: {e}");
            assert_eq!(mode_of(target), before, "{name}: the target's mode changed");
        }
        // A dangling link is no better: creating the file must not write through it.
        let gone = t.path().join("gone");
        let dangling = t.path().join("dangling");
        std::os::unix::fs::symlink(&gone, &dangling).unwrap();
        assert!(ensure(&dangling, Kind::File, 0o660, &my_ids()).is_err());
        assert!(!gone.exists(), "created the link's target");
    }

    // The directory itself may be the link (a crewmate of an install made before `<dir>` was root's).
    #[test]
    fn ensure_refuses_when_the_parent_of_an_entry_is_a_link() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = t.path().join("dir");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(ensure(&link.join("work"), Kind::Dir, 0o2770, &my_ids()).is_err());
        assert!(!real.join("work").exists());
    }

    #[test]
    fn ensure_refuses_the_wrong_type_and_a_hard_linked_file_and_never_blocks_on_a_fifo() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("memory.md");
        std::fs::write(&file, b"x").unwrap();
        let e = ensure(&file, Kind::Dir, 0o700, &my_ids()).unwrap_err();
        assert!(e.to_string().contains("not a directory"), "{e}");
        let dir = t.path().join("work");
        std::fs::create_dir(&dir).unwrap();
        let e = ensure(&dir, Kind::File, 0o660, &my_ids()).unwrap_err();
        assert!(e.to_string().contains("not a regular file"), "{e}");
        let other = t.path().join("other-name");
        std::fs::hard_link(&file, &other).unwrap();
        let e = ensure(&file, Kind::File, 0o660, &my_ids()).unwrap_err();
        assert!(e.to_string().contains("hard link"), "{e}");
        let fifo = t.path().join("fifo");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: valid path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(ensure(&fifo, Kind::File, 0o660, &my_ids()).is_err());
    }

    #[test]
    fn ensure_creates_what_is_missing_with_the_asked_mode_and_repairs_what_is_there() {
        let t = tempfile::tempdir().unwrap();
        let (d, f) = (t.path().join("work"), t.path().join("memory.md"));
        ensure(&d, Kind::Dir, 0o2770, &my_ids()).unwrap();
        ensure(&f, Kind::File, 0o660, &my_ids()).unwrap();
        assert_eq!((mode_of(&d), mode_of(&f)), (0o2770, 0o660));
        std::fs::write(&f, b"kept").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        ensure(&f, Kind::File, 0o660, &my_ids()).unwrap();
        assert_eq!(mode_of(&f), 0o660);
        assert_eq!(
            std::fs::read(&f).unwrap(),
            b"kept",
            "contents are never touched"
        );
        // The parent is never created: a missing root of the crewmates is an install problem.
        assert!(ensure(&t.path().join("no/such/dir"), Kind::Dir, 0o700, &my_ids()).is_err());
    }

    // ---- real filesystem: modes survive chown (setgid is dropped by a chown after chmod) -------

    #[test]
    fn ensure_sets_the_setgid_bit_that_a_later_chown_would_have_cleared() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("work");
        std::fs::create_dir(&d).unwrap();
        ensure(&d, Kind::Dir, 0o2770, &my_ids()).unwrap();
        let mode = std::fs::metadata(&d).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o2770, "{mode:o}");
    }

    // Needs root on Linux: the real `useradd`/`userdel`/`chown` path of the provisioning service. Run by
    // the root CI job (`sudo -E cargo test -p atlas-host crew::spawn -- --ignored`). Creates a throwaway
    // crewmate user and directory tree and removes both.
    #[test]
    #[ignore = "needs root on Linux: creates and deletes a system user (see docs/contributing.md)"]
    fn a_real_provision_creates_the_user_and_modes_and_a_real_deprovision_removes_them() {
        assert_eq!(atlas_core::sys::euid(), 0, "this test must run as root");
        let t = tempfile::tempdir().unwrap();
        std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let user = "atlas-cm-eeeeeeeeeeee";
        let cfg = PlanCfg {
            crew: "root".into(),
            cm_root: t.path().to_string_lossy().into_owned(),
        };
        // No nft in the sandbox: the real host minus the firewall step.
        struct NoNft(System);
        impl Host for NoNft {
            fn user_exists(&self, u: &str) -> bool {
                self.0.user_exists(u)
            }
            fn run(&self, a: &[&str]) -> io::Result<()> {
                self.0.run(a)
            }
            fn dir(&self, p: &Path, m: u32, o: &Who, c: &str) -> io::Result<()> {
                self.0.dir(p, m, o, c)
            }
            fn file(&self, p: &Path, m: u32, o: &Who, c: &str) -> io::Result<()> {
                self.0.file(p, m, o, c)
            }
            fn kill_user(&self, u: &str) -> io::Result<()> {
                self.0.kill_user(u)
            }
            fn remove_tree(&self, p: &Path) -> io::Result<()> {
                self.0.remove_tree(p)
            }
            fn egress(&self) -> io::Result<()> {
                Ok(())
            }
            fn set_egress(&self, _: &str, _: &Spec) -> io::Result<Applied> {
                Ok(Applied::default())
            }
        }
        let host = NoNft(System::new(cfg.clone()));
        struct Cleanup<'a>(&'a NoNft, &'a PlanCfg);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = execute(
                    self.0,
                    self.1,
                    "atlas-cm-eeeeeeeeeeee",
                    &deprovision_plan(self.1, "atlas-cm-eeeeeeeeeeee", true).unwrap(),
                );
            }
        }
        let _guard = Cleanup(&host, &cfg);
        execute(&host, &cfg, user, &provision_plan(&cfg, user).unwrap()).unwrap();
        let ids = super::super::exec::lookup(user).unwrap();
        assert_ne!(ids.uid, 0);
        let dir = t.path().join("eeeeeeeeeeee");
        let meta = |p: &str| std::fs::metadata(dir.join(p)).unwrap();
        use std::os::unix::fs::MetadataExt;
        let work = meta("work");
        assert_eq!(work.permissions().mode() & 0o7777, 0o2770);
        // hostd reaches it through the crew user's group (here root's: the crew user stands in as root).
        assert_eq!(work.uid(), ids.uid);
        assert_eq!(work.gid(), 0);
        assert_eq!(meta("home").permissions().mode() & 0o7777, 0o700);
        assert_eq!(meta("home").gid(), ids.gid, "$HOME is the crewmate's alone");
        // crew-runtime: owned by the crew user (root here), group the crewmate's.
        let rt = meta("crew-runtime");
        assert_eq!((rt.uid(), rt.gid()), (0, ids.gid));
        assert_eq!(meta("memory.md").permissions().mode() & 0o7777, 0o660);
        // The crewmate's directory is root's: it can enter it and never replace what is in it.
        let top = std::fs::metadata(&dir).unwrap();
        assert_eq!(
            (top.uid(), top.gid(), top.permissions().mode() & 0o7777),
            (0, 0, 0o711)
        );
        // A link planted where `memory.md` is (as the old crewmate-owned directory allowed) is refused by the
        // real service, and root's file behind it keeps its owner and mode.
        let secret = t.path().join("secret");
        std::fs::write(&secret, b"x").unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::remove_file(dir.join("memory.md")).unwrap();
        std::os::unix::fs::symlink(&secret, dir.join("memory.md")).unwrap();
        let e = execute(&host, &cfg, user, &provision_plan(&cfg, user).unwrap()).unwrap_err();
        assert!(e.to_string().contains("symbolic link"), "{e}");
        let s = std::fs::metadata(&secret).unwrap();
        assert_eq!((s.uid(), s.permissions().mode() & 0o7777), (0, 0o600));
        std::fs::remove_file(dir.join("memory.md")).unwrap();
        // Idempotent.
        execute(&host, &cfg, user, &provision_plan(&cfg, user).unwrap()).unwrap();
        // Removal takes the user and the tree.
        execute(
            &host,
            &cfg,
            user,
            &deprovision_plan(&cfg, user, true).unwrap(),
        )
        .unwrap();
        assert!(super::super::exec::lookup(user).is_err());
        assert!(!dir.exists());
    }
    // ---- namespace mode (#968) ----------------------------------------------------------------------------------------

    fn turn_on(sb: &Sandbox) {
        let st = netns::NetState {
            enabled: true,
            ..Default::default()
        };
        st.save(&sb.system.net_state).unwrap();
    }

    // A server that was never put in namespace mode keeps exactly the old behaviour: no address, no table, no file.
    #[test]
    fn a_server_not_in_namespace_mode_has_no_addresses_and_no_net_table() {
        let sb = sandbox(&[A]);
        sb.system.net(A).unwrap();
        assert_eq!(sb.system.net_info(A).unwrap(), None);
        sb.system.egress().unwrap();
        assert!(
            !sb.system.net_rules.exists(),
            "no table of the namespace mode"
        );
        assert!(
            sb.rules().contains("ip daddr 127.0.0.0/8 drop"),
            "the old chain is what runs"
        );
        assert!(sb.system.net_fd(A).is_err(), "no namespace to hand out");
    }

    // In namespace mode a crewmate gets a stable address, and the rules text for the veths is written and checked beside the
    // old one, which is still written, unchanged (the rollback path: an older service rewrites only its own table).
    #[test]
    fn in_namespace_mode_each_crewmate_gets_an_address_and_both_tables_are_written() {
        let sb = sandbox(&[A, B]);
        turn_on(&sb);
        sb.system.net(A).unwrap();
        sb.system.net(B).unwrap();
        let ia = sb.system.net_info(A).unwrap().unwrap();
        let ib = sb.system.net_info(B).unwrap().unwrap();
        assert_eq!(ia.gateway.unwrap().to_string(), "198.18.0.1");
        assert_eq!(ib.gateway.unwrap().to_string(), "198.18.0.5");
        assert_eq!(ia.prefix.as_deref(), Some("198.18.0.0/15"));
        sb.system.egress().unwrap();
        let old = sb.rules();
        assert!(
            old.contains("table inet atlas_crew")
                && old.contains("ip daddr 127.0.0.1 tcp dport 47631 accept")
        );
        let net = std::fs::read_to_string(&sb.system.net_rules).unwrap();
        assert!(
            net.contains("table inet atlas_crew_net") && net.contains("chain fwd_aaaaaaaaaaaa"),
            "{net}"
        );
        assert!(
            net.contains("ip daddr 198.18.0.1 tcp dport 47631 accept"),
            "{net}"
        );
        // Both files were checked with `nft -c` before they replaced anything.
        let calls = sb.nft_calls();
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("-c -f") && c.contains("netns.nft")),
            "{calls:?}"
        );
        // A deleted crewmate gives its address back and leaves the table.
        sb.system.net_remove(A).unwrap();
        sb.system.egress().unwrap();
        assert_eq!(
            sb.system
                .net_info(A)
                .unwrap()
                .unwrap()
                .gateway
                .unwrap()
                .to_string(),
            "198.18.0.1",
            "the freed slot is the next one's"
        );
    }

    // The namespace's descriptor goes to the spawn helper (root) and to nobody else: the crew user (hostd) asks for where a
    // crewmate sits, never for the namespace.
    #[test]
    fn only_root_may_ask_for_a_namespace_and_hostd_may_ask_where_a_crewmate_sits() {
        let sb = sandbox(&[A]);
        turn_on(&sb);
        let svc = Service::new(cfg(), 990, Box::new(sb.system));
        let (r, fd) = svc.handle_from(990, ProvRequest::NetnsFd { user: A.into() });
        assert!(
            matches!(r, ProvResponse::Error { ref reason } if reason.contains("spawn helper")),
            "{r:?}"
        );
        assert!(fd.is_none());
        let (r, _) = svc.handle_from(990, ProvRequest::NetInfo { user: A.into() });
        match r {
            ProvResponse::Net(i) => assert!(i.enabled && i.gateway.is_some() && i.peer.is_some()),
            other => panic!("{other:?}"),
        }
        let (r, _) = svc.handle_from(
            990,
            ProvRequest::NetInfo {
                user: "root".into(),
            },
        );
        assert!(matches!(r, ProvResponse::Error { .. }));
    }

    // Docker's FORWARD policy is drop: the two accepts go into DOCKER-USER once, only when that chain exists.
    #[test]
    fn the_accepts_docker_needs_are_added_once_and_only_where_docker_has_its_chain() {
        let sb = sandbox(&[A]);
        turn_on(&sb);
        let bin = sb.system.sbin[0].clone();
        let log = std::path::Path::new(&bin).join("ipt.log");
        let state = std::path::Path::new(&bin).join("ipt.rules");
        let ipt = std::path::Path::new(&bin).join("iptables");
        std::fs::write(
            &ipt,
            format!(
                "#!/bin/sh\necho \"$*\" >> {log}\ncase \" $* \" in *' -S DOCKER-USER '*) [ -e {has} ] || exit 1; exit 0;; *' -C '*) grep -qxF -- \"$*\" {state} 2>/dev/null && exit 0; exit 1;; *' -I '*) echo \"$*\" | sed 's/-I DOCKER-USER 1/-C DOCKER-USER/' >> {state}; exit 0;; esac\nexit 0\n",
                log = log.display(),
                state = state.display(),
                has = std::path::Path::new(&bin).join("has-docker").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ipt, std::fs::Permissions::from_mode(0o755)).unwrap();
        // No DOCKER-USER chain: nothing is added.
        sb.system.egress().unwrap();
        assert!(!std::fs::read_to_string(&log).unwrap().contains(" -I "));
        // With it: two accepts, and a second run adds none.
        std::fs::write(std::path::Path::new(&bin).join("has-docker"), "").unwrap();
        sb.system.egress().unwrap();
        sb.system.egress().unwrap();
        let inserts = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter(|l| l.contains(" -I DOCKER-USER "))
            .count();
        assert_eq!(inserts, 2, "{}", std::fs::read_to_string(&log).unwrap());
        // Each accept names the mark our chains set, never a whole interface: with our table missing Docker's drop applies.
        let log = std::fs::read_to_string(&log).unwrap();
        for l in log.lines().filter(|l| l.contains(" -I DOCKER-USER ")) {
            assert!(l.contains("-m connmark --mark 0xa71a -j ACCEPT"), "{l}");
        }
    }

    // Rootless containers need a subuid range: given when a crewmate's daemon starts, and only to that crewmate.
    #[test]
    fn a_crewmate_gets_a_subuid_range_only_when_its_containers_start_and_never_one_that_overlaps() {
        let mut sb = sandbox(&[A, B]);
        sb.system.subids_enabled = true;
        let bin = sb.system.sbin[0].clone();
        let log = std::path::Path::new(&bin).join("usermod.log");
        let um = std::path::Path::new(&bin).join("usermod");
        std::fs::write(
            &um,
            format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&um, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A server not in namespace mode has no ranges to give.
        assert!(sb.system.subids(A).is_err());
        turn_on(&sb);
        // Provisioning and asking for the network give no range: only the request does.
        sb.system.net(A).unwrap();
        sb.system.net(B).unwrap();
        sb.system.net_info(A).unwrap();
        assert!(
            !log.exists(),
            "a crewmate that never starts containers has no range"
        );
        // Someone else already holds the first block in /etc/subuid: the range is the next one.
        let first = netns::SUBID_BASE;
        std::fs::write(&sb.system.subuid, format!("alice:{}:10\n", first + 3)).unwrap();
        sb.system.subids(A).unwrap();
        let next = first + netns::SUBID_COUNT;
        let said = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            said.trim(),
            format!(
                "--add-subuids {next}-{} --add-subgids {next}-{} {A}",
                next + netns::SUBID_COUNT - 1,
                next + netns::SUBID_COUNT - 1
            )
        );
        // Again: the range is the same one, and the files already have it, so usermod is not asked for it again.
        std::fs::write(
            &sb.system.subuid,
            format!("{A}:{next}:{}\n", netns::SUBID_COUNT),
        )
        .unwrap();
        std::fs::write(
            &sb.system.subgid,
            format!("{A}:{next}:{}\n", netns::SUBID_COUNT),
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
        // B's range is not A's, even though both used slot numbers 0 and 1.
        sb.system.subids(B).unwrap();
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains(&format!("{}-", next + netns::SUBID_COUNT))
        );
    }

    /// A sandbox in namespace mode with the first account of the machine at `id` (a line in its passwd file).
    fn with_account(id: u32) -> Sandbox {
        let mut sb = sandbox(&[A]);
        sb.system.subids_enabled = false;
        let text = std::fs::read_to_string(&sb.system.passwd).unwrap();
        std::fs::write(
            &sb.system.passwd,
            format!("{text}alice:x:{id}:100::/home/alice:/bin/sh\n"),
        )
        .unwrap();
        turn_on(&sb);
        sb.system.net(A).unwrap();
        sb
    }

    fn range_of(sb: &Sandbox) -> Option<(u32, u32)> {
        netns::NetState::load(&sb.system.net_state)
            .unwrap()
            .subids_of(A)
    }

    // F3: the block is chosen against the machine's accounts, read whole, not sampled: an account anywhere in a block, not only
    // at a probed id, keeps the block from being given.
    #[test]
    fn a_range_is_not_given_over_any_id_of_a_local_account() {
        let sb = with_account(netns::SUBID_BASE + 5);
        sb.system.subids(A).unwrap();
        assert_eq!(
            range_of(&sb),
            Some((netns::SUBID_BASE + netns::SUBID_COUNT, netns::SUBID_COUNT))
        );
    }

    // F3a: where NSS lists a directory service, the default base is not given; the admin's base is, and a range SSSD maps into
    // is skipped.
    #[test]
    fn with_a_directory_service_the_default_base_is_refused_and_an_admin_base_is_given_outside_its_ranges()
     {
        let sb = with_account(1);
        std::fs::write(&sb.system.nsswitch, "passwd: files sss\ngroup: files sss\n").unwrap();
        let e = sb.system.subids(A).unwrap_err().to_string();
        assert!(
            e.contains("sss in nsswitch.conf") && e.contains("--subid-base"),
            "{e}"
        );
        assert_eq!(range_of(&sb), None, "nothing was given");
        // The admin names a base (the install records it), and SSSD maps the first block of it: the second is given.
        let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
        net.subid_base = Some(0x6000_0000);
        net.save(&sb.system.net_state).unwrap();
        std::fs::write(
            &sb.system.sssd_conf,
            "[domain/corp]\nid_provider = ldap\nldap_idmap_range_min = 1610612736\nldap_idmap_range_max = 1610678271\n",
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(range_of(&sb), Some((0x6001_0000, netns::SUBID_COUNT)));
    }

    // F3a: any source of accounts a file does not list is a reason to ask for a base (oslogin, aad, nis ...), and the accounts of
    // `extrausers`, the drop-ins of sssd and the files smb.conf includes are part of what the block is checked against.
    #[test]
    fn any_unlisted_account_source_needs_a_base_and_extrausers_and_drop_ins_are_read() {
        for src in ["cache_oslogin oslogin", "aad", "nis", "db", "vendorx"] {
            let sb = with_account(1);
            std::fs::write(
                &sb.system.nsswitch,
                format!("passwd: files {src}\ngroup: files\n"),
            )
            .unwrap();
            let e = sb.system.subids(A).unwrap_err().to_string();
            assert!(e.contains("--subid-base"), "{src}: {e}");
            assert_eq!(range_of(&sb), None, "{src}");
        }
        // extrausers is local: listed, and its accounts are read from its own files.
        let sb = with_account(1);
        std::fs::write(
            &sb.system.nsswitch,
            "passwd: files extrausers\ngroup: files extrausers\n",
        )
        .unwrap();
        std::fs::create_dir(&sb.system.extrausers).unwrap();
        std::fs::write(
            sb.system.extrausers.join("passwd"),
            format!("eve:x:{}:100::/h:/bin/sh\n", netns::SUBID_BASE + 5),
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(
            range_of(&sb),
            Some((netns::SUBID_BASE + netns::SUBID_COUNT, netns::SUBID_COUNT)),
            "the block of eve's id is skipped"
        );
        // A domain in a conf.d drop-in of sssd and an smb.conf include, both mapping into blocks of the admin's base.
        let sb = with_account(2);
        let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
        net.subid_base = Some(0x6000_0000);
        net.save(&sb.system.net_state).unwrap();
        let conf_d = sb.system.sssd_conf.with_file_name("conf.d");
        std::fs::create_dir(&conf_d).unwrap();
        std::fs::write(
            conf_d.join("corp.conf"),
            "[domain/corp]\nid_provider = ldap\nldap_idmap_range_min = 1610612736\nldap_idmap_range_max = 1610678271\n",
        )
        .unwrap();
        let inc = sb.system.smb_conf.with_file_name("idmap.conf");
        std::fs::write(&inc, "idmap config X : range = 1610678272-1610743807\n").unwrap();
        std::fs::write(
            &sb.system.smb_conf,
            format!("[global]\ninclude = {}\n", inc.display()),
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(range_of(&sb), Some((0x6002_0000, netns::SUBID_COUNT)));
    }

    // #1127: with `compat`, a line starting with `+` in /etc/passwd or /etc/group pulls in NIS accounts no file lists, so the
    // default base is not given; `files` ignores that line, and a base the admin names lifts the refusal.
    #[test]
    fn a_plus_line_behind_compat_needs_a_base() {
        let give = |nsswitch: &str, passwd: &str, group: &str| {
            let sb = with_account(1);
            std::fs::write(&sb.system.nsswitch, nsswitch).unwrap();
            let p = std::fs::read_to_string(&sb.system.passwd).unwrap();
            std::fs::write(&sb.system.passwd, format!("{p}{passwd}")).unwrap();
            std::fs::write(&sb.system.group, group).unwrap();
            let r = sb.system.subids(A);
            (sb, r)
        };
        let compat = "passwd: compat systemd\ngroup: compat systemd\n";
        for (passwd, group, db) in [
            ("+::::::\n", "", "passwd"),
            ("+@staff::::::\n", "", "passwd"),
            ("", "staff:x:50:\n+:::\n", "group"),
            ("", "+@netgroup:::\n", "group"),
        ] {
            let (sb, r) = give(compat, passwd, group);
            let e = r.unwrap_err().to_string();
            assert!(
                e.contains("--subid-base") && e.contains(&format!("in {db}")),
                "{passwd}{group}: {e}"
            );
            assert_eq!(range_of(&sb), None, "{passwd}{group}");
            // The admin's base, recorded at the install, is what lets it through.
            let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
            net.subid_base = Some(0x6000_0000);
            net.save(&sb.system.net_state).unwrap();
            sb.system.subids(A).unwrap();
            assert_eq!(
                range_of(&sb).map(|r| r.0 >= 0x6000_0000),
                Some(true),
                "{passwd}{group}"
            );
        }
        // Not NIS: `files` does not read the line, compat with no `+` line has none, and a `+` that does not start a line is
        // part of a field.
        for (nsswitch, passwd) in [
            ("passwd: files\ngroup: files\n", "+::::::\n"),
            (compat, "bob:x:2000:100:+:/h:/bin/sh\n"),
            (compat, " +::::::\n"),
            (compat, ""),
        ] {
            let (sb, r) = give(nsswitch, passwd, "");
            r.unwrap_or_else(|e| panic!("{nsswitch}{passwd}: {e}"));
            assert!(range_of(&sb).is_some(), "{nsswitch}{passwd}");
        }
    }

    // #1127: a systemd userdb record can carry any uid or gid, and is not parsed: any `*.user` or `*.group` file in one of the
    // userdb directories makes the install name a base; other files, and a directory that is not there, do not.
    #[test]
    fn a_systemd_userdb_record_needs_a_base() {
        let sb = with_account(1);
        std::fs::write(
            &sb.system.nsswitch,
            "passwd: files systemd\ngroup: files systemd\n",
        )
        .unwrap();
        for (i, noise) in [
            "README",
            "alice.user.bak",
            "user",
            ".group.swp",
            "alice.users",
        ]
        .iter()
        .enumerate()
        {
            let dir = &sb.system.userdb[i % 2];
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(noise), "{}").unwrap();
        }
        sb.system.subids(A).unwrap();
        assert!(range_of(&sb).is_some(), "no record: the default base");
        for (dir, record) in [
            (0, "alice.user"),
            (1, "1610612736.user"),
            (1, "staff.group"),
        ] {
            let sb = with_account(1);
            std::fs::write(&sb.system.nsswitch, "passwd: files systemd\n").unwrap();
            let d = &sb.system.userdb[dir];
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(
                d.join(record),
                r#"{"userName":"alice","uid":1610612736,"gid":1610612736}"#,
            )
            .unwrap();
            let e = sb.system.subids(A).unwrap_err().to_string();
            assert!(
                e.contains("--subid-base") && e.contains(record),
                "{record}: {e}"
            );
            assert_eq!(range_of(&sb), None, "{record}");
            let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
            net.subid_base = Some(0x6000_0000);
            net.save(&sb.system.net_state).unwrap();
            sb.system.subids(A).unwrap();
            assert!(range_of(&sb).is_some(), "{record}: with a base");
        }
    }

    // F1: the crewmates' tables are checked where `nft list` can run (this service has `CAP_NET_ADMIN`): a namespace is not handed
    // out while a table is missing, for the spawn helper and the containers helper alike, and is again once it is back.
    #[test]
    fn a_namespace_is_not_handed_out_while_the_firewall_tables_are_missing() {
        let sb = sandbox(&[A]);
        turn_on(&sb);
        let missing = sb.system.passwd.with_file_name("table-missing");
        let svc = Service::new(cfg(), 990, Box::new(sb.system));
        std::fs::write(&missing, "").unwrap();
        let (r, fd) = svc.handle_from(0, ProvRequest::NetnsFd { user: A.into() });
        assert!(fd.is_none());
        assert!(
            matches!(&r, ProvResponse::Error { reason } if reason.contains("is not loaded")),
            "{r:?}"
        );
        std::fs::remove_file(&missing).unwrap();
        // Back: the table is no longer what stops it (a sandbox cannot make a real namespace, so it may stop on that).
        let (r, _) = svc.handle_from(0, ProvRequest::NetnsFd { user: A.into() });
        assert!(
            !matches!(&r, ProvResponse::Error { reason } if reason.contains("is not loaded")),
            "{r:?}"
        );
    }

    // A failing usermod is the caller's error: the container daemon must not start with a range the system does not know.
    #[test]
    fn a_failed_usermod_is_an_error_and_the_range_stays_taken() {
        let mut sb = sandbox(&[A]);
        sb.system.subids_enabled = true;
        let bin = sb.system.sbin[0].clone();
        let um = std::path::Path::new(&bin).join("usermod");
        std::fs::write(&um, "#!/bin/sh\necho nope >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&um, std::fs::Permissions::from_mode(0o755)).unwrap();
        turn_on(&sb);
        sb.system.net(A).unwrap();
        assert!(sb.system.subids(A).is_err());
        let net = netns::NetState::load(&sb.system.net_state).unwrap();
        assert_eq!(net.subid_next, 1, "the block is spent: {net:?}");
    }

    // Only root (the containers helper) may ask for a range: the crew user's hostd, and anyone else, is refused and nothing runs.
    #[test]
    fn only_root_may_ask_for_a_subuid_range() {
        let mut sb = sandbox(&[A]);
        sb.system.subids_enabled = false;
        turn_on(&sb);
        let svc = Service::new(cfg(), 990, Box::new(sb.system));
        for who in [990, 1000] {
            let (r, _) = svc.handle_from(who, ProvRequest::Subids { user: A.into() });
            assert!(
                matches!(&r, ProvResponse::Error { reason } if reason.contains("containers helper")),
                "{who}: {r:?}"
            );
        }
        let (r, _) = svc.handle_from(0, ProvRequest::Subids { user: A.into() });
        assert_eq!(r, ProvResponse::Done);
    }

    // The slot-based subuid ranges the build that offered containers wrote (from 600000) are taken back at start: they overlap
    // what a person's account is given. Only crewmate users' lines outside this service's block go; nobody else's. One failing
    // `usermod` does not stop the rest, and a line of a user that is gone is cut out of the file itself.
    #[test]
    fn legacy_subuid_ranges_of_crewmates_are_removed_past_a_failure_and_a_missing_user_and_nothing_else()
     {
        use std::os::unix::fs::PermissionsExt;
        let mut sb = sandbox(&[A, B]);
        sb.system.subids_enabled = true;
        let bin = sb.system.sbin[0].clone();
        let log = std::path::Path::new(&bin).join("usermod.log");
        let um = std::path::Path::new(&bin).join("usermod");
        // `usermod` fails for A, as it does for a user it cannot find, and works for B.
        std::fs::write(
            &um,
            format!(
                "#!/bin/sh\necho \"$*\" >> {}\ncase \"$*\" in *{A}) echo 'no such user' >&2; exit 1;; esac\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&um, std::fs::Permissions::from_mode(0o755)).unwrap();
        let gone = "atlas-cm-dddddddddddd";
        let inside = netns::SUBID_BASE;
        std::fs::write(
            &sb.system.subuid,
            format!(
                "alice:100000:65536\n{A}:600000:65536\n{gone}:665536:65536\n{B}:731072:65536\ncarol:{inside}:65536\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&sb.system.subuid, std::fs::Permissions::from_mode(0o644))
            .unwrap();
        std::fs::write(
            &sb.system.subgid,
            format!("{gone}:665536:65536\nbob:165536:65536\n"),
        )
        .unwrap();
        let e = sb.system.purge_legacy_subids().unwrap_err().to_string();
        // A's failure is reported (once, with the others of this run), and B's line was still handled.
        assert_eq!(e.matches(A).count(), 1, "{e}");
        let said = std::fs::read_to_string(&log).unwrap();
        assert!(
            said.contains(&format!("--del-subuids 731072-796607 {B}")),
            "{said}"
        );
        assert!(
            !said.contains(gone),
            "usermod was asked about a user that is gone: {said}"
        );
        let uid_text = std::fs::read_to_string(&sb.system.subuid).unwrap();
        assert!(!uid_text.contains(gone), "{uid_text}");
        for kept in [
            "alice:100000:65536",
            &format!("{A}:600000:65536"),
            &format!("carol:{inside}:65536"),
        ] {
            assert!(uid_text.contains(kept), "{kept} in {uid_text}");
        }
        assert_eq!(
            std::fs::metadata(&sb.system.subuid)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        let gid_text = std::fs::read_to_string(&sb.system.subgid).unwrap();
        assert_eq!(gid_text, "bob:165536:65536\n");
    }
}
