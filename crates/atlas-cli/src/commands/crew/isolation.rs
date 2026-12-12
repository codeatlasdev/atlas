//! The server side of crewmate isolation (issue #200): the units of the root spawn helper and the
//! shell that creates and removes one Linux user per crewmate. Pure functions, like `layout`: text
//! goes in and out, so every line is tested without ssh or root.
//!
//! Two root services, both `atlas crew-spawn`, both socket-activated (nothing runs until hostd
//! connects) and both serving only the crew user (a third, the containers helper, is installed only with `--containers`:
//! [`containers_service_unit`]):
//!
//! - the **spawn helper** (`atlas-crew-spawn`) can only start an engine binary as `atlas-cm-<slug>`,
//!   signal it and read its exit; five capabilities, a read-only filesystem.
//! - the **provisioning service** (`atlas-crew-provision`, `crew-spawn --provision`) creates and removes
//!   those users and rewrites the egress rules. It needs to write `/etc`, so it is a separate process
//!   with a protocol of two operations and no free text: a bug in the spawn path cannot become "write
//!   any system file".
//!
//! The installer runs the same steps with sudo for the first install and for crewmates that already
//! exist ([`provision_script`], [`migrate_script`]).
//!
use atlas_host::crew::spawn::layout::{
    COMPAT_SOURCE, CONTAINERS_GROUP, CONTAINERS_SOCKET_PATH, EGRESS_FILE, FORWARD_SYSCTL_FILE,
    HOST_IF_PREFIX, LOCAL_ACCOUNT_SOURCES, NAT_TABLE, NET_MARK, NET_RULES_FILE, NET_STATE_FILE,
    NET_TABLE, PROVISION_SOCKET_PATH, SOCKET_PATH, SUBID_BASE, USERDB_DIRS, USERDB_SUFFIXES,
};
use atlas_host::crew::spawn::validate::{CM_ROOT, USER_PREFIX, slug_of};

use super::layout::{Account, INSTALL_DIR};

/// The mount family, refused to the spawn helper and everything it starts (`SystemCallFilter=~`): the helper holds `CAP_SYS_ADMIN`
/// (to join a crewmate's namespace), which could otherwise unmount or remount the read-only views `ProtectSystem=` and
/// `ProtectHome=` are made of. `chroot` is left out on purpose: the capture runner's Chromium sandbox uses it, and every crewmate
/// process inherits this filter.
pub const MOUNT_SYSCALLS: &str =
    "mount umount2 pivot_root move_mount fsopen fsmount fsconfig fspick open_tree mount_setattr";

/// systemd unit names (without suffix) of the spawn helper.
pub const SPAWN_UNIT: &str = "atlas-crew-spawn";
/// ... of the provisioning service.
pub const PROVISION_UNIT: &str = "atlas-crew-provision";
/// ... of the containers helper, which runs the crewmates' rootless Docker daemons and nothing else (`--containers`, #1003).
pub const CONTAINERS_UNIT: &str = "atlas-crew-containers";
/// ... of the oneshot that loads the egress rules at boot.
pub const EGRESS_UNIT: &str = "atlas-crew-egress";
/// ... of the oneshot that loads the crewmates' network namespace rules at boot (`inet atlas_crew_net`, the NAT, the
/// accepts Docker's `FORWARD` policy needs).
pub const NET_UNIT: &str = "atlas-crew-net";
/// ... of the oneshot that adds the crewmates' accepts to Docker's firewall once Docker has made it ([`net_docker_unit`]).
pub const NET_DOCKER_UNIT: &str = "atlas-crew-net-docker";

/// The socket unit of `unit` (`atlas-crew-spawn` or `atlas-crew-provision`): a unix socket only the crew
/// user (and root) can open. Its group is the crew user's: the service reads the crew user's name from it.
fn socket_unit_of(unit_desc: &str, path: &str, a: &Account) -> String {
    format!(
        "[Unit]\n\
Description={unit_desc}\n\
[Socket]\n\
ListenStream={path}\n\
SocketUser=root\n\
SocketGroup={group}\n\
SocketMode=0660\n\
DirectoryMode=0755\n\
[Install]\n\
WantedBy=sockets.target\n",
        group = a.user
    )
}

/// `atlas-crew-spawn.socket`.
pub fn socket_unit(a: &Account) -> String {
    socket_unit_of("Atlas Crew spawn helper socket", SOCKET_PATH, a)
}

/// `atlas-crew-provision.socket`.
pub fn provision_socket_unit(a: &Account) -> String {
    socket_unit_of("Atlas Crew provisioning socket", PROVISION_SOCKET_PATH, a)
}

/// `atlas-crew-spawn.service`: runs as root, started by the socket, with the least that spawning
/// as another user needs.
///
/// - `CAP_SETUID`/`CAP_SETGID` switch to the crewmate's user, `CAP_CHOWN` gives it its pty slave,
///   `CAP_KILL` signals its processes, `CAP_DAC_OVERRIDE` lets root reach directories that are
///   0700 for the crewmate or the crew user, `CAP_SYS_PTRACE` lets the helper still see the crewmates' processes
///   (reap, the working directory of a session) under `ProtectProc=invisible`, `CAP_NET_ADMIN` lets it ask nftables whether the
///   egress table is loaded (`nft list table`) before it starts anyone. A crewmate process never has either: it changes
///   uid without keeping capabilities and sets no_new_privs. Nothing else is in the bounding set.
/// - `ProtectProc=invisible` (systemd 247; an older systemd ignores it, see docs/crew.md): the `/proc` of the helper's
///   mount namespace, which every agent inherits, shows a process only to its own user, so one crewmate cannot read
///   another's `/proc/<pid>/cmdline` (its whole prompt, and every tool command with its variables expanded) or `environ`.
///   Not `ProcSubset=pid`: it hides `/proc/meminfo`, which Node and most tools read.
/// - No `NoNewPrivileges=`: with the other sandboxing options it left the helper without `CAP_SETUID` (systemd 255),
///   so every spawn failed at `setuid`; each child sets no_new_privs on itself instead. The helper changes uid with `setuid(2)`, never by running
///   a setuid binary.
/// - `KillMode=process`: restarting the helper must not kill the agents it started.
///   Uninstall stops it with `--kill-who=all` semantics (see [`uninstall_script`]).
/// - `ProtectSystem=strict` with only `/var/lib/atlas-cm` writable.
/// - A memory cap per crewmate (#296): `Delegate=memory pids cpu io` gives the helper its own cgroup subtree (cpu and io are #710: fair CPU between crewmates and the opt-in caps; a unit installed before them keeps `memory pids` and the helper reports the rest as not available),
///   `DelegateSubgroup=helper` (systemd 254; older versions ignore it and the helper moves itself down)
///   keeps the helper process out of the unit's cgroup so that cgroup can have one leaf per crewmate.
///   `ProtectControlGroups=yes` stays, with only the unit's own cgroup writable again ([`cgroup_path`]);
///   the `-` prefix makes a missing path a no-op instead of a unit that cannot start.
/// - Every seccomp-based option here (`RestrictAddressFamilies=`, `RestrictSUIDSGID=`, `LockPersonality=`) and the
///   mount namespace of `ProtectSystem=` is inherited by every agent and every tool it runs. So no
///   `MemoryDenyWriteExecute=`: under it Node's V8 cannot make its JIT code executable and aborts at start (npm, vite,
///   tsc and the playwright of a project are Node); checked with Node 26 and `systemd-run -p MemoryDenyWriteExecute=yes`,
///   while Bun and the native engines start. The address families are the ones an agent needs for git, npm and its API.
pub fn service_unit() -> String {
    let cg = cgroup_path();
    format!(
        "[Unit]\n\
Description=Atlas Crew spawn helper (starts each crewmate as its own user)\n\
Requires={SPAWN_UNIT}.socket\n\
After={SPAWN_UNIT}.socket\n\
[Service]\n\
Type=simple\n\
User=root\n\
ExecStart={INSTALL_DIR}/atlas crew-spawn\n\
KillMode=process\n\
Restart=on-failure\n\
CapabilityBoundingSet=CAP_SETUID CAP_SETGID CAP_CHOWN CAP_KILL CAP_DAC_OVERRIDE CAP_SYS_PTRACE CAP_NET_ADMIN CAP_SYS_ADMIN CAP_SETPCAP\n\
ProtectSystem=strict\n\
ReadWritePaths={CM_ROOT} -{cg}\n\
Delegate=memory pids cpu io\n\
DelegateSubgroup=helper\n\
ProtectHome=yes\n\
ProtectProc=invisible\n\
PrivateTmp=yes\n\
ProtectKernelModules=yes\n\
ProtectKernelTunables=yes\n\
ProtectControlGroups=yes\n\
RestrictSUIDSGID=yes\n\
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n\
LockPersonality=yes\n\
SystemCallFilter=~{MOUNT_SYSCALLS}\n"
    )
}

/// The helper's own cgroup, the one place it may write under `/sys/fs/cgroup` (`ReadWritePaths=`).
pub fn cgroup_path() -> String {
    atlas_host::crew::spawn::cgroup::unit_cgroup_path(&format!("{SPAWN_UNIT}.service"))
        .to_string_lossy()
        .into_owned()
}

/// `atlas-crew-containers.socket`: the same crew-only socket as the other helpers, with its own path.
pub fn containers_socket_unit(a: &Account) -> String {
    socket_unit_of(
        "Atlas Crew containers helper socket",
        CONTAINERS_SOCKET_PATH,
        a,
    )
}

/// `atlas-crew-containers.service` (#1003): the one unit that runs a crewmate's rootless Docker daemon, apart from
/// [`service_unit`] so that one keeps every protection it has on every server, containers or not. It serves two requests
/// (`ContainersUp`, `ContainersDown`) plus the memory and CPU limits of the crewmates' leaves in its own cgroup tree, and the
/// spawn helper answers the container requests with a refusal.
///
/// What this unit gives up against the helper, each one measured on a real systemd server by putting the option back and
/// starting a crewmate's daemon (`systemctl show` and the daemon's own log are in the pull request of #1003):
///
/// - no `RestrictSUIDSGID=`: with it, the daemon cannot extract an image layer that holds a setuid file (`ubuntu`'s `su`): the
///   `chmod` with the setuid bit is refused, and `docker run` fails with `failed to extract layer`;
/// - no `ProtectKernelTunables=`: with it a container does not start (the daemon mounts `/proc` and `/sys` of its own);
/// - no `ProtectProc=invisible`: with it the daemon ends before its socket exists (rootlesskit mounts a `/proc` of its own pid
///   namespace);
/// - no `ProtectControlGroups=`: with it the unit's cgroup is read-only and no crewmate's leaf can be made;
/// - no mount-syscall filter: with it the daemon never comes up (rootlesskit mounts in a namespace of its own);
/// - no `NoNewPrivileges=`: with it the child cannot even `setuid` to the crewmate (the same reason the helper has none), and
///   `newuidmap` could not gain what it maps ids with;
/// - **no `ReadWritePaths=` for the cgroup**, which the helper has: runc opens the cgroups of the containers below the daemon's
///   with `openat2(RESOLVE_NO_XDEV)`, and that fails with `invalid cross-device link` when the unit's cgroup is a bind mount of its
///   own inside `/sys/fs/cgroup` (what that option makes). `/sys/fs/cgroup` stays one mount, and what a crewmate's tree can write
///   in it is decided by ownership: the unit's cgroup tree is delegated (`Delegate=`), one subgroup per crewmate chowned to it
///   with the controllers enabled for its children and the daemon in a `daemon` child, and the crewmate's memory cap sits on the
///   root-owned `memory.max` of the node above, so the daemon and every container it makes count against it.
///
/// What it keeps: `ProtectSystem=strict` (only the crewmates' directories are writable), `ProtectHome=yes`, `PrivateTmp=yes`,
/// `ProtectKernelModules=yes`, `LockPersonality=yes` and the address families the daemon uses.
///
/// The bounding set is the least that does the work: `CAP_SETUID` and `CAP_SETGID` for `newuidmap` and `newgidmap`,
/// `CAP_DAC_OVERRIDE` because those, setuid root, open `/proc/<pid>/uid_map` of a process the crewmate owns with mode 0644
/// (found on a real server: without it `newuidmap: open of uid_map failed: Permission denied`), `CAP_SYS_ADMIN` for the `setns`
/// into the crewmate's network namespace (only before the uid changes; the daemon tree has none of it permitted), `CAP_CHOWN`
/// to hand the cgroup subtree over, `CAP_KILL` to end a tree. A daemon's processes run as the crewmate with an empty permitted
/// set, gaining capabilities only inside their own user namespaces and through the setuid-root helpers. Only this tree has the
/// supplementary group [`CONTAINERS_GROUP`], the one `rootlesskit` is restricted to, and no other process of a crewmate can run it.
pub fn containers_service_unit() -> String {
    format!(
        "[Unit]\n\
Description=Atlas Crew containers helper (each crewmate's rootless Docker daemon, nothing else)\n\
Requires={CONTAINERS_UNIT}.socket\n\
After={CONTAINERS_UNIT}.socket {PROVISION_UNIT}.socket\n\
[Service]\n\
Type=simple\n\
User=root\n\
ExecStart={INSTALL_DIR}/atlas crew-spawn --containers\n\
KillMode=process\n\
Restart=on-failure\n\
CapabilityBoundingSet=CAP_SETUID CAP_SETGID CAP_SYS_ADMIN CAP_KILL CAP_CHOWN CAP_DAC_OVERRIDE\n\
ProtectSystem=strict\n\
ReadWritePaths={CM_ROOT}\n\
Delegate=memory pids cpu io\n\
DelegateSubgroup=helper\n\
ProtectHome=yes\n\
PrivateTmp=yes\n\
ProtectKernelModules=yes\n\
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n\
LockPersonality=yes\n"
    )
}

/// `atlas-crew-provision.service`: the one root process that may create and remove accounts.
///
/// - `CAP_CHOWN`, `CAP_FOWNER`, `CAP_DAC_OVERRIDE` give the crewmate's directories their owners and
///   modes; `CAP_FSETID` keeps the setgid bit of `work/` (a `chmod 2770` by a process without it, whose groups
///   do not include the directory's, silently drops the bit: files the agent made then belonged to its own
///   group and hostd could not read them; found by the real-systemd E2E); `CAP_SETUID`/`CAP_SETGID` are what `useradd` and `userdel` need on `/etc/passwd`;
///   `CAP_KILL` ends a deleted crewmate's processes; `CAP_NET_ADMIN` loads the egress rules.
/// - `CAP_SYS_ADMIN` (to make the crewmates' namespaces) would also let a compromised service undo `ProtectSystem=` and
///   `ProtectHome=` by unmounting or remounting their read-only views, so the mount syscalls are filtered
///   (`SystemCallFilter=~@mount`): nothing this service runs (`useradd`, `usermod`, `ip`, `nft`) mounts anything. `setns` and
///   `unshare`, which it does need, are not in that group.
/// - Writes only what account tools touch: `/etc`, `/var/lib/atlas-cm`, `/var/log` (lastlog), `/run`.
///   `ProtectSystem=strict`, not `full`: `full` keeps `/etc` read-only and a `ReadWritePaths=/etc` does not
///   open it again, so `useradd` could not lock `/etc/passwd`. `strict` makes everything read-only but the listed paths.
/// - No `RestrictSUIDSGID=`: its seccomp filter would make the `chmod 2770` of a crewmate's `work/` fail.
/// - `AF_NETLINK` is for `nft`. `AF_INET` and `AF_INET6` are for the host names of a crewmate's `deny_hosts` (#693): the
///   service resolves them to addresses with the system's resolver (a UDP query) whenever it writes the rules. It
///   opens no listening socket and no connection of its own; the crewmates' chains do not apply to root.
pub fn provision_service_unit() -> String {
    format!(
        "[Unit]\n\
Description=Atlas Crew provisioning (creates and removes each crewmate's user)\n\
Requires={PROVISION_UNIT}.socket\n\
After={PROVISION_UNIT}.socket\n\
[Service]\n\
Type=simple\n\
User=root\n\
ExecStart={INSTALL_DIR}/atlas crew-spawn --provision\n\
KillMode=process\n\
Restart=on-failure\n\
NoNewPrivileges=yes\n\
CapabilityBoundingSet=CAP_CHOWN CAP_FOWNER CAP_FSETID CAP_DAC_OVERRIDE CAP_SETUID CAP_SETGID CAP_KILL CAP_NET_ADMIN CAP_SYS_ADMIN CAP_NET_BIND_SERVICE\n\
FileDescriptorStoreMax=4096\n\
NotifyAccess=main\n\
ProtectSystem=strict\n\
ReadWritePaths=/etc {CM_ROOT} /var/log /run\n\
ProtectHome=yes\n\
PrivateTmp=yes\n\
ProtectKernelTunables=yes\n\
ProtectKernelModules=yes\n\
ProtectControlGroups=yes\n\
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n\
LockPersonality=yes\n\
SystemCallFilter=~@mount\n\
MemoryDenyWriteExecute=yes\n"
    )
}

/// Where the kernel is told not to hand the capture proxy's ports out as ephemeral ones.
pub const PORTS_SYSCTL_FILE: &str = "/etc/sysctl.d/60-atlas-crew-ports.conf";

// The proxy's ports sit inside Linux's ephemeral range (32768 to 60999): without a reservation a loopback connection of any
// process can be given one of them as its own port, and hostd cannot bind it. A reserved port is never chosen by the kernel
// for a connection or a `bind(0)`; a program that asks for it by number still gets it (which hostd does).

/// Where the kernel keeps the ports it never hands out as ephemeral ones.
const RESERVED_PROC: &str = "/proc/sys/net/ipv4/ip_local_reserved_ports";

/// `awk` that reads a `ip_local_reserved_ports` value (`8000-8010,9000`) and prints it with the range `lo`-`hi` added
/// (`op=add`) or taken out (`op=remove`): every other port is kept, the result is deduplicated and its ranges merged.
const RESERVED_AWK: &str = r#"{ n = split($0, parts, ","); for (i = 1; i <= n; i++) { p = parts[i]; gsub(/[ \t\r\n]/, "", p); if (p == "") continue; if (index(p, "-")) { split(p, r, "-"); a = r[1] + 0; b = r[2] + 0 } else { a = p + 0; b = a } for (k = a; k <= b; k++) s[k] = 1 } } END { for (k = lo; k <= hi; k++) { if (op == "add") s[k] = 1; else delete s[k] } out = ""; k = 0; while (k <= 65535) { if (k in s) { st = k; while ((k + 1) in s) k++; out = out (out == "" ? "" : ",") (st == k ? st : st "-" k) } k++ } print out }"#;

/// Shell that sets `cur` to the ports the server reserves now and `new` to them with the capture proxy's range added or
/// taken out (`op`): a server that reserves ports for other software keeps every one of them.
fn reserved_union(op: &str) -> String {
    let (lo, hi) = (
        atlas_host::crew::spawn::layout::GUARD_PORTS.start(),
        atlas_host::crew::spawn::layout::GUARD_PORTS.end(),
    );
    format!(
        "cur=$(cat {RESERVED_PROC} 2>/dev/null || true); new=$(printf '%s\\n' \"$cur\" | awk -v op={op} -v lo={lo} -v hi={hi} '{RESERVED_AWK}')"
    )
}

/// Shell that keeps the capture proxy's ports out of the ephemeral range, now and after a reboot, **without dropping the
/// ports the server already reserves**: the file holds what the kernel reserves now plus the proxy's range (deduplicated,
/// ranges merged), and the same value is applied at once. Applying is best effort (a container cannot write the kernel's
/// settings) and says so when it fails.
pub fn reserve_ports_step() -> String {
    let union = reserved_union("add");
    format!(
        "{union}; sudo install -d -m 0755 /etc/sysctl.d && printf '%s\\n' '# Atlas Crew: the capture proxy listens on these loopback ports (hostd holds them), so the kernel must not give them to connections. The ports the server reserved for other software are kept here too.' \"net.ipv4.ip_local_reserved_ports = $new\" | sudo tee {PORTS_SYSCTL_FILE} >/dev/null \\
&& {{ sudo sysctl -w \"net.ipv4.ip_local_reserved_ports=$new\" >/dev/null || echo 'could not apply net.ipv4.ip_local_reserved_ports now: it applies at the next boot' >&2; }}"
    )
}

/// What `atlas crew uninstall` runs to give the proxy's range back to the kernel: the ports reserved now, without ours,
/// are applied again (every other one stays), and the file that held them is removed by the caller.
fn release_ports_step() -> String {
    let union = reserved_union("remove");
    format!(
        "{union}; sudo sysctl -w \"net.ipv4.ip_local_reserved_ports=$new\" >/dev/null 2>&1 || true"
    )
}

/// `atlas-crew-egress.service`: loads the egress rules at boot, before anything can start a crewmate.
/// The provisioning service rewrites [`EGRESS_FILE`] whenever a user comes or goes; this only replays it.
/// `PartOf=`/`After=nftables.service`: a restart of nftables (Debian's `/etc/nftables.conf` begins with
/// `flush ruleset`) removes the table, and this restarts with it and loads it again (security review 4, S-C); the
/// spawn helper also refuses to start anyone while the table is missing. A *reload* of nftables flushes the ruleset
/// the same way, and `PartOf=` does not carry it: `ReloadPropagatedFrom=` does, and `ExecReload` loads the table
/// again (security review 5, S-1).
pub fn egress_unit() -> String {
    format!(
        "[Unit]\n\
Description=Atlas Crew egress rules for crewmate users\n\
After=network-pre.target nftables.service\n\
PartOf=nftables.service\n\
ReloadPropagatedFrom=nftables.service\n\
Before=network.target\n\
ConditionPathExists={EGRESS_FILE}\n\
[Service]\n\
Type=oneshot\n\
RemainAfterExit=yes\n\
ExecStart=/usr/sbin/nft -f {EGRESS_FILE}\n\
ExecReload=/usr/sbin/nft -f {EGRESS_FILE}\n\
[Install]\n\
WantedBy=multi-user.target\n"
    )
}

/// `atlas-crew-net.service`: loads the namespace mode's rules at boot, before the network is up, like [`egress_unit`]. It does not
/// know Docker: ordering it after `docker.service` while it is `Before=network.target` would be a cycle (Docker starts after
/// `network-online.target`), and systemd would drop one of the two jobs at boot.
///
/// - `ConditionPathExists`: nothing to load on a server that does not run crewmates in namespaces.
/// - `PartOf=`/`ReloadPropagatedFrom=nftables.service`: as [`egress_unit`], a flush of the ruleset loads the table again.
pub fn net_unit() -> String {
    format!(
        "[Unit]\n\
Description=Atlas Crew network rules for crewmate namespaces\n\
After=network-pre.target nftables.service\n\
PartOf=nftables.service\n\
ReloadPropagatedFrom=nftables.service\n\
Before=network.target\n\
ConditionPathExists={NET_RULES_FILE}\n\
[Service]\n\
Type=oneshot\n\
RemainAfterExit=yes\n\
ExecStart=/usr/sbin/nft -f {NET_RULES_FILE}\n\
ExecReload=/usr/sbin/nft -f {NET_RULES_FILE}\n\
[Install]\n\
WantedBy=multi-user.target\n"
    )
}

/// `atlas-crew-net-docker.service`: makes room for the crewmates' namespaces in Docker's firewall, after Docker has made its.
///
/// Docker's `FORWARD` chain has policy drop, and a drop in any base chain is final, so what the `inet atlas_crew_net` table lets
/// through is dropped again unless Docker's documented extension chain, `DOCKER-USER`, accepts it. It accepts only what our chains
/// marked ([`NET_MARK`], a connection mark they set on every flow they accept) on a crewmate's interface, so with our table
/// gone nothing carries the mark and Docker's own drop applies. The rules are inserted when the chain exists and only if they
/// are not there (`-C`). `PartOf=`/`WantedBy=docker.service`: a restart of Docker (which rebuilds its chains) runs this again.
pub fn net_docker_unit() -> String {
    let ipt = net_docker_script();
    format!(
        "[Unit]\n\
Description=Atlas Crew accepts in Docker's firewall for crewmate namespaces\n\
After=docker.service\n\
PartOf=docker.service\n\
ConditionPathExists={NET_RULES_FILE}\n\
[Service]\n\
Type=oneshot\n\
RemainAfterExit=yes\n\
ExecStart=-/bin/sh -c '{ipt}'\n\
[Install]\n\
WantedBy=docker.service\n"
    )
}

/// The shell of [`net_docker_unit`].
fn net_docker_script() -> String {
    format!(
        "iptables -w 5 -S DOCKER-USER >/dev/null 2>&1 || exit 0; \
for d in -i -o; do iptables -w 5 -C DOCKER-USER $d {HOST_IF_PREFIX}+ -m connmark --mark {NET_MARK} -j ACCEPT 2>/dev/null || iptables -w 5 -I DOCKER-USER 1 $d {HOST_IF_PREFIX}+ -m connmark --mark {NET_MARK} -j ACCEPT; done"
    )
}

/// Why a script was not built: the user is not an `atlas-cm-<12 hex>` name. Everything below
/// interpolates it into shell, so it is checked with the helper's own rule first.
#[derive(Debug, PartialEq, Eq)]
pub struct BadUser(pub String);

fn slug(user: &str) -> Result<&str, BadUser> {
    slug_of(user).map_err(|_| BadUser(user.chars().take(64).collect()))
}

/// Steps, in order, that prepare a server for per-crewmate users: the crew home closed to every
/// other user, the parent of the crewmates' directories (traversable by all, listable by none, so
/// a crewmate can reach only its own directory by name), the two units, and the socket started.
/// `unit_tee` runs the install of one unit file; the caller supplies the contents (see
/// [`socket_unit`], [`service_unit`]) on stdin for each.
pub fn install_steps(a: &Account) -> Vec<String> {
    vec![
        // The crew home held every crewmate's data when they all shared one user; with one user per
        // crewmate it must not be traversable by them. `useradd --create-home` leaves it 0755.
        format!("sudo chmod 0700 '{}'", a.home),
        format!("sudo install -d -m 0711 -o root -g root '{CM_ROOT}'"),
    ]
}

pub fn unit_files(a: &Account) -> [(String, String); 7] {
    let f = |name: &str, body: String| (format!("/etc/systemd/system/{name}"), body);
    [
        f(&format!("{SPAWN_UNIT}.socket"), socket_unit(a)),
        f(&format!("{SPAWN_UNIT}.service"), service_unit()),
        f(
            &format!("{PROVISION_UNIT}.socket"),
            provision_socket_unit(a),
        ),
        f(
            &format!("{PROVISION_UNIT}.service"),
            provision_service_unit(),
        ),
        f(&format!("{EGRESS_UNIT}.service"), egress_unit()),
        f(&format!("{NET_UNIT}.service"), net_unit()),
        f(&format!("{NET_DOCKER_UNIT}.service"), net_docker_unit()),
    ]
}

/// Steps that start the helpers after their units are written. The sockets are enabled, never the
/// services: systemd starts a service on the first connection (a service that is already running is
/// `try-restart`ed, so it picks up a rewritten unit). The egress oneshot is enabled and only
/// replays a rules file the provisioning service has written (`ConditionPathExists`).
pub fn start_steps() -> Vec<String> {
    let mut v = vec!["sudo systemctl daemon-reload".to_string()];
    for u in [SPAWN_UNIT, PROVISION_UNIT] {
        v.push(format!("sudo systemctl enable {u}.socket"));
    }
    v.push(format!(
        "sudo systemctl enable {EGRESS_UNIT}.service {NET_UNIT}.service {NET_DOCKER_UNIT}.service"
    ));
    // `restart` so a re-install over running helpers picks up new units; agents survive it
    // (`KillMode=process`).
    for u in [SPAWN_UNIT, PROVISION_UNIT] {
        v.push(format!("sudo systemctl restart {u}.socket"));
    }
    // systemd makes /run/atlas-crew root:root with the unit's DirectoryMode and leaves an existing one as it
    // is: a server installed with the old 0750 would keep hostd from seeing the sockets until its next boot.
    v.push("sudo chmod 0755 /run/atlas-crew".to_string());
    // Restarting a socket leaves a running service alone, so a re-install would keep the old helper (and
    // its old unit: no cgroup delegation, no memory cap, #296). `try-restart` is a no-op for a service that
    // is not running (a fresh install: the socket starts it on the first connection); agents survive it.
    v.push(format!("sudo systemctl try-restart {SPAWN_UNIT}.service"));
    // The same for the provisioning service, which also holds code hostd depends on (the egress rules, #693): a
    // re-install over a running one would keep the old process until it died, and hostd would ask it for what it
    // does not know. Nothing of a crewmate runs in it.
    v.push(format!(
        "sudo systemctl try-restart {PROVISION_UNIT}.service"
    ));
    v
}

/// The two units of the containers helper, written only on a server installed with `--containers` ([`ContainersMode`]).
pub fn containers_unit_files(a: &Account) -> [(String, String); 2] {
    let f = |name: &str, body: String| (format!("/etc/systemd/system/{name}"), body);
    [
        f(
            &format!("{CONTAINERS_UNIT}.socket"),
            containers_socket_unit(a),
        ),
        f(
            &format!("{CONTAINERS_UNIT}.service"),
            containers_service_unit(),
        ),
    ]
}

/// Shell that says, before anything is written, what `--containers` needs and the server does not have, all at once, and
/// exits non-zero then. It changes nothing.
///
/// - the packages: `uidmap` (`newuidmap`, `newgidmap`), rootless Docker (`dockerd-rootless.sh` and `rootlesskit`, from
///   `docker-ce-rootless-extras`) and a `docker` CLI with its compose plugin;
/// - `kernel.yama.ptrace_scope` of 1 or more: the daemon's tree runs without `no_new_privs` (`newuidmap` needs that), so a
///   crewmate's process could otherwise `ptrace` another of its own user and be it;
/// - user namespaces for an unprivileged user, which is a setting of the whole server, never of one program: on Ubuntu 23.10 and
///   later `kernel.apparmor_restrict_unprivileged_userns=1` needs a profile that lets `/usr/bin/rootlesskit` create them
///   (the `rootlesskit` profile of the `apparmor` package, or one of the admin's own), on Debian 12 `kernel.unprivileged_userns_clone`
///   must be 1. This install changes neither; it says which one is missing.
pub fn containers_check_script(subid_base: Option<u32>) -> String {
    containers_check_script_at(
        subid_base,
        &AccountFiles {
            net_state: NET_STATE_FILE,
            nsswitch: "/etc/nsswitch.conf",
            passwd: "/etc/passwd",
            group: "/etc/group",
            userdb: &USERDB_DIRS,
        },
    )
}

/// The files the pre-flight reads: the namespace state, what `nsswitch.conf` names, the compat files and the userdb directories.
struct AccountFiles<'a> {
    net_state: &'a str,
    nsswitch: &'a str,
    passwd: &'a str,
    group: &'a str,
    userdb: &'a [&'a str],
}

/// [`containers_check_script`] reading the files at the given paths (a test's own files).
fn containers_check_script_at(subid_base: Option<u32>, files: &AccountFiles) -> String {
    let AccountFiles {
        net_state,
        nsswitch,
        passwd,
        group,
        userdb,
    } = files;
    let mut sh = String::from(
        "bad=0; need() { echo \"containers: $1\" >&2; bad=1; }; fail() { need \"$1\"; }; \
command -v newuidmap >/dev/null 2>&1 && command -v newgidmap >/dev/null 2>&1 || need 'newuidmap and newgidmap are missing (apt install uidmap)'; \
command -v dockerd-rootless.sh >/dev/null 2>&1 && command -v rootlesskit >/dev/null 2>&1 || need 'rootless Docker is missing: dockerd-rootless.sh and rootlesskit (apt install docker-ce-rootless-extras, from Docker apt repository)'; \
command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1 || need 'the docker CLI with the compose plugin is missing (apt install docker-ce-cli docker-compose-plugin)'; \
command -v dpkg-statoverride >/dev/null 2>&1 || need 'dpkg-statoverride is missing: --containers restricts rootlesskit to one group with it, on a dpkg-based server'; \
[ \"$(cat /proc/sys/kernel/yama/ptrace_scope 2>/dev/null || echo 0)\" -ge 1 ] || need 'kernel.yama.ptrace_scope is 0: set it to 1 or more (sysctl -w kernel.yama.ptrace_scope=1 and a file in /etc/sysctl.d) before containers, whose daemon tree has no no_new_privs'; \
if [ \"$(sysctl -n kernel.apparmor_restrict_unprivileged_userns 2>/dev/null)\" = 1 ]; then ls /etc/apparmor.d/*rootlesskit* >/dev/null 2>&1 || need 'kernel.apparmor_restrict_unprivileged_userns is 1 and there is no AppArmor profile for /usr/bin/rootlesskit that allows userns: install one (it applies to the whole server), then run this again'; fi; \
[ \"$(sysctl -n kernel.unprivileged_userns_clone 2>/dev/null || echo 1)\" = 1 ] || need 'kernel.unprivileged_userns_clone is 0: set it to 1 (it applies to the whole server) before containers'; \
",
    );
    // What the server decides later, checked now so that a refused install changes nothing: the base against the ranges that
    // already exist, and the accounts a file cannot list. The base the server has recorded stands when none is given.
    let local = LOCAL_ACCOUNT_SOURCES.join("|");
    sh.push_str(&format!(
        "nj=$(sudo cat {net_state} 2>/dev/null); stored=$(printf '%s\\n' \"$nj\" | sed -n 's/.*\"subid_base\": *\\([0-9][0-9]*\\).*/\\1/p' | head -n 1); "
    ));
    match subid_base {
        Some(base) => sh.push_str(&format!(
            "cur=${{stored:-{SUBID_BASE}}}; if [ \"$cur\" != {base} ] && printf '%s\\n' \"$nj\" | grep -Eq '\"subid_ranges\": *\\{{ *$'; then need \"crewmates already have subuid ranges from $cur: --subid-base {base} cannot move them\"; fi; "
        )),
        // The same three questions as the provisioning service's `netns::unlisted_accounts`, about the same files: a source other
        // than the local ones, `compat` with a `+` line (NIS), a systemd userdb record (not parsed: any one needs the base).
        None => {
            let userdb_dirs = userdb.join(" ");
            let record = format!(
                "({})$",
                USERDB_SUFFIXES.map(|s| s.replace('.', "\\.")).join("|")
            );
            sh.push_str(&format!(
                "if [ -z \"$stored\" ]; then srcs=$(grep -E '^(passwd|group):' {nsswitch} 2>/dev/null | sed 's/#.*//; s/^[a-z]*://; s/\\[[^]]*\\]//g' | tr ' \\t' '\\n\\n'); \
other=$(printf '%s\\n' \"$srcs\" | grep -Ev '^({local})?$' | head -n 1); \
if [ -n \"$other\" ]; then need \"accounts come from a source other than files ($other in {nsswitch}), whose ids cannot be proved free of the default subuid base: pass --subid-base <N>, a multiple of 65536 below 2147483648 that lies outside its id ranges\"; fi; \
if printf '%s\\n' \"$srcs\" | grep -qx {COMPAT_SOURCE} && grep -qs '^+' {passwd} {group}; then need \"accounts come from NIS ({COMPAT_SOURCE} in {nsswitch}, and a line starting with + in {passwd} or {group}), whose ids cannot be proved free of the default subuid base: pass --subid-base <N>, a multiple of 65536 below 2147483648 that lies outside its id ranges\"; fi; \
for d in {userdb_dirs}; do if sudo ls -A \"$d\" 2>/dev/null | grep -Eq '{record}'; then need \"accounts come from systemd userdb records ($d), whose ids cannot be proved free of the default subuid base: pass --subid-base <N>, a multiple of 65536 below 2147483648 that lies outside its id ranges\"; break; fi; done; fi; "
            ));
        }
    }
    sh.push_str(&containers_group_checks());
    sh.push_str("exit $bad");
    sh
}

/// What the group step would refuse, read only, calling `fail "<why>"` for each: a group of [`CONTAINERS_GROUP`]'s name that has
/// members (supplementary, or by primary gid: it would give them `rootlesskit`) and an override on a `rootlesskit` that someone
/// else made. Sets `g` and `all`, the group and the `rootlesskit` paths the step restricts. Part of the pre-flight, so a refused
/// install has changed nothing, and of the step itself, which is the one that must not trust the pre-flight to have run (a refresh).
fn containers_group_checks() -> String {
    format!(
        "g={CONTAINERS_GROUP}; if getent group $g >/dev/null; then gid=$(getent group $g | cut -d: -f3); [ -z \"$(getent group $g | cut -d: -f4)\" ] && [ -z \"$(getent passwd | awk -F: -v g=\"$gid\" '$4==g {{print $1}}')\" ] || fail \"the group $g exists and has members (or accounts with it as their primary group): not reusing it\"; fi; \
all=/usr/bin/rootlesskit; for d in /usr/local/bin /usr/bin /usr/sbin /bin /sbin; do [ -e $d/rootlesskit ] && all=\"$all $(readlink -f $d/rootlesskit)\"; done; \
[ -n \"$(command -v rootlesskit)\" ] && all=\"$all $(readlink -f \"$(command -v rootlesskit)\")\"; \
for rk in $(printf '%s\\n' $all | sort -u); do cur=$(dpkg-statoverride --list \"$rk\" 2>/dev/null); \
if [ -n \"$cur\" ] && [ \"$cur\" != \"root $g 750 $rk\" ]; then fail \"$rk has a dpkg-statoverride already ($cur): not replacing it\"; fi; done; "
    )
}

/// The read-only checks of [`containers_group_step`] alone, for a refresh (which has no other pre-flight): nothing is changed
/// when one fails.
pub fn containers_group_check_script() -> String {
    format!(
        "bad=0; fail() {{ echo \"containers: $1\" >&2; bad=1; }}; {}exit $bad",
        containers_group_checks()
    )
}

/// Shell that restricts `rootlesskit` to the group only a daemon's tree has ([`CONTAINERS_GROUP`]): the group, and a
/// `dpkg-statoverride` of `root:<group> 0750` on **every** `rootlesskit` the daemon's `PATH` can find (the `PATH` of
/// `containers::DAEMON_PATH`) and always on `/usr/bin/rootlesskit`: the AppArmor profile that allows user namespaces attaches by
/// that path, so a second, unrestricted copy elsewhere, or the profile's path left at 0755, would be the way round the group. An
/// override someone else made for a file is never replaced (the step says so and fails), and a group of that name that already
/// has members, supplementary or by primary gid, is refused: it would give them `rootlesskit`. Those refusals come first, before
/// anything is changed ([`containers_group_checks`]; the pre-flight asked already, this asks again where it was not run).
pub fn containers_group_step() -> String {
    format!(
        "fail() {{ echo \"$1\" >&2; exit 1; }}; {}\
getent group $g >/dev/null || sudo groupadd --system $g || exit 1; \
for rk in $(printf '%s\\n' $all | sort -u); do cur=$(dpkg-statoverride --list \"$rk\" 2>/dev/null); \
if [ -z \"$cur\" ]; then if [ -e \"$rk\" ]; then sudo dpkg-statoverride --update --add root $g 0750 \"$rk\" || exit 1; else sudo dpkg-statoverride --add root $g 0750 \"$rk\" || exit 1; fi; fi; done",
        containers_group_checks()
    )
}

/// What `uninstall` runs to take the group restriction off `rootlesskit` again: only an override that names our group, the binary
/// back to `root:root 0755`, then the group.
pub fn containers_group_removal() -> String {
    format!(
        "for rk in $(dpkg-statoverride --list 2>/dev/null | awk '$1==\"root\" && $2==\"{CONTAINERS_GROUP}\" {{print $4}}'); do \
sudo dpkg-statoverride --remove \"$rk\" 2>/dev/null; sudo chown root:root \"$rk\" 2>/dev/null; sudo chmod 0755 \"$rk\" 2>/dev/null; done; \
sudo groupdel {CONTAINERS_GROUP} 2>/dev/null || true"
    )
}

/// Steps that start the containers helper after its units are written: the socket is enabled (never the service) and the
/// service, when it runs, picks up a rewritten unit. Run after [`start_steps`] (which reloads systemd).
pub fn containers_start_steps() -> Vec<String> {
    vec![
        format!("sudo systemctl enable {CONTAINERS_UNIT}.socket"),
        format!("sudo systemctl restart {CONTAINERS_UNIT}.socket"),
        // The directory systemd makes for the sockets is the one `start_steps` opens; a first container socket changes nothing there.
        format!("sudo systemctl try-restart {CONTAINERS_UNIT}.service"),
    ]
}

/// Shell that brings one crewmate under isolation, idempotently: its Linux user and its directories, made
/// by `atlas crew-spawn --provision-user`, which runs the plan the provisioning service runs for every
/// task (`atlas_host::crew::spawn::provision`). One code path, so the installer cannot drift from the
/// service, and what the service does with a link planted in a crewmate's directory (refuse it, never
/// chown or chmod through it) is what the installer does too. The layout is that module's.
///
/// `useradd --system` allocates from the system uid range (about 900 accounts): a failure there
/// is printed as such, and the script exits non-zero.
pub fn provision_script(a: &Account, user: &str) -> Result<String, BadUser> {
    slug(user)?;
    Ok(format!(
        "set -e; \
sudo {INSTALL_DIR}/atlas crew-spawn --provision-user {user} {crew} \
|| {{ echo 'could not provision {user}: out of system user ids? (useradd --system has about 900)' >&2; exit 1; }}",
        crew = a.user
    ))
}

/// Shell that removes the helper and every crewmate user, for `atlas crew uninstall`. Runs before
/// the crew user is deleted. `KillMode=process` means stopping the helper leaves the agents it
/// started alive, so every `atlas-cm-*` user's processes are killed explicitly first.
pub fn uninstall_script() -> String {
    let release = release_ports_step();
    let net_down = net_down_step();
    // A container's processes run as ids of the crewmate's subuid range, not as the crewmate: they are in the crewmate's cgroup
    // leaf (ended by `cgroup.kill`, which a kernel before 5.14 lacks) and, for what left it, in the range `/etc/subuid` names.
    let kill_leaves = format!(
        "for k in /sys/fs/cgroup/system.slice/{SPAWN_UNIT}.service/cm-*/cgroup.kill /sys/fs/cgroup/system.slice/{CONTAINERS_UNIT}.service/cm-*/cgroup.kill; do [ -e \"$k\" ] && echo 1 | sudo tee \"$k\" >/dev/null 2>&1; done"
    );
    let containers_group = containers_group_removal();
    let kill_range = "r=$(awk -F: -v u=\"$u\" '$1==u{print $2\" \"$3; exit}' /etc/subuid 2>/dev/null); \
if [ -n \"$r\" ]; then set -- $r; ps -eo pid=,uid= | awk -v s=\"$1\" -v e=$(($1+$2)) '$2>=s && $2<e{print $1}' | xargs -r sudo kill -KILL 2>/dev/null; fi;";
    let containers_down = format!(
        "{}; sudo rm -f {ENGINES_DIR}/docker",
        legacy_userns_cleanup()
    );
    format!(
        "{kill_leaves}; for u in $(getent passwd | cut -d: -f1 | grep -E '^{USER_PREFIX}[0-9a-f]{{12}}$'); do \
{kill_range} \
sudo pkill -KILL -u \"$u\" 2>/dev/null || true; sudo userdel \"$u\" 2>/dev/null || true; done; \
sudo systemctl stop {SPAWN_UNIT}.socket {SPAWN_UNIT}.service {PROVISION_UNIT}.socket {PROVISION_UNIT}.service {EGRESS_UNIT}.service {NET_UNIT}.service {NET_DOCKER_UNIT}.service 2>/dev/null || true; \
sudo systemctl disable {SPAWN_UNIT}.socket {PROVISION_UNIT}.socket {EGRESS_UNIT}.service {NET_UNIT}.service {NET_DOCKER_UNIT}.service 2>/dev/null || true; \
sudo systemctl stop {CONTAINERS_UNIT}.socket {CONTAINERS_UNIT}.service 2>/dev/null || true; \
sudo systemctl disable {CONTAINERS_UNIT}.socket 2>/dev/null || true; \
sudo nft delete table inet atlas_crew 2>/dev/null || true; \
{net_down}; \
{release}; \
sudo rm -f /etc/systemd/system/{SPAWN_UNIT}.socket /etc/systemd/system/{SPAWN_UNIT}.service \
/etc/systemd/system/{PROVISION_UNIT}.socket /etc/systemd/system/{PROVISION_UNIT}.service \
/etc/systemd/system/{EGRESS_UNIT}.service /etc/systemd/system/{NET_UNIT}.service /etc/systemd/system/{NET_DOCKER_UNIT}.service {EGRESS_FILE} {PORTS_SYSCTL_FILE} {NET_RULES_FILE} {NET_STATE_FILE} {FORWARD_SYSCTL_FILE}; \
sudo rm -f /etc/systemd/system/{CONTAINERS_UNIT}.socket /etc/systemd/system/{CONTAINERS_UNIT}.service; \
{containers_group}; \
{containers_down}; \
sudo rm -rf {CM_ROOT} /etc/atlas-crew /run/atlas-crew; \
sudo systemctl daemon-reload 2>/dev/null || true"
    )
}

/// What a build that offered `--containers` left on a server: the AppArmor profile that let `rootlesskit` create user namespaces
/// (unloaded, then removed) and the sysctl file that allowed them to every local user. Run by install, update and uninstall, so a
/// server that kept them does not keep that exposure. (The running sysctl stays as it is until the next boot: it may have been
/// the admin's own choice too.)
pub fn legacy_userns_cleanup() -> String {
    "sudo apparmor_parser -R /etc/apparmor.d/atlas-crew-rootlesskit 2>/dev/null || true; \
sudo rm -f /etc/apparmor.d/atlas-crew-rootlesskit /etc/sysctl.d/61-atlas-crew-userns.conf"
        .to_string()
}

/// Shell that takes the namespace mode off a server: the tables, every crewmate's veth (its namespace goes with the last
/// process in it, which `pkill` ended above, and with the stored descriptor when the provisioning service stops), and the two
/// accepts in Docker's `DOCKER-USER`. Each part is best effort: a server that never ran namespace mode has none of it.
pub fn net_down_step() -> String {
    format!(
        "sudo nft delete table inet {NET_TABLE} 2>/dev/null || true; sudo nft delete table ip {NAT_TABLE} 2>/dev/null || true; \
for l in $(ls /sys/class/net 2>/dev/null | grep '^{HOST_IF_PREFIX}'); do sudo ip link del \"$l\" 2>/dev/null || true; done; \
for d in -i -o; do sudo iptables -w 5 -D DOCKER-USER $d {HOST_IF_PREFIX}+ -m connmark --mark {NET_MARK} -j ACCEPT 2>/dev/null || true; done"
    )
}

/// Where system-wide engines live: the helper looks here first (`exec::ENGINE_DIRS`), so a binary
/// linked into [`ENGINES_DIR`] is the one every crewmate runs.
pub const ENGINES_DIR: &str = "/usr/local/lib/atlas-crew/engines";
/// `$HOME` of the engine installers: they write their trees under it (`.claude`, `.bun`, ...), readable
/// by every crewmate user. Not a crewmate's home and not the crew user's: nobody's sign-in lives here.
pub const ENGINE_HOME: &str = "/usr/local/lib/atlas-crew/engine-home";

/// The `docker` every crewmate finds first is the same link (`atlas_host::crew::docker_shim`): the real `docker` for a crewmate whose
/// owner turned containers on, a clear error and a notice to the owner for any other. It follows [`gh_shim_step`].
///
/// The `gh` every crewmate finds first: a link to the `atlas` binary in the helper's engine directory (the helper pins
/// its `PATH`, so this is the one place a root-owned name can win over `/usr/bin/gh`). `atlas` run as `gh` asks hostd for
/// an installation token of the GitHub App for the repo the command targets and runs the real `gh` with it
/// (`atlas_host::crew::gh_shim`); with no app it runs the real `gh` untouched. The link follows `atlas crew update`
/// (it names the path, not the file).
pub fn gh_shim_step() -> String {
    format!(
        "sudo install -d -m 0755 {ENGINES_DIR} && sudo ln -sfn {INSTALL_DIR}/atlas {ENGINES_DIR}/gh && sudo ln -sfn {INSTALL_DIR}/atlas {ENGINES_DIR}/docker"
    )
}

/// Where each installer puts its binary under its `$HOME`, in the order they are tried.
const BIN_DIRS: [&str; 5] = [
    ".local/bin",
    ".bun/bin",
    ".opencode/bin",
    ".npm-global/bin",
    ".omp/bin",
];

/// Shell that installs engine `agent` system-wide: the official installer, run as root with
/// [`ENGINE_HOME`] as `$HOME`, then its binary linked into [`ENGINES_DIR`] and the tree made readable
/// and executable for every user. `None` for a name that is not an engine.
///
/// The install command is the one `atlas crew login` has always printed (`install` in `data/agents.json`): the
/// vendor's own line, so an upgrade of the engine is the vendor's concern, not ours.
pub fn engine_install_script(agent: &str, install_cmd: &str) -> Option<String> {
    let bin = atlas_core::agents::get(agent)?.bin.as_str();
    // `bin` comes from the agent table, `install_cmd` from the CLI's own hints: neither is user input.
    let search = BIN_DIRS
        .iter()
        .map(|d| format!("{ENGINE_HOME}/{d}/{bin}"))
        .collect::<Vec<_>>()
        .join(" ");
    // `CLAUDE_INSTALL_ALLOW_SUDO`: claude.ai/install.sh refuses to run under sudo from a user's shell
    // (`SUDO_USER` set), because sudo usually leaves `$HOME` at root's home. Here `$HOME` is set to
    // [`ENGINE_HOME`] on purpose, which is the case its guard does not cover; without it every
    // `atlas crew install` failed on a real server (the review of #223 caught it; the fake installers now
    // mirror the vendor's check).
    Some(format!(
        "set -e; sudo install -d -m 0755 {ENGINE_HOME} {ENGINES_DIR}; \
sudo env HOME={ENGINE_HOME} npm_config_prefix={ENGINE_HOME}/.npm-global CLAUDE_INSTALL_ALLOW_SUDO=1 sh -c '{cmd}'; \
found=''; for p in {search}; do [ -x \"$p\" ] && found=$p && break; done; \
[ -n \"$found\" ] || {{ echo 'installed {bin} but could not find its binary under {ENGINE_HOME}' >&2; exit 1; }}; \
sudo ln -sfn \"$found\" {ENGINES_DIR}/{bin}; \
sudo chmod -R a+rX {ENGINE_HOME}",
        cmd = install_cmd.replace('\'', "'\\''")
    ))
}

/// The one rule for "a crewmate of this server", used by the install (which crewmates to bring under isolation) and by
/// uninstall (how many it is about to delete): a directory of `<home>/.atlas/crew/` (or the pre-rename `bots/`) that holds a
/// `crewmate.json`. Not every directory there is one: the store keeps hostd's policy files in `crew/policy/`, which exists
/// as soon as one crewmate's policy is written. Free of quotes, so it runs inside `sh -c '...'`; a name with a space is not a
/// crewmate's (ids are UUIDs) and falls out of the test.
fn crewmate_dirs_loop(home: &str) -> String {
    format!(
        "for d in {home}/.atlas/crew/*/ {home}/.atlas/bots/*/; do [ -f $d/crewmate.json ] && basename $d; done 2>/dev/null"
    )
}

/// The only shape [`atlas_host::crew::spawn::validate::user_for`] accepts for a crewmate's id.
const UUID_FILTER: &str =
    "grep -E '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'";

/// Shell that prints the id of every crewmate the crew user has (one per line): [`crewmate_dirs_loop`] whose name is a
/// lowercase UUID.
pub fn list_crewmates_script(a: &Account) -> String {
    format!("{} | {UUID_FILTER} || true", crewmate_dirs_loop(&a.home))
}

/// Shell that prints how many crewmates the crew home `$h` holds (the same rule as [`list_crewmates_script`]). Through sudo:
/// the crew home is private to the crew user once crewmates are isolated.
pub fn count_crewmates_script() -> String {
    format!(
        "sudo -n env H=$h sh -c '{}' | {UUID_FILTER} | wc -l | tr -d ' '",
        crewmate_dirs_loop("$H")
    )
}

/// The user of crewmate `id` and the shell that brings it under isolation: provisioning, and moving
/// what was in the crew home. `None` when `id` is not a crewmate id.
///
/// Nothing is deleted: memory is copied by hostd on the crewmate's first task (it keeps the old file as
/// `memory.md.pre-isolation`), and an old checkout is renamed `work.pre-isolation` (it was a git worktree
/// of a clone in the crew home, which the crewmate's user cannot read; the next task makes a fresh clone).
pub fn migrate_script(a: &Account, id: &str) -> Option<String> {
    let user = atlas_host::crew::spawn::validate::user_for(id)?;
    let prov = provision_script(a, &user).ok()?;
    let crew_dir = format!("{}/.atlas/crew/{id}", a.home);
    Some(format!(
        "{prov}; \
if [ -d {crew_dir}/work ]; then sudo mv -T {crew_dir}/work {crew_dir}/work.pre-isolation; fi"
    ))
}

/// The line `atlas crew install` prints after a migration, naming what changed for each crewmate.
pub fn migration_notice(migrated: usize) -> Option<String> {
    (migrated > 0).then(|| atlas_i18n::t!("cmd_crew_migration_notice", count = migrated))
}

/// One thing the installer does for isolation, in the order it must happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Run this shell on the server.
    Run(String),
    /// Write the systemd unit `file` with `contents` ([`super::layout::write_unit_script`]).
    Write { file: String, contents: String },
    /// Install engine `agent` system-wide with `script` ([`engine_install_script`]). Unlike every other
    /// action a failure here does not fail the install: an engine needs the vendor's site and, for codex,
    /// npm, which a plain server does not have, and the server works without it. The caller says which
    /// engine is missing and `line`, the vendor's install line.
    Engine {
        agent: String,
        line: String,
        script: String,
    },
}

/// Every action `atlas crew install` takes to put a server under isolation, in order, for the
/// crewmates `ids` that already exist and the engines `engines` (`(agent, install command)`).
///
/// The order is the contract: the crew home is closed (0700) and the crewmates' parent opened **before**
/// the helpers exist; the units are written before they are started; existing crewmates get their
/// users **before** hostd restarts (the caller restarts it last, so it sees the socket and the users).
#[cfg(test)]
pub fn install_actions(a: &Account, ids: &[String], engines: &[(&str, &str)]) -> Vec<Action> {
    install_actions_with(a, ids, engines, &NetOpts::default())
}

/// What `atlas crew install` was told about crewmates' networks and containers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetOpts {
    /// `--net-prefix`: the block of addresses for the crewmates (default `198.18.0.0/15`).
    pub prefix: Option<String>,
    /// `--no-namespaces`: keep crewmates on the host's loopback, as before.
    pub off: bool,
    /// The containers helper: [`ContainersMode`].
    pub containers: ContainersMode,
    /// `--subid-base`: the first id of the block the crewmates' subuid ranges come from; required where a directory service
    /// (SSSD, winbind, LDAP) supplies accounts, whose ids cannot be proved free of the default.
    pub subid_base: Option<u32>,
}

/// A `--subid-base`: decimal, or hexadecimal with `0x`; a multiple of 65536 from `0x01000000` below 2^31.
pub fn parse_subid_base(text: &str) -> Result<u32, String> {
    let t = text.trim();
    let n = match t.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16),
        None => t.parse(),
    }
    .map_err(|e| format!("{text:?} is not a number: {e}"))?;
    atlas_host::crew::spawn::layout::check_subid_base(n)?;
    Ok(n)
}

/// What the install does about the containers helper (`atlas-crew-containers`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ContainersMode {
    /// A server that never had it: nothing is written, started or changed for it.
    #[default]
    Off,
    /// `--containers`: its checks passed; the group, the units and the socket are installed.
    Install,
    /// An install that did not say `--containers` on a server that has the unit already: it is rewritten and restarted with the
    /// binary it runs (its text is part of this build), its checks and group are kept as they were.
    Refresh,
}

/// Shell that decides, on the server, whether crewmates run in network namespaces (`atlas crew-spawn --net-setup`: a real
/// self-test, see `netns::setup`) and records it. It uses the staged binary when there is one: the live one may be older
/// than the units just written. Prints what it decided; fails only for an address block that overlaps a route.
pub fn net_setup_step(o: &NetOpts) -> String {
    let mut args = String::from("--net-setup");
    if let Some(p) = &o.prefix {
        // Checked as an address block by the program; quoted here so it can never be more than one word.
        args.push_str(&format!(" --net-prefix '{}'", p.replace('\'', "")));
    }
    if o.off {
        args.push_str(" --net-off");
    }
    if let Some(b) = o.subid_base {
        args.push_str(&format!(" --subid-base {b}"));
    }
    format!(
        "b={INSTALL_DIR}/atlas; [ -x {INSTALL_DIR}/atlas.new ] && b={INSTALL_DIR}/atlas.new; sudo \"$b\" crew-spawn {args}"
    )
}

/// [`install_actions`] with the network options of this install.
pub fn install_actions_with(
    a: &Account,
    ids: &[String],
    engines: &[(&str, &str)],
    net: &NetOpts,
) -> Vec<Action> {
    let mut v: Vec<Action> = install_steps(a).into_iter().map(Action::Run).collect();
    for (file, contents) in unit_files(a) {
        v.push(Action::Write { file, contents });
    }
    // Before hostd starts: the capture proxy's ports are not handed out as ephemeral ones from here on.
    v.push(Action::Run(reserve_ports_step()));
    // The firewall's directory exists before the provisioning service's first rules file.
    v.push(Action::Run(format!(
        "sudo install -d -m 0755 -o root -g root {}",
        EGRESS_FILE.rsplit_once('/').map_or("/etc", |(d, _)| d)
    )));
    // The namespace mode is decided before the helpers start and before any crewmate is provisioned: both read what it records.
    v.push(Action::Run(net_setup_step(net)));
    v.push(Action::Run(legacy_userns_cleanup()));
    v.extend(start_steps().into_iter().map(Action::Run));
    if net.containers != ContainersMode::Off {
        // Also on a refresh: idempotent, and it covers a `rootlesskit` that appeared (or moved) since.
        v.push(Action::Run(containers_group_step()));
        for (file, contents) in containers_unit_files(a) {
            v.push(Action::Write { file, contents });
        }
        v.push(Action::Run("sudo systemctl daemon-reload".to_string()));
        v.extend(containers_start_steps().into_iter().map(Action::Run));
    }
    v.push(Action::Run(gh_shim_step()));
    for (agent, cmd) in engines {
        if let Some(script) = engine_install_script(agent, cmd) {
            v.push(Action::Engine {
                agent: (*agent).to_string(),
                line: (*cmd).to_string(),
                script,
            });
        }
    }
    for id in ids {
        if let Some(sh) = migrate_script(a, id) {
            v.push(Action::Run(sh));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::super::layout::{Probe, account};
    use super::*;

    fn acct() -> Account {
        account(Probe::default())
    }

    fn section<'a>(unit: &'a str, name: &str) -> &'a str {
        let rest = unit.split(&format!("[{name}]\n")).nth(1).unwrap();
        let end = rest.find("\n[").map_or(rest.len(), |i| i + 1);
        &rest[..end]
    }

    // Issue #200: only the crew user may reach the helper. SocketMode is what keeps every
    // crewmate user (a different uid, not in the group) from even connecting.
    #[test]
    fn the_socket_is_for_the_crew_group_only_and_never_world_accessible() {
        let u = socket_unit(&acct());
        let s = section(&u, "Socket");
        for want in [
            "ListenStream=/run/atlas-crew/spawn.sock\n",
            "SocketUser=root\n",
            "SocketGroup=atlas-crew\n",
            "SocketMode=0660\n",
            "DirectoryMode=0755\n",
        ] {
            assert!(s.contains(want), "missing {want:?} in {s}");
        }
        assert!(u.contains("WantedBy=sockets.target"));
        // A migrated server keeps its user, and the group follows it.
        let old = socket_unit(&account(Probe {
            legacy_user: true,
            ..Probe::default()
        }));
        assert!(old.contains("SocketGroup=atlas-bot\n"));
    }

    // Incident (found by the real-systemd end-to-end test): systemd creates /run/atlas-crew as root:root with
    // DirectoryMode, never as the socket's group. With 0750 the crew user (not root, not in root's group)
    // could not even stat the socket, so hostd saw "no helper" and every crewmate on every real server ran
    // unisolated as the crew user, silently. The directory must be enterable by "other"; who may CONNECT is
    // the socket's own mode (0660, group = crew user), which stays closed. A server installed before the fix
    // has the directory at 0750 until it is rebooted, so the install also fixes it in place.
    #[test]
    fn the_sockets_directory_can_be_entered_by_the_crew_user_who_is_neither_root_nor_in_its_group()
    {
        for unit in [socket_unit(&acct()), provision_socket_unit(&acct())] {
            let s = section(&unit, "Socket");
            let mode = s
                .lines()
                .find_map(|l| l.strip_prefix("DirectoryMode="))
                .map(|m| u32::from_str_radix(m, 8).unwrap())
                .expect("DirectoryMode is set");
            assert!(
                mode & 0o001 != 0,
                "DirectoryMode={mode:o}: the crew user cannot reach the socket inside"
            );
            assert!(
                s.contains("SocketMode=0660\n"),
                "the socket itself stays closed: {s}"
            );
        }
        assert!(
            start_steps()
                .iter()
                .any(|c| c.contains("chmod") && c.contains("/run/atlas-crew")),
            "a directory a previous install made at 0750 is opened by the install"
        );
    }

    #[test]
    fn the_service_is_root_socket_activated_and_does_not_kill_agents_on_restart() {
        let u = service_unit();
        let s = section(&u, "Service");
        for want in [
            "User=root\n",
            "ExecStart=/usr/local/lib/atlas-crew/atlas crew-spawn\n",
            "KillMode=process\n",
        ] {
            assert!(s.contains(want), "missing {want:?}");
        }
        assert!(section(&u, "Unit").contains("Requires=atlas-crew-spawn.socket\n"));
        assert!(
            !u.contains("[Install]"),
            "socket-activated: the service is never enabled itself"
        );
    }

    // The bounding set is the whole point of "hardened as far as compatible": exactly these nine (CAP_SYS_PTRACE is what the
    // helper needs to see crewmates' processes under `ProtectProc=invisible`, CAP_NET_ADMIN to check the egress table),
    // and none of the capabilities that would let a bug in the helper do more.
    #[test]
    fn the_service_keeps_nine_capabilities_and_a_read_only_system() {
        let u = service_unit();
        let caps = u
            .lines()
            .find_map(|l| l.strip_prefix("CapabilityBoundingSet="))
            .unwrap();
        let mut got: Vec<_> = caps.split(' ').collect();
        got.sort();
        assert_eq!(
            got,
            [
                "CAP_CHOWN",
                "CAP_DAC_OVERRIDE",
                "CAP_KILL",
                "CAP_NET_ADMIN",
                "CAP_SETGID",
                "CAP_SETPCAP",
                "CAP_SETUID",
                "CAP_SYS_ADMIN",
                "CAP_SYS_PTRACE"
            ]
        );
        // CAP_SYS_ADMIN joins a crewmate's network namespace and CAP_SETPCAP empties its bounding set, in one step of the
        // child before `setuid` (`exec::spawn_becoming`); nothing else was added.
        for bad in [
            "CAP_FOWNER",
            "CAP_NET_RAW",
            "CAP_SYS_MODULE",
            "CAP_SYS_RAWIO",
        ] {
            assert!(!caps.contains(bad));
        }
        for want in [
            "ProtectSystem=strict\n",
            "ReadWritePaths=/var/lib/atlas-cm -/sys/fs/cgroup/system.slice/atlas-crew-spawn.service\n",
            "ProtectHome=yes\n",
            "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n",
            "RestrictSUIDSGID=yes\n",
        ] {
            assert!(u.contains(want), "missing {want:?}");
        }
    }

    // #296: the helper owns a cgroup subtree to cap each agent in. `Delegate=memory pids cpu io` hands it over
    // (systemd 236), `DelegateSubgroup=helper` (254) keeps the helper process out of the unit's own cgroup so
    // that one can have children; older systemd ignores the line and the helper moves itself down
    // (`cgroup::Pool::detect`). `ProtectControlGroups=yes` stays: only the unit's own subtree is writable.
    #[test]
    fn the_service_delegates_its_cgroup_and_may_write_only_that_subtree() {
        let u = service_unit();
        for want in [
            "Delegate=memory pids cpu io\n",
            "DelegateSubgroup=helper\n",
            "ProtectControlGroups=yes\n",
        ] {
            assert!(u.contains(want), "missing {want:?}");
        }
        let rw = u
            .lines()
            .find(|l| l.starts_with("ReadWritePaths="))
            .unwrap();
        assert!(rw.contains("/var/lib/atlas-cm"), "{rw}");
        assert!(
            rw.contains(" -/sys/fs/cgroup/system.slice/atlas-crew-spawn.service"),
            "the helper writes only its own cgroup, never the whole hierarchy: {rw}"
        );
        // `-`: a cgroup path that does not exist (a layout this assumes wrong) must not stop the helper
        // from starting; it then runs without the cap (`Pool::detect` says why).
        // Not the hierarchy root, not a sibling service's cgroup.
        assert!(!rw.contains("/sys/fs/cgroup "), "{rw}");
        assert!(!rw.ends_with("/sys/fs/cgroup"), "{rw}");
        // The provisioning service has no use for it.
        assert!(!provision_service_unit().contains("Delegate"));
    }

    // Every directive must exist in systemd 245 (Ubuntu 20.04), the install floor. Listing them
    // here makes adding a newer one a deliberate decision: ProtectProc 247, ProtectHome=tmpfs 242
    // would silently break the unit on focal.
    // Security review of #980 (F1): the provisioning service holds CAP_SYS_ADMIN, which could unmount the read-only views that
    // ProtectSystem= and ProtectHome= are made of. It runs no mounting command, so the mount syscalls are refused.
    #[test]
    fn the_provisioning_service_cannot_call_the_mount_syscalls_it_has_the_capability_for() {
        let u = provision_service_unit();
        let s = section(&u, "Service");
        assert!(s.contains("SystemCallFilter=~@mount\n"), "{s}");
        assert!(s.contains("CapabilityBoundingSet=") && s.contains("CAP_SYS_ADMIN"));
        // setns and unshare (the namespaces) are not mount calls, and the filter is a deny list, never an allow list.
        assert!(!s.contains("SystemCallFilter=@") && !s.contains("SystemCallFilter=setns"));
    }

    // Security review of #980 (F1): the helper holds CAP_SYS_ADMIN too, so it and everything it starts get the mount family denied
    // (chroot is not in it: Chromium's sandbox uses it).
    #[test]
    fn the_spawn_helper_cannot_call_the_mount_syscalls_and_keeps_chroot() {
        let u = service_unit();
        let s = section(&u, "Service");
        assert!(
            s.contains("SystemCallFilter=~mount umount2 pivot_root move_mount fsopen fsmount fsconfig fspick open_tree mount_setattr\n"),
            "{s}"
        );
        assert!(
            !s.contains("chroot") && !s.contains("SystemCallFilter=@"),
            "{s}"
        );
    }

    // Security review of #980 (F2, F4, F10): the server that ran the build with `--containers` loses its AppArmor profile and
    // sysctl at install, update and uninstall, and uninstall ends the crewmates' cgroups and subuid ranges before their users go.
    #[test]
    fn install_update_and_uninstall_remove_the_legacy_userns_profile_and_uninstall_kills_the_leaves_and_ranges()
     {
        let cleanup = legacy_userns_cleanup();
        assert!(cleanup.contains("apparmor_parser -R /etc/apparmor.d/atlas-crew-rootlesskit"));
        assert!(cleanup.contains("/etc/sysctl.d/61-atlas-crew-userns.conf"));
        assert!(
            install_actions(&acct(), &[], &[])
                .iter()
                .any(|a| matches!(a, Action::Run(sh) if *sh == cleanup))
        );
        assert!(super::super::binary::swap_script(30).contains(&cleanup));
        let sh = uninstall_script();
        assert!(sh.contains(&cleanup));
        let at = |n: &str| sh.find(n).unwrap_or_else(|| panic!("{n} in {sh}"));
        assert!(
            at("cgroup.kill") < at("userdel"),
            "the leaves end before the users go"
        );
        assert!(
            at("/etc/subuid") < at("userdel"),
            "the ranges end before the users go"
        );
        assert!(sh.contains("kill -KILL"));
    }

    #[test]
    fn every_directive_exists_in_systemd_245() {
        const KNOWN_245: &[&str] = &[
            "Description",
            "Requires",
            "After",
            "Type",
            "User",
            "ExecStart",
            "KillMode",
            "Restart",
            "NoNewPrivileges",
            "CapabilityBoundingSet",
            "ProtectSystem",
            "ReadWritePaths",
            "ProtectHome",
            "PrivateTmp",
            "ProtectKernelTunables",
            "ProtectKernelModules",
            "ProtectControlGroups",
            "RestrictSUIDSGID",
            "RestrictAddressFamilies",
            "LockPersonality",
            "MemoryDenyWriteExecute",
            // 187 (`~@mount` is the group syntax of 187 too).
            "SystemCallFilter",
            // 236; `DelegateSubgroup` is 254 and listed apart (see `delegate_subgroup_is_the_only_newer_directive`).
            "Delegate",
            "ListenStream",
            "SocketUser",
            "SocketGroup",
            "SocketMode",
            "DirectoryMode",
            "WantedBy",
            "Before",
            "ConditionPathExists",
            "RemainAfterExit",
            // 187.
            "PartOf",
            // 237 and 1: the egress unit follows a reload of nftables (security review 5, S-1).
            "ReloadPropagatedFrom",
            "ExecReload",
            // 219 and 209: the namespaces' descriptors survive a restart of the provisioning service.
            "FileDescriptorStoreMax",
            "NotifyAccess",
            // 231: the net unit's reload extends Docker's own chain (a second ExecReload is the same directive).
            "ExecStartPost",
        ];
        for unit in [
            service_unit(),
            socket_unit(&acct()),
            provision_service_unit(),
            provision_socket_unit(&acct()),
            egress_unit(),
            net_unit(),
            net_docker_unit(),
            containers_service_unit(),
            containers_socket_unit(&acct()),
        ] {
            for line in unit.lines().filter(|l| l.contains('=')) {
                let key = line.split('=').next().unwrap();
                // Unknown directives are ignored with a warning by older systemd, and the helper does not
                // need this one there: it moves itself into `helper` (`cgroup::Pool::detect`).
                if key == "DelegateSubgroup" || key == "ProtectProc" {
                    continue;
                }
                assert!(
                    KNOWN_245.contains(&key),
                    "{key} is not known to exist in systemd 245"
                );
            }
        }
    }

    // The one directive newer than the install floor, kept deliberately: without it (systemd < 254) the
    // helper starts in the unit's cgroup and moves itself down, which `Pool::detect` covers and tests.
    #[test]
    fn delegate_subgroup_is_the_only_newer_directive_and_matches_the_helpers_subgroup() {
        let u = service_unit();
        let sub = format!(
            "DelegateSubgroup={}\n",
            atlas_host::crew::spawn::cgroup::HELPER_SUBGROUP
        );
        assert!(
            u.contains(&sub),
            "the unit and the helper disagree on the subgroup name"
        );
    }

    const USER: &str = "atlas-cm-3f2a9c1e5b7d";

    // The user ends up inside `sudo ...` shell: anything that is not the helper's own user shape
    // must stop here, whatever a caller passes. This is the injection guard of the scripts.
    #[test]
    fn scripts_refuse_a_user_that_is_not_a_provisioned_name() {
        let a = acct();
        for bad in [
            "root",
            "",
            "atlas-cm-",
            "atlas-crew",
            "atlas-cm-3f2a9c1e5b7d; rm -rf /",
            "atlas-cm-$(id)aaaa",
            "atlas-cm-../../etc/x",
            "atlas-cm-3F2A9C1E5B7D",
            "atlas-cm-3f2a9c1e5b7d\n",
            "atlas-cm-3f2a9c1e5b7",
        ] {
            assert!(provision_script(&a, bad).is_err(), "{bad:?}");
        }
        assert!(provision_script(&a, USER).is_ok());
    }

    // Regression (security review of #448, B1): the installer used to carry its own copy of the layout as
    // `sudo install -d -o <crewmate>` calls, which follow a link a crewmate planted in its directory and
    // chown the target as root. It now runs the provisioning service's plan, so it has none of that text.
    #[test]
    fn provisioning_runs_the_services_own_plan_and_has_no_shell_copy_of_the_layout() {
        let sh = provision_script(&acct(), USER).unwrap();
        assert!(sh.starts_with("set -e;"), "{sh}");
        assert!(
            sh.contains("sudo /usr/local/lib/atlas-crew/atlas crew-spawn --provision-user atlas-cm-3f2a9c1e5b7d atlas-crew"),
            "{sh}"
        );
        assert!(sh.contains("out of system user ids"), "{sh}");
        for gone in [
            "install -d",
            "install -m",
            "useradd --system --user-group",
            "chown",
            "chmod",
            "usermod",
        ] {
            assert!(!sh.contains(gone), "{gone} in:\n{sh}");
        }
    }

    // The crew user of a migrated server is the one the plan puts hostd's files in the group of.
    #[test]
    fn provisioning_names_the_servers_own_crew_user() {
        let old = account(Probe {
            legacy_user: true,
            ..Probe::default()
        });
        let sh = provision_script(&old, USER).unwrap();
        assert!(
            sh.contains("--provision-user atlas-cm-3f2a9c1e5b7d atlas-bot"),
            "{sh}"
        );
        assert!(!sh.contains("atlas-crew crew-spawn") && !sh.contains("3f2a9c1e5b7d atlas-crew"));
    }

    // Nothing may be traversable by a crewmate that holds another's data: this is the first of
    // the install steps, and the order is the contract (close the old home, then open the new root).
    #[test]
    fn install_closes_the_crew_home_and_opens_only_the_crewmate_parent_for_traversal() {
        let steps = install_steps(&acct());
        assert_eq!(steps[0], "sudo chmod 0700 '/var/lib/atlas-crew'");
        assert_eq!(
            steps[1],
            "sudo install -d -m 0711 -o root -g root '/var/lib/atlas-cm'"
        );
        let old = install_steps(&account(Probe {
            legacy_user: true,
            ..Probe::default()
        }));
        assert_eq!(old[0], "sudo chmod 0700 '/var/lib/atlas-bot'");
    }

    // KillMode=process means `systemctl stop` leaves agents running: uninstall must kill every
    // crewmate user's processes itself, and only match the helper's own user shape.
    #[test]
    fn uninstall_kills_every_crewmate_before_stopping_the_helper_and_removes_everything() {
        let sh = uninstall_script();
        assert!(sh.contains(r"grep -E '^atlas-cm-[0-9a-f]{12}$'"), "{sh}");
        assert!(sh.find("pkill").unwrap() < sh.find("userdel").unwrap());
        assert!(sh.find("userdel").unwrap() < sh.find("systemctl stop").unwrap());
        for want in [
            // The egress unit too: it stays active (RemainAfterExit) from boot, or from a PartOf= restart with nftables, and
            // `disable` leaves an active unit loaded after its file is gone ("not-found active exited" in the E2E's last check).
            "systemctl stop atlas-crew-spawn.socket atlas-crew-spawn.service atlas-crew-provision.socket atlas-crew-provision.service atlas-crew-egress.service atlas-crew-net.service atlas-crew-net-docker.service",
            "systemctl disable atlas-crew-spawn.socket atlas-crew-provision.socket atlas-crew-egress.service atlas-crew-net.service atlas-crew-net-docker.service",
            "nft delete table inet atlas_crew",
            "/etc/systemd/system/atlas-crew-provision.service",
            "/etc/systemd/system/atlas-crew-egress.service /etc/systemd/system/atlas-crew-net.service /etc/systemd/system/atlas-crew-net-docker.service /etc/atlas-crew/egress.nft",
            "rm -rf /var/lib/atlas-cm",
            "/etc/atlas-crew/egress.nft /etc/sysctl.d/60-atlas-crew-ports.conf",
        ] {
            assert!(sh.contains(want), "missing {want:?}");
        }
        // Never a bare `pkill` of a pattern or a user glob that could match someone else's.
        assert!(!sh.contains("pkill -f") && !sh.contains("atlas-cm-*"));
    }

    #[test]
    fn units_are_written_to_etc_systemd_and_only_sockets_and_the_egress_replay_are_enabled() {
        let files = unit_files(&acct());
        let names: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(
            names,
            [
                "/etc/systemd/system/atlas-crew-spawn.socket",
                "/etc/systemd/system/atlas-crew-spawn.service",
                "/etc/systemd/system/atlas-crew-provision.socket",
                "/etc/systemd/system/atlas-crew-provision.service",
                "/etc/systemd/system/atlas-crew-egress.service",
                "/etc/systemd/system/atlas-crew-net.service",
                "/etc/systemd/system/atlas-crew-net-docker.service",
            ]
        );
        assert_eq!(files[0].1, socket_unit(&acct()));
        assert_eq!(files[1].1, service_unit());
        assert_eq!(files[2].1, provision_socket_unit(&acct()));
        assert_eq!(files[3].1, provision_service_unit());
        assert_eq!(files[4].1, egress_unit());
        assert_eq!(files[5].1, net_unit());
        assert_eq!(files[6].1, net_docker_unit());
        let steps = start_steps();
        assert!(steps[0].ends_with("daemon-reload"));
        for want in [
            "enable atlas-crew-spawn.socket",
            "enable atlas-crew-provision.socket",
            "enable atlas-crew-egress.service atlas-crew-net.service atlas-crew-net-docker.service",
            "restart atlas-crew-spawn.socket",
            "restart atlas-crew-provision.socket",
        ] {
            assert!(steps.iter().any(|s| s.ends_with(want)), "missing {want}");
        }
        // Socket-activated services are never enabled themselves.
        for never in [
            "enable atlas-crew-spawn.service",
            "enable atlas-crew-provision.service",
        ] {
            assert!(steps.iter().all(|s| !s.ends_with(never)), "{never}");
        }
        // #296: restarting a socket does not restart a service that is already running, so a re-install
        // over a running helper kept the old unit (no cgroup delegation, no memory cap) until it died.
        // `try-restart` does nothing for a service that is not running (a fresh install: the socket
        // starts it on the first connection), and agents survive it (`KillMode=process`).
        let socket = steps
            .iter()
            .position(|s| s.ends_with("restart atlas-crew-spawn.socket"))
            .unwrap();
        let service = steps
            .iter()
            .position(|s| s.ends_with("try-restart atlas-crew-spawn.service"))
            .expect("a running helper must pick up its new unit");
        assert!(
            socket < service,
            "the socket first: the new helper inherits it"
        );
        // #693: the provisioning service too, or hostd asks an old one for egress rules it has never heard of.
        let prov_socket = steps
            .iter()
            .position(|s| s.ends_with("restart atlas-crew-provision.socket"))
            .unwrap();
        let prov = steps
            .iter()
            .position(|s| s.ends_with("try-restart atlas-crew-provision.service"))
            .expect("a running provisioning service must pick up the new binary");
        assert!(prov_socket < prov);
        // Everything is enabled before anything is restarted.
        let last_enable = steps.iter().rposition(|s| s.contains(" enable ")).unwrap();
        let first_restart = steps.iter().position(|s| s.contains(" restart ")).unwrap();
        assert!(last_enable < first_restart);
    }

    // The provisioning service is the one process that writes /etc, so its limits are pinned like the
    // spawn helper's: exactly these capabilities, no more.
    #[test]
    fn the_provisioning_service_has_the_account_capabilities_and_a_writable_etc_only() {
        let u = provision_service_unit();
        let caps = u
            .lines()
            .find_map(|l| l.strip_prefix("CapabilityBoundingSet="))
            .unwrap();
        let mut got: Vec<_> = caps.split(' ').collect();
        got.sort();
        assert_eq!(
            got,
            [
                "CAP_CHOWN",
                "CAP_DAC_OVERRIDE",
                "CAP_FOWNER",
                "CAP_FSETID",
                "CAP_KILL",
                "CAP_NET_ADMIN",
                "CAP_NET_BIND_SERVICE",
                "CAP_SETGID",
                "CAP_SETUID",
                "CAP_SYS_ADMIN"
            ]
        );
        // CAP_SYS_ADMIN makes the crewmates' namespaces and CAP_NET_BIND_SERVICE lets the DNS forwarder in them answer on port 53.
        for bad in [
            "CAP_SETPCAP",
            "CAP_SYS_PTRACE",
            "CAP_SYS_MODULE",
            "CAP_NET_RAW",
        ] {
            assert!(!caps.contains(bad), "{bad}");
        }
        for want in [
            "User=root\n",
            "ExecStart=/usr/local/lib/atlas-crew/atlas crew-spawn --provision\n",
            "ProtectSystem=strict\n",
            "ReadWritePaths=/etc /var/lib/atlas-cm /var/log /run\n",
            "ProtectHome=yes\n",
            "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n",
            "NoNewPrivileges=yes\n",
        ] {
            assert!(u.contains(want), "missing {want:?}");
        }
        assert!(!u.contains("[Install]"));
        assert!(section(&u, "Unit").contains("Requires=atlas-crew-provision.socket\n"));
        // Same crew-only socket as the helper's, with its own path.
        let sock = provision_socket_unit(&acct());
        assert!(sock.contains("ListenStream=/run/atlas-crew/provision.sock\n"));
        assert!(sock.contains("SocketGroup=atlas-crew\n") && sock.contains("SocketMode=0660\n"));
    }

    // Incident (found by the real-systemd end-to-end test): the provisioning service had `ProtectSystem=full`
    // and `ReadWritePaths=/etc ...`, and `useradd` failed with "cannot lock /etc/passwd". `full` makes /etc
    // read-only and a `ReadWritePaths=` for /etc does not open it again (systemd 255, Ubuntu 24.04: checked with
    // `touch /etc/x` on a real VM and in a container); only `strict` lets a listed path stay writable. So a
    // unit that lists /etc must say `strict`.
    #[test]
    fn a_unit_that_needs_etc_writable_protects_the_system_strictly() {
        for (file, body) in unit_files(&acct()) {
            let Some(rw) = body.lines().find_map(|l| l.strip_prefix("ReadWritePaths=")) else {
                continue;
            };
            if rw.split(' ').any(|p| p == "/etc") {
                assert!(
                    body.contains("ProtectSystem=strict\n"),
                    "{file} lists /etc as writable but `ProtectSystem=full` keeps it read-only"
                );
            }
        }
    }

    // Incident (found by the real-systemd end-to-end test): the provisioning service had
    // `RestrictSUIDSGID=yes`, whose seccomp filter makes any chmod that sets a setuid or setgid bit fail with
    // EPERM, and its own plan gives `work/` mode 2770 (setgid, so what the crew user and the crewmate write
    // keeps one group). Creating a crewmate failed with "preparing .../work: Operation not permitted".
    // The provisioning service (and so its plan) is Unix only.
    #[cfg(unix)]
    #[test]
    fn the_provisioning_unit_does_not_forbid_the_setgid_bit_its_own_plan_sets() {
        use atlas_host::crew::spawn::provision::{PlanCfg, Step, provision_plan};
        let cfg = PlanCfg {
            crew: "atlas-crew".into(),
            cm_root: CM_ROOT.into(),
        };
        let plan = provision_plan(&cfg, "atlas-cm-3f2a9c1e5b7d").unwrap();
        let sets_setgid = plan.iter().any(
            |s| matches!(s, Step::Dir { mode, .. } | Step::File { mode, .. } if mode & 0o6000 != 0),
        );
        assert!(
            sets_setgid,
            "the plan no longer sets setuid/setgid: drop this test"
        );
        assert!(
            !provision_service_unit().contains("RestrictSUIDSGID=yes"),
            "RestrictSUIDSGID=yes makes the plan's chmod 2770 fail"
        );
    }

    // Incident (found while reading the spawn helper's unit next to the end-to-end test): the helper had
    // `RestrictAddressFamilies=AF_UNIX`, a seccomp filter its children inherit, so no engine it starts
    // (claude, codex, ... or git in a crewmate's tree) could open a TCP socket or resolve a name. What a
    // crewmate may reach is the egress firewall's job (nft, per user), not the unit's.
    #[test]
    fn the_spawn_helpers_children_can_use_the_network_the_firewall_allows() {
        let u = service_unit();
        let fam = u
            .lines()
            .find_map(|l| l.strip_prefix("RestrictAddressFamilies="))
            .expect("the helper restricts address families");
        for need in ["AF_UNIX", "AF_INET", "AF_INET6", "AF_NETLINK"] {
            assert!(fam.split(' ').any(|f| f == need), "{need} missing in {fam}");
        }
    }

    // Incident (real-systemd end-to-end test): with `NoNewPrivileges=yes` next to the other sandboxing options
    // systemd 255 left the helper without `CAP_SETUID` in its permitted set (`CapPrm` 0x63 instead of 0xe3 though
    // the bounding set had it), and every spawn failed at `setuid` with EPERM. Leaving that one option out
    // restored it. The child sets no_new_privs on itself instead (`spawn::exec`).
    #[test]
    fn the_spawn_helper_keeps_its_setuid_capability_so_its_unit_has_no_no_new_privileges() {
        let u = service_unit();
        assert!(!u.contains("NoNewPrivileges"), "{u}");
        assert!(u.contains("CAP_SETUID"), "{u}");
    }

    // Security review of the crew isolation, B1: every agent shared the host's `/proc`, where `cmdline` is world-readable,
    // so crewmate A read B's whole prompt and every command B's tools ran, secrets expanded. `ProtectProc=invisible`
    // hides other users' processes in the helper's mount namespace (inherited by the agents); the helper keeps
    // seeing them through CAP_SYS_PTRACE. The real-systemd E2E reads B's cmdline as A's agent.
    #[test]
    fn the_spawn_helper_hides_other_crewmates_processes_from_the_agents() {
        let u = service_unit();
        assert!(u.contains("ProtectProc=invisible\n"), "{u}");
        assert!(!u.contains("ProcSubset"), "{u}");
        assert!(!provision_service_unit().contains("ProtectProc"));
    }

    // Security review of the crew isolation, MDWE note: `MemoryDenyWriteExecute=` is a seccomp filter, and a filter
    // is inherited by every process the helper starts and cannot be lifted: every agent and every tool it runs
    // (npm, vite, tsc, playwright: all Node) would run under it. Node's V8 cannot make its JIT code executable
    // under it and aborts at start ("Fatal error ... Check failed: 12 == errno", checked with Node 26 under
    // `systemd-run -p MemoryDenyWriteExecute=yes`; Bun's JavaScriptCore and the native engines start). So the helper
    // does not have it. The provisioning service runs `useradd` and `nft`, never an agent, and keeps it.
    #[test]
    fn the_spawn_helper_has_no_memory_deny_write_execute_because_its_agents_inherit_it() {
        assert!(!service_unit().contains("MemoryDenyWriteExecute"));
        assert!(provision_service_unit().contains("MemoryDenyWriteExecute=yes\n"));
    }

    // Incident (real-systemd end-to-end test): uninstall removed the egress rules file and the units but left the
    // directories `/etc/atlas-crew` (made by the install for that file) and `/run/atlas-crew` (made by systemd for
    // the sockets, which outlives them), so a "removed" crew server still had files on it.
    #[test]
    fn uninstall_removes_the_directories_the_install_and_the_sockets_made() {
        let sh = uninstall_script();
        for dir in ["/etc/atlas-crew", "/run/atlas-crew"] {
            let removes = sh
                .split(';')
                .any(|c| c.contains("rm -rf") && c.split(' ').any(|w| w == dir));
            assert!(removes, "{dir} is not removed: {sh}");
        }
        // After the sockets are stopped, or systemd makes the directory again.
        assert!(sh.find("systemctl stop").unwrap() < sh.find("/run/atlas-crew").unwrap());
    }

    // The rules file the provisioning service writes is replayed at boot, but only once it exists.
    #[test]
    fn the_egress_unit_replays_the_rules_file_at_boot_only_when_there_is_one() {
        let u = egress_unit();
        for want in [
            "ConditionPathExists=/etc/atlas-crew/egress.nft\n",
            "ExecStart=/usr/sbin/nft -f /etc/atlas-crew/egress.nft\n",
            "Type=oneshot\n",
            "RemainAfterExit=yes\n",
            "Before=network.target\n",
            "WantedBy=multi-user.target\n",
            // Security review 4, S-C: a flush of the ruleset by nftables.service reloads the rules with it.
            "After=network-pre.target nftables.service\n",
            "PartOf=nftables.service\n",
            // Security review 5, S-1: so does a reload of nftables, which the unit follows and answers by loading again.
            "ReloadPropagatedFrom=nftables.service\n",
            "ExecReload=/usr/sbin/nft -f /etc/atlas-crew/egress.nft\n",
        ] {
            assert!(u.contains(want), "missing {want:?}");
        }
    }

    #[test]
    fn engines_are_installed_with_the_vendors_line_into_a_shared_home_and_linked_for_the_helper() {
        let sh = engine_install_script("claude", "curl -fsSL https://claude.ai/install.sh | bash")
            .unwrap();
        for want in [
            "set -e",
            "install -d -m 0755 /usr/local/lib/atlas-crew/engine-home /usr/local/lib/atlas-crew/engines",
            "sudo env HOME=/usr/local/lib/atlas-crew/engine-home npm_config_prefix=/usr/local/lib/atlas-crew/engine-home/.npm-global CLAUDE_INSTALL_ALLOW_SUDO=1 sh -c 'curl -fsSL https://claude.ai/install.sh | bash'",
            "/usr/local/lib/atlas-crew/engine-home/.local/bin/claude",
            "ln -sfn \"$found\" /usr/local/lib/atlas-crew/engines/claude",
            "chmod -R a+rX /usr/local/lib/atlas-crew/engine-home",
        ] {
            assert!(sh.contains(want), "missing {want:?}:\n{sh}");
        }
        // The install finds the binary before it links, and fails loudly when it cannot.
        assert!(sh.find("for p in").unwrap() < sh.find("ln -sfn").unwrap());
        assert!(sh.contains("could not find its binary"));
        // Only engines: nothing else gets an install line.
        for bad in ["sh", "root", "", "curl", "../claude"] {
            assert!(engine_install_script(bad, "true").is_none(), "{bad:?}");
        }
    }

    // A quote in the vendor line must not end the sh -c argument early: the single quote is closed,
    // escaped and reopened, so the whole line stays one argument.
    #[test]
    fn an_install_line_with_a_single_quote_stays_one_argument() {
        let sh = engine_install_script("omp", "echo 'x'").unwrap();
        assert!(sh.contains(r"sh -c 'echo '\''x'\'''"), "{sh}");
    }

    // The helper (`spawn::exec`) is Unix-only; the installer's scripts are built on every OS.
    #[cfg(unix)]
    #[test]
    fn the_engine_dir_the_installer_links_into_is_the_one_the_helper_searches_first() {
        use atlas_host::crew::spawn::exec::ENGINE_DIRS;
        assert_eq!(ENGINE_DIRS[0], ENGINES_DIR);
    }

    // The helper pins an isolated crewmate's PATH to its engine directory first: that is where `gh` must be to win.
    #[cfg(unix)]
    #[test]
    fn gh_is_linked_to_atlas_in_the_directory_the_helper_searches_first() {
        use atlas_host::crew::spawn::exec::ENGINE_DIRS;
        let sh = gh_shim_step();
        assert!(
            sh.contains(&format!(
                "ln -sfn {INSTALL_DIR}/atlas {}/gh",
                ENGINE_DIRS[0]
            )),
            "{sh}"
        );
        assert!(
            sh.contains(&format!(
                "ln -sfn {INSTALL_DIR}/atlas {}/docker",
                ENGINE_DIRS[0]
            )),
            "the docker shim is linked the same way: {sh}"
        );
        assert!(sh.starts_with("sudo install -d -m 0755 "), "{sh}");
    }

    #[test]
    fn existing_crewmates_are_listed_by_uuid_shape_from_both_store_names() {
        let sh = list_crewmates_script(&acct());
        assert!(sh.contains("/var/lib/atlas-crew/.atlas/crew/*/"));
        assert!(
            sh.contains("/var/lib/atlas-crew/.atlas/bots/*/"),
            "pre-rename store dir"
        );
        assert!(
            sh.contains("grep -E '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'")
        );
        // A migrated server lists its own home.
        let old = account(Probe {
            legacy_user: true,
            ..Probe::default()
        });
        assert!(list_crewmates_script(&old).contains("/var/lib/atlas-bot/.atlas/crew/*/"));
    }

    /// A crew home with two crewmates and the store's `policy/` folder (hostd's policy files: it exists once a crewmate's
    /// policy is written), a pre-rename `bots/` crewmate, a folder that is not a crewmate's and a crewmate directory without
    /// its definition.
    #[cfg(unix)]
    fn crew_home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let crew = home.path().join(".atlas/crew");
        for id in [ID, "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"] {
            std::fs::create_dir_all(crew.join(id)).unwrap();
            std::fs::write(crew.join(id).join("crewmate.json"), "{}").unwrap();
        }
        std::fs::create_dir_all(crew.join("policy/crewmates")).unwrap();
        std::fs::write(
            crew.join("policy/crewmates").join(format!("{ID}.json")),
            "{}",
        )
        .unwrap();
        std::fs::create_dir_all(crew.join("not-a-crewmate")).unwrap();
        std::fs::write(crew.join("not-a-crewmate/crewmate.json"), "{}").unwrap();
        std::fs::create_dir_all(crew.join("11111111-2222-4333-8444-555555555555")).unwrap();
        home
    }

    // Before: uninstall counted every directory of `crew/`, so a server whose crewmates had a policy written told the person
    // "3 crewmates" about two (the `policy/` folder is hostd's, not a crewmate's), while the install listed two.
    #[cfg(unix)]
    #[test]
    fn the_crewmates_of_a_home_are_the_directories_that_hold_a_definition_not_the_stores_policy_folder()
     {
        let home = crew_home();
        let mut a = acct();
        a.home = home.path().display().to_string();
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(list_crewmates_script(&a))
            .output()
            .unwrap();
        let mut ids: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect();
        ids.sort();
        assert_eq!(ids, ["0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", ID], "{ids:?}");
    }

    // The same rule counts for uninstall (the inventory), through sudo: a `sudo` that only runs its command stands in.
    #[cfg(unix)]
    #[test]
    fn uninstall_counts_the_same_crewmates_the_install_lists() {
        let home = crew_home();
        let bin = tempfile::tempdir().unwrap();
        let sudo = bin.path().join("sudo");
        std::fs::write(&sudo, "#!/bin/sh\nshift\nexec \"$@\"\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sudo, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!(
            "{}:{}",
            bin.path().display(),
            std::env::var("PATH").unwrap()
        );
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(count_crewmates_script())
            .env("h", home.path())
            .env("PATH", path)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2");
    }

    const ID: &str = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";

    // Nothing is deleted by a migration: the old checkout is renamed, memory is moved by hostd. `mv -T`: the target
    // is never taken for a directory to move into (a link planted at `work.pre-isolation` by the crew user would
    // make a root `mv` put `work` inside the link's target; security review of the crew isolation, nit).
    #[test]
    fn migrating_a_crewmate_provisions_it_and_renames_the_old_checkout_never_deletes_it() {
        let sh = migrate_script(&acct(), ID).unwrap();
        assert!(sh.starts_with("set -e;"), "{sh}");
        assert!(sh.contains("--provision-user atlas-cm-3f2a9c1e5b7d atlas-crew"));
        let dir = format!("/var/lib/atlas-crew/.atlas/crew/{ID}");
        assert!(
            sh.contains(&format!(
                "if [ -d {dir}/work ]; then sudo mv -T {dir}/work {dir}/work.pre-isolation; fi"
            )),
            "{sh}"
        );
        assert!(!sh.contains("rm -rf") && !sh.contains("rm -r"));
        // An id that is not a crewmate id never reaches a shell.
        for bad in [
            "",
            "../x",
            "x; reboot",
            "3F2A9C1E-5B7D-4E8F-9A0B-1C2D3E4F5A6B",
        ] {
            assert!(migrate_script(&acct(), bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_migration_notice_names_the_sign_in_command_and_only_appears_when_something_moved() {
        assert_eq!(migration_notice(0), None);
        let n = migration_notice(3).unwrap();
        assert!(n.starts_with("3 crewmates now run"));
        assert!(n.contains("atlas crew login <server> <agent> --crewmate <id>"));
        assert!(n.contains("work.pre-isolation"));
    }

    // The install order is the contract. Closing the crew home comes first, units are written before
    // they start, engines and migration come before the (caller's) hostd restart.
    #[test]
    fn install_actions_close_the_home_then_write_units_then_start_them_then_migrate() {
        let engines = [("claude", "true")];
        let acts = install_actions(&acct(), &[ID.to_string()], &engines);
        let run = |needle: &'static str| {
            move |a: &Action| match a {
                Action::Run(s) | Action::Engine { script: s, .. } => s.contains(needle),
                Action::Write { .. } => false,
            }
        };
        let write = |needle: &'static str| move |a: &Action| matches!(a, Action::Write { file, .. } if file.ends_with(needle));
        let pos = |f: &dyn Fn(&Action) -> bool| acts.iter().position(f).unwrap();
        let close = pos(&run("chmod 0700 '/var/lib/atlas-crew'"));
        let root = pos(&run(
            "install -d -m 0711 -o root -g root '/var/lib/atlas-cm'",
        ));
        let first_unit = pos(&write("atlas-crew-spawn.socket"));
        let reload = pos(&run("daemon-reload"));
        let enable = pos(&run("enable atlas-crew-spawn.socket"));
        let engine = pos(&run("engine-home"));
        let migrate = pos(&run("useradd --system"));
        assert_eq!(close, 0);
        assert!(close < root && root < first_unit);
        for f in [
            "atlas-crew-spawn.service",
            "atlas-crew-provision.socket",
            "atlas-crew-provision.service",
            "atlas-crew-egress.service",
        ] {
            assert!(
                pos(&write(f)) < reload,
                "{f} must be written before daemon-reload"
            );
        }
        assert!(reload < enable);
        assert!(
            enable < engine && engine < migrate,
            "users last: after the helpers they depend on"
        );
        // The rules directory exists before the provisioning service's first write.
        assert!(pos(&run("install -d -m 0755 -o root -g root /etc/atlas-crew")) < reload);
    }

    // Before: 47640-47671 sat inside the kernel's ephemeral range, so any loopback connection could be handed one of the
    // capture proxy's ports as its own, and hostd could not bind it (every capture then failed until a restart).
    #[test]
    fn the_install_keeps_the_proxy_ports_out_of_the_ephemeral_range_before_hostd_starts() {
        let acts = install_actions(&acct(), &[], &[]);
        let at = acts
            .iter()
            .position(|a| matches!(a, Action::Run(s) if s.contains("-v lo=47640 -v hi=47671")))
            .expect("no step reserves the proxy ports");
        let Action::Run(sh) = &acts[at] else {
            unreachable!()
        };
        assert!(
            sh.contains("sudo tee /etc/sysctl.d/60-atlas-crew-ports.conf"),
            "{sh}"
        );
        assert!(
            sh.contains("sudo sysctl -w \"net.ipv4.ip_local_reserved_ports=$new\""),
            "applied at once: {sh}"
        );
        // What the server reserves already is read first and kept: the step adds to it, never replaces it.
        assert!(
            sh.contains("cat /proc/sys/net/ipv4/ip_local_reserved_ports") && sh.contains("op=add"),
            "{sh}"
        );
        let restart = acts
            .iter()
            .position(
                |a| matches!(a, Action::Run(s) if s.ends_with("restart atlas-crew-spawn.socket")),
            )
            .unwrap();
        assert!(at < restart);
    }

    #[test]
    fn install_actions_with_no_crewmates_and_no_engines_still_set_up_the_helpers() {
        let acts = install_actions(&acct(), &[], &[]);
        assert!(acts.iter().any(
            |a| matches!(a, Action::Write { file, .. } if file.ends_with("atlas-crew-provision.service"))
        ));
        assert!(
            !acts
                .iter()
                .any(|a| matches!(a, Action::Run(s) if s.contains("useradd")))
        );
        // A garbage id from a directory listing is skipped, never run.
        let acts = install_actions(&acct(), &["not-a-uuid; reboot".into()], &[]);
        assert!(
            !acts
                .iter()
                .any(|a| matches!(a, Action::Run(s) if s.contains("reboot")))
        );
    }
    // ---- network namespaces and containers (#968, #969) ---------------------------------------------------------------

    fn caps_of(unit: &str) -> Vec<&str> {
        unit.lines()
            .find_map(|l| l.strip_prefix("CapabilityBoundingSet="))
            .unwrap()
            .split_whitespace()
            .collect()
    }

    // Joining a namespace needs CAP_SYS_ADMIN, and emptying the bounding set before the uid changes needs CAP_SETPCAP: the
    // helper has both and nothing it does not use. The provisioning service makes the namespaces (SYS_ADMIN) and answers DNS
    // in them on port 53 (NET_BIND_SERVICE), and keeps their descriptors across its own restarts.
    #[test]
    fn the_added_capabilities_are_the_ones_the_namespace_steps_use_and_the_store_keeps_the_namespaces()
     {
        let spawn = service_unit();
        let caps = caps_of(&spawn);
        for want in [
            "CAP_SYS_ADMIN",
            "CAP_SETPCAP",
            "CAP_SETUID",
            "CAP_NET_ADMIN",
        ] {
            assert!(caps.contains(&want), "{want} in {caps:?}");
        }
        let prov = provision_service_unit();
        let caps = caps_of(&prov);
        for want in ["CAP_SYS_ADMIN", "CAP_NET_BIND_SERVICE", "CAP_NET_ADMIN"] {
            assert!(caps.contains(&want), "{want} in {caps:?}");
        }
        assert!(
            !caps.contains(&"CAP_SETPCAP"),
            "the provisioning service never drops a bounding set"
        );
        let s = section(&prov, "Service");
        assert!(
            s.contains("FileDescriptorStoreMax=4096\n") && s.contains("NotifyAccess=main\n"),
            "{s}"
        );
        // Still hardened as before: no new privileges for the provisioning service, strict filesystem.
        assert!(s.contains("NoNewPrivileges=yes\n") && s.contains("ProtectSystem=strict\n"));
    }

    // The rules of the namespace mode are replayed at boot like the egress rules, and know nothing of Docker: ordering them after
    // `docker.service` while `Before=network.target` is a cycle (Docker starts after network-online), and systemd drops a job.
    #[test]
    fn the_net_unit_replays_the_rules_and_never_waits_for_docker() {
        let u = net_unit();
        let s = section(&u, "Service");
        assert!(
            s.contains("ExecStart=/usr/sbin/nft -f /etc/atlas-crew/netns.nft\n"),
            "{s}"
        );
        assert!(
            s.contains("ExecReload=/usr/sbin/nft -f /etc/atlas-crew/netns.nft\n"),
            "{s}"
        );
        let unit = section(&u, "Unit");
        assert!(unit.contains("ConditionPathExists=/etc/atlas-crew/netns.nft\n"));
        assert!(unit.contains("Before=network.target\n"));
        assert!(!u.contains("docker") && !u.contains("iptables"), "{u}");
    }

    // Docker's drop policy gets its accepts from a unit that runs after Docker (and not before the network), each checked before it
    // is inserted, only when DOCKER-USER exists, and only for the connection mark the crewmates' chains set.
    #[test]
    fn the_docker_accepts_come_from_their_own_unit_after_docker_and_match_the_mark_not_the_interface()
     {
        let u = net_docker_unit();
        let unit = section(&u, "Unit");
        for want in [
            "After=docker.service\n",
            "PartOf=docker.service\n",
            "ConditionPathExists=/etc/atlas-crew/netns.nft\n",
        ] {
            assert!(unit.contains(want), "{want} in {unit}");
        }
        assert!(!unit.contains("Before=network.target"), "{unit}");
        assert!(section(&u, "Install").contains("WantedBy=docker.service\n"));
        let s = section(&u, "Service");
        assert!(
            s.contains("iptables -w 5 -S DOCKER-USER >/dev/null 2>&1 || exit 0"),
            "{s}"
        );
        assert!(
            s.contains("-C DOCKER-USER $d vh-+ -m connmark --mark 0xa71a -j ACCEPT"),
            "{s}"
        );
        assert!(
            s.contains("-I DOCKER-USER 1 $d vh-+ -m connmark --mark 0xa71a -j ACCEPT"),
            "{s}"
        );
        assert!(
            !s.contains("-i vh-+ -j ACCEPT"),
            "an accept of a whole interface: {s}"
        );
    }

    // Uninstall leaves no namespace, veth, table or accept behind.
    #[test]
    fn uninstall_takes_the_namespace_mode_out_with_its_tables_veths_and_docker_accepts() {
        let sh = uninstall_script();
        for want in [
            "nft delete table inet atlas_crew_net",
            "nft delete table ip atlas_crew_nat",
            "ip link del",
            "iptables -w 5 -D DOCKER-USER $d vh-+ -m connmark --mark 0xa71a -j ACCEPT",
            "/etc/systemd/system/atlas-crew-net.service",
            "/etc/systemd/system/atlas-crew-net-docker.service",
            "apparmor_parser -R /etc/apparmor.d/atlas-crew-rootlesskit",
            "/etc/sysctl.d/61-atlas-crew-userns.conf",
            "/usr/local/lib/atlas-crew/engines/docker",
            "/etc/atlas-crew/netns.nft",
            "/etc/atlas-crew/netns.json",
            "/etc/sysctl.d/62-atlas-crew-forward.conf",
        ] {
            assert!(sh.contains(want), "{want} in {sh}");
        }
        // The veths go after the users' processes end (a namespace is held by them) and before `/etc/atlas-crew` is removed.
        let at = |n: &str| sh.find(n).unwrap_or_else(|| panic!("{n}"));
        assert!(
            at("pkill -KILL") < at("ip link del")
                && at("ip link del") < at("rm -rf /var/lib/atlas-cm")
        );
    }

    // The mode is decided on the server, after the units exist and before the helpers start and any crewmate is provisioned.
    #[test]
    fn the_namespace_mode_is_decided_before_the_helpers_start_and_the_crewmates_are_provisioned() {
        let ids = vec!["3f2a9c1e-5b7d-4e0a-9d11-0123456789ab".to_string()];
        let opts = NetOpts {
            prefix: Some("10.77.0.0/16".into()),
            off: false,
            ..NetOpts::default()
        };
        let acts = install_actions_with(&acct(), &ids, &[], &opts);
        let run_at = |needle: &str| {
            acts.iter()
                .position(|a| matches!(a, Action::Run(sh) if sh.contains(needle)))
                .unwrap_or_else(|| panic!("{needle}"))
        };
        let setup = run_at("crew-spawn --net-setup --net-prefix '10.77.0.0/16'");
        assert!(setup < run_at("systemctl restart atlas-crew-spawn.socket"));
        assert!(setup < run_at("--provision-user"));
        // The staged binary is the one that decides (the live one may predate the units).
        let Action::Run(sh) = &acts[setup] else {
            unreachable!()
        };
        assert!(sh.contains("atlas.new"), "{sh}");
        // Without the options: no package step, the plain self-test.
        let plain = install_actions(&acct(), &[], &[]);
        assert!(
            !plain
                .iter()
                .any(|a| matches!(a, Action::Run(sh) if sh.contains("uidmap")))
        );
        assert!(
            plain
                .iter()
                .any(|a| matches!(a, Action::Run(sh) if sh.ends_with("crew-spawn --net-setup")))
        );
        // A prefix is one quoted word whatever it contains.
        let evil = net_setup_step(&NetOpts {
            prefix: Some("1.2.3.4/8'; rm -rf / #".into()),
            ..Default::default()
        });
        assert!(
            evil.contains("--net-prefix '1.2.3.4/8; rm -rf / #'"),
            "{evil}"
        );
    }

    // ---- the containers unit (#1003) ----------------------------------------------------------------------------------

    /// The text of the unit file `name` among what an install writes.
    fn written<'a>(acts: &'a [Action], name: &str) -> Option<&'a str> {
        acts.iter().find_map(|a| match a {
            Action::Write { file, contents } if file.ends_with(name) => Some(contents.as_str()),
            _ => None,
        })
    }

    fn with(mode: ContainersMode) -> Vec<Action> {
        install_actions_with(
            &acct(),
            &[],
            &[],
            &NetOpts {
                containers: mode,
                ..NetOpts::default()
            },
        )
    }

    // The point of the separate unit: an install with `--containers` writes the spawn helper's unit byte for byte as one
    // without, with every protection the daemons would have needed given up (`RestrictSUIDSGID`, `ProtectKernelTunables`,
    // `ProtectControlGroups`, a writable `/sys/fs/cgroup`) still in it.
    #[test]
    fn the_spawn_unit_keeps_its_hardening_on_a_server_installed_with_containers_and_on_one_without()
    {
        for mode in [
            ContainersMode::Off,
            ContainersMode::Install,
            ContainersMode::Refresh,
        ] {
            let acts = with(mode);
            let unit = written(&acts, "atlas-crew-spawn.service").unwrap();
            assert_eq!(unit, service_unit(), "{mode:?}");
            for want in [
                "RestrictSUIDSGID=yes\n",
                "ProtectKernelTunables=yes\n",
                "ProtectControlGroups=yes\n",
                "ProtectKernelModules=yes\n",
                "ProtectSystem=strict\n",
                "SystemCallFilter=~mount umount2 pivot_root move_mount fsopen fsmount fsconfig fspick open_tree mount_setattr\n",
            ] {
                assert!(unit.contains(want), "{mode:?}: {want} missing in {unit}");
            }
            // The only cgroup path it may write is its own unit's subtree, never the hierarchy and never the containers unit's.
            let rw = unit
                .lines()
                .find_map(|l| l.strip_prefix("ReadWritePaths="))
                .unwrap();
            let cg: Vec<&str> = rw
                .split(' ')
                .filter(|p| p.contains("/sys/fs/cgroup"))
                .collect();
            assert_eq!(
                cg,
                ["-/sys/fs/cgroup/system.slice/atlas-crew-spawn.service"],
                "{mode:?}: {rw}"
            );
            assert!(!unit.contains("CAP_SYS_MODULE") && !unit.contains("atlas-crew-containers"));
        }
    }

    // The containers unit is written only when asked for (or already there), never on a plain install.
    #[test]
    fn the_containers_units_are_written_only_with_containers_and_refreshed_where_they_exist() {
        let off = with(ContainersMode::Off);
        assert!(written(&off, "atlas-crew-containers.service").is_none());
        assert!(written(&off, "atlas-crew-containers.socket").is_none());
        assert!(!off.iter().any(|a| matches!(a, Action::Run(sh) if sh.contains("atlas-crew-containers") || sh.contains("dpkg-statoverride"))));
        let on = with(ContainersMode::Install);
        assert_eq!(
            written(&on, "atlas-crew-containers.service").unwrap(),
            containers_service_unit()
        );
        assert_eq!(
            written(&on, "atlas-crew-containers.socket").unwrap(),
            containers_socket_unit(&acct())
        );
        let run_at = |acts: &[Action], needle: &str| {
            acts.iter()
                .position(|a| matches!(a, Action::Run(sh) if sh.contains(needle)))
        };
        let write_at = |acts: &[Action], name: &str| {
            acts.iter()
                .position(|a| matches!(a, Action::Write { file, .. } if file.ends_with(name)))
        };
        // The group and the restriction of rootlesskit come before the daemons can run; the units before they start.
        let group = run_at(&on, "dpkg-statoverride --update --add root $g 0750").unwrap();
        let sock = write_at(&on, "atlas-crew-containers.socket").unwrap();
        let svc = write_at(&on, "atlas-crew-containers.service").unwrap();
        let enable = run_at(&on, "enable atlas-crew-containers.socket").unwrap();
        let restart = run_at(&on, "restart atlas-crew-containers.socket").unwrap();
        let try_restart = run_at(&on, "try-restart atlas-crew-containers.service").unwrap();
        assert!(
            group < sock && sock < svc && svc < enable && enable < restart && restart < try_restart
        );
        // The install of the other helpers' units and sockets is not reordered by it: the containers part is after theirs.
        assert!(
            write_at(&on, "atlas-crew-provision.service").unwrap() < group
                && run_at(&on, "restart atlas-crew-provision.socket").unwrap() < group
        );
        // The service is socket-activated, never enabled itself.
        assert!(!on.iter().any(
            |a| matches!(a, Action::Run(sh) if sh.ends_with("enable atlas-crew-containers.service"))
        ));
        // A refresh rewrites the units and repeats the group step (idempotent: it covers a rootlesskit that appeared since).
        let refresh = with(ContainersMode::Refresh);
        assert!(written(&refresh, "atlas-crew-containers.service").is_some());
        assert!(run_at(&refresh, "dpkg-statoverride").is_some());
        assert!(run_at(&refresh, "restart atlas-crew-containers.socket").is_some());
    }

    // The containers unit: its own socket (and a path of its own), the bounding set the issue names and nothing the spawn helper's
    // hardening is for, the delegated cgroup tree the daemons' limits live in.
    #[test]
    fn the_containers_unit_has_its_own_socket_six_capabilities_and_a_delegated_cgroup_tree() {
        let sock = containers_socket_unit(&acct());
        for want in [
            "ListenStream=/run/atlas-crew/containers.sock\n",
            "SocketUser=root\n",
            "SocketGroup=atlas-crew\n",
            "SocketMode=0660\n",
            "WantedBy=sockets.target",
        ] {
            assert!(sock.contains(want), "{want} in {sock}");
        }
        for other in [socket_unit(&acct()), provision_socket_unit(&acct())] {
            let path = |u: &str| {
                u.lines()
                    .find(|l| l.starts_with("ListenStream="))
                    .unwrap()
                    .to_string()
            };
            assert_ne!(path(&sock), path(&other), "two units on one socket");
        }
        let u = containers_service_unit();
        let mut caps = caps_of(&u);
        caps.sort();
        assert_eq!(
            caps,
            [
                "CAP_CHOWN",
                "CAP_DAC_OVERRIDE",
                "CAP_KILL",
                "CAP_SETGID",
                "CAP_SETUID",
                "CAP_SYS_ADMIN"
            ]
        );
        let s = section(&u, "Service");
        for want in [
            "User=root\n",
            "ExecStart=/usr/local/lib/atlas-crew/atlas crew-spawn --containers\n",
            "Delegate=memory pids cpu io\n",
            "DelegateSubgroup=helper\n",
            "ProtectSystem=strict\n",
            "ReadWritePaths=/var/lib/atlas-cm\n",
        ] {
            assert!(s.contains(want), "{want} in {s}");
        }
        // The cgroup is not bind mounted: runc's `openat2(RESOLVE_NO_XDEV)` below the daemon's cgroup would fail across it.
        assert!(!s.contains("/sys/fs/cgroup"), "{s}");
        assert!(section(&u, "Unit").contains("Requires=atlas-crew-containers.socket\n"));
        assert!(
            !u.contains("[Install]"),
            "socket-activated: the service is never enabled itself"
        );
        // What the daemons need and the spawn helper must never give up: the unit does not carry the three, so an `extra` of the
        // helper's text is not copied here by accident, and it has no `NoNewPrivileges` (newuidmap).
        for gone in [
            "RestrictSUIDSGID",
            "ProtectKernelTunables",
            "ProtectControlGroups",
            "NoNewPrivileges",
            "SystemCallFilter",
            "MemoryDenyWriteExecute",
        ] {
            assert!(!u.contains(gone), "{gone} in {u}");
        }
    }

    /// Run `script` with `PATH` set to a directory of `stubs` (name, body) and the few tools the script itself uses.
    #[cfg(unix)]
    fn run_script(script: &str, stubs: &[(&str, &str)]) -> (i32, String, tempfile::TempDir) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for tool in [
            "cat", "ls", "awk", "readlink", "id", "sort", "cut", "sed", "grep", "tr", "head",
        ] {
            let real = ["/bin", "/usr/bin"]
                .iter()
                .map(|d| std::path::Path::new(d).join(tool))
                .find(|p| p.exists())
                .unwrap();
            let _ = std::os::unix::fs::symlink(real, dir.path().join(tool));
        }
        for (name, body) in stubs {
            let p = dir.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .env_clear()
            .env("PATH", dir.path())
            .env("LOG", dir.path().join("log"))
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).into_owned(),
            dir,
        )
    }

    // The checks say everything that is missing, at once, and the install changes nothing before they pass.
    #[cfg(unix)]
    #[test]
    fn the_containers_check_names_every_missing_piece_together_and_passes_when_there_is_none() {
        let (code, said, _d) = run_script(&containers_check_script(Some(0x6000_0000)), &[]);
        assert_eq!(code, 1, "{said}");
        for want in [
            "uidmap",
            "rootless Docker",
            "compose plugin",
            "dpkg-statoverride",
        ] {
            assert!(said.contains(want), "{want} in {said}");
        }
        // Each piece present: none of the package messages is left (the kernel settings are the machine's own).
        let ok = "exit 0";
        let (_, said, _d) = run_script(
            &containers_check_script(Some(0x6000_0000)),
            &[
                ("newuidmap", ok),
                ("newgidmap", ok),
                ("dockerd-rootless.sh", ok),
                ("rootlesskit", ok),
                ("docker", ok),
                ("dpkg-statoverride", ok),
            ],
        );
        for gone in [
            "uidmap",
            "rootless Docker",
            "compose plugin",
            "dpkg-statoverride is missing",
        ] {
            assert!(!said.contains(gone), "{gone} in {said}");
        }
    }

    // F3a: a directory service in nsswitch.conf makes the install ask for a base, and the base's text is checked at the install.
    // (The check reads the real /etc/nsswitch.conf: the Linux machines this runs on do not list sss, winbind or ldap for ids.)
    #[test]
    fn the_subid_base_option_is_checked_and_reaches_the_server_s_setup() {
        assert_eq!(parse_subid_base("0x60000000"), Ok(0x6000_0000));
        assert_eq!(parse_subid_base("1610612736"), Ok(0x6000_0000));
        for bad in ["0x60000001", "abc", "0", "2147483648"] {
            assert!(parse_subid_base(bad).is_err(), "{bad}");
        }
        let sh = net_setup_step(&NetOpts {
            subid_base: Some(0x6000_0000),
            ..NetOpts::default()
        });
        assert!(sh.ends_with("--net-setup --subid-base 1610612736"), "{sh}");
        assert!(!net_setup_step(&NetOpts::default()).contains("subid"));
        // The check names a directory service unless a base is given.
        let with_base = containers_check_script(Some(0x6000_0000));
        let without = containers_check_script(None);
        assert!(!with_base.contains("source other than files"));
        assert!(without.contains("source other than files") && without.contains("--subid-base"));
    }

    // rootlesskit is restricted to the daemons' group, and a override somebody else made is never replaced.
    #[cfg(unix)]
    #[test]
    fn rootlesskit_is_given_to_the_containers_group_and_a_foreign_override_is_left_alone() {
        let log = "echo \"$@\" >> \"$LOG\"";
        fn tools(statoverride: &str) -> [(&str, &str); 4] {
            [
                ("sudo", "exec \"$@\""),
                ("getent", "exit 0"),
                ("rootlesskit", "exit 0"),
                ("dpkg-statoverride", statoverride),
            ]
        }
        // No override yet: it is added, for the real path of the binary.
        let none = format!("{log}; exit 0");
        let (code, said, d) = run_script(&containers_group_step(), &tools(&none));
        assert_eq!(code, 0, "{said}");
        let logged = std::fs::read_to_string(d.path().join("log")).unwrap();
        let add = format!(
            "--update --add root atlas-crew-ctr 0750 {}",
            std::fs::canonicalize(d.path().join("rootlesskit"))
                .unwrap()
                .display()
        );
        assert!(logged.lines().any(|l| l == add), "{logged}");
        // F6: and always the path the AppArmor profile names, whether or not a copy is there on this machine.
        assert!(
            logged
                .lines()
                .any(|l| l.ends_with("--add root atlas-crew-ctr 0750 /usr/bin/rootlesskit")),
            "{logged}"
        );
        // Every directory the daemon looks `rootlesskit` up in is looked at.
        for dir in atlas_host::crew::spawn::containers::DAEMON_PATH.split(':') {
            assert!(containers_group_step().contains(dir), "{dir}");
        }
        // Somebody's own override on the binary: neither replaced nor reported as done.
        let foreign = format!("{log}; [ \"$1\" = --list ] && echo \"root docker 0750 $2\"; exit 0");
        let (code, said, d) = run_script(&containers_group_step(), &tools(&foreign));
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("dpkg-statoverride already"), "{said}");
        let logged = std::fs::read_to_string(d.path().join("log")).unwrap();
        assert!(!logged.contains("--add"), "{logged}");
        // Ours already there: nothing is added again.
        let ours =
            format!("{log}; [ \"$1\" = --list ] && echo \"root atlas-crew-ctr 750 $2\"; exit 0");
        let (code, said, d) = run_script(&containers_group_step(), &tools(&ours));
        assert_eq!(code, 0, "{said}");
        assert!(
            !std::fs::read_to_string(d.path().join("log"))
                .unwrap()
                .contains("--add")
        );
    }

    // F6: a group of that name that somebody is in would be given rootlesskit by the override: refused, nothing changed.
    #[cfg(unix)]
    #[test]
    fn a_group_of_that_name_with_members_is_refused_before_anything_changes() {
        let stubs = [
            ("sudo", "echo sudo \"$@\" >> \"$LOG\"; exit 0"),
            ("getent", "echo 'atlas-crew-ctr:x:988:alice'"),
            ("rootlesskit", "exit 0"),
            ("dpkg-statoverride", "echo \"$@\" >> \"$LOG\""),
        ];
        let (code, said, d) = run_script(&containers_group_step(), &stubs);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("has members"), "{said}");
        assert!(
            !d.path().join("log").exists(),
            "nothing ran: {:?}",
            std::fs::read_to_string(d.path().join("log"))
        );
    }

    // F6a: accounts that have the group as their primary group are its members too.
    #[cfg(unix)]
    #[test]
    fn a_group_that_is_somebodys_primary_group_is_refused_too() {
        let stubs = [
            ("sudo", "echo sudo \"$@\" >> \"$LOG\"; exit 0"),
            (
                "getent",
                "case $1 in group) echo 'atlas-crew-ctr:x:988:';; passwd) echo 'bob:x:1000:988::/home/bob:/bin/sh'; echo 'root:x:0:0::/root:/bin/sh';; esac",
            ),
            ("rootlesskit", "exit 0"),
            ("dpkg-statoverride", "echo \"$@\" >> \"$LOG\""),
        ];
        let (code, said, d) = run_script(&containers_group_step(), &stubs);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("primary group"), "{said}");
        assert!(!d.path().join("log").exists());
    }

    /// The pre-flight script against a scratch `netns.json` and `nsswitch.conf`; stubs that log whatever would change something.
    #[cfg(unix)]
    fn preflight(
        base: Option<u32>,
        netns: Option<&str>,
        nsswitch: &str,
        more: &[(&str, &str)],
    ) -> (i32, String, tempfile::TempDir) {
        preflight_accounts(base, netns, nsswitch, ("", ""), &[], more)
    }

    /// [`preflight`] with the contents of the scratch `passwd` and `group`, and the userdb files (`<dir>/<name>`, `dir` one of
    /// `d1` and `d2`; a third directory, `d3`, is never there).
    #[cfg(unix)]
    fn preflight_accounts(
        base: Option<u32>,
        netns: Option<&str>,
        nsswitch: &str,
        (passwd, group): (&str, &str),
        userdb: &[&str],
        more: &[(&str, &str)],
    ) -> (i32, String, tempfile::TempDir) {
        let files = tempfile::tempdir().unwrap();
        let state = files.path().join("netns.json");
        if let Some(n) = netns {
            std::fs::write(&state, n).unwrap();
        }
        let ns = files.path().join("nsswitch.conf");
        std::fs::write(&ns, nsswitch).unwrap();
        std::fs::write(files.path().join("passwd"), passwd).unwrap();
        std::fs::write(files.path().join("group"), group).unwrap();
        for f in userdb {
            let p = files.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "{}").unwrap();
        }
        let mut stubs = vec![
            (
                "sudo",
                "{ [ \"$1\" = cat ] || [ \"$1\" = ls ]; } && exec \"$@\"; echo sudo \"$@\" >> \"$LOG\"; exit 0",
            ),
            (
                "dpkg-statoverride",
                "[ \"$1\" = --list ] || echo \"$@\" >> \"$LOG\"",
            ),
        ];
        stubs.extend_from_slice(more);
        let at = |name: &str| files.path().join(name).display().to_string();
        let dirs = [at("d1"), at("d2"), at("d3")];
        let sh = containers_check_script_at(
            base,
            &AccountFiles {
                net_state: &state.display().to_string(),
                nsswitch: &ns.display().to_string(),
                passwd: &at("passwd"),
                group: &at("group"),
                userdb: &dirs.iter().map(String::as_str).collect::<Vec<_>>(),
            },
        );
        let (code, said, d) = run_script(&sh, &stubs);
        drop(files);
        (code, said, d)
    }

    // #1127: `compat` with a line starting with `+` in passwd or group pulls NIS accounts no file lists: the pre-flight asks for a
    // base, like the provisioning service (`a_plus_line_behind_compat_needs_a_base`), and not for what is not NIS.
    #[cfg(unix)]
    #[test]
    fn the_preflight_asks_for_a_base_for_a_plus_line_behind_compat() {
        let compat = "passwd: compat systemd\ngroup: compat systemd\n";
        for (passwd, group) in [
            ("+::::::\n", ""),
            ("root:x:0:0:::\n+@staff::::::\n", ""),
            ("", "staff:x:50:\n+:::\n"),
            ("", "+@netgroup:::\n"),
        ] {
            let (code, said, _d) =
                preflight_accounts(None, None, compat, (passwd, group), &[], &[]);
            assert_eq!(code, 1, "{passwd}{group}: {said}");
            assert!(said.contains("accounts come from NIS"), "{said}");
            // The admin's base, given now or recorded before, is what lets it through.
            let (_, said, _d) =
                preflight_accounts(Some(0x6000_0000), None, compat, (passwd, group), &[], &[]);
            assert!(!said.contains("NIS"), "{said}");
            let (_, said, _d) = preflight_accounts(
                None,
                Some("{\n  \"subid_base\": 1610612736,\n  \"subid_ranges\": {}\n}\n"),
                compat,
                (passwd, group),
                &[],
                &[],
            );
            assert!(!said.contains("NIS"), "{said}");
        }
        for (nsswitch, passwd, group) in [
            ("passwd: files\ngroup: files\n", "+::::::\n", "+:::\n"),
            (compat, "bob:x:2000:100:+:/h:/bin/sh\n", ""),
            (compat, " +::::::\n", ""),
            (compat, "", ""),
        ] {
            let (_, said, _d) = preflight_accounts(None, None, nsswitch, (passwd, group), &[], &[]);
            assert!(!said.contains("NIS"), "{nsswitch}{passwd}: {said}");
        }
    }

    // #1127: any `*.user` or `*.group` record in a userdb directory needs a base, as in the provisioning service
    // (`a_systemd_userdb_record_needs_a_base`); other files and a directory that is not there do not.
    #[cfg(unix)]
    #[test]
    fn the_preflight_asks_for_a_base_for_a_systemd_userdb_record() {
        let nss = "passwd: files systemd\ngroup: files systemd\n";
        for record in ["d1/alice.user", "d2/1610612736.user", "d2/staff.group"] {
            let (code, said, _d) = preflight_accounts(None, None, nss, ("", ""), &[record], &[]);
            assert_eq!(code, 1, "{record}: {said}");
            assert!(
                said.contains("systemd userdb records") && said.contains(&record[..2]),
                "{record}: {said}"
            );
            let (_, said, _d) =
                preflight_accounts(Some(0x6000_0000), None, nss, ("", ""), &[record], &[]);
            assert!(!said.contains("userdb"), "{record}: {said}");
            let (_, said, _d) = preflight_accounts(
                None,
                Some("{\n  \"subid_base\": 1610612736,\n  \"subid_ranges\": {}\n}\n"),
                nss,
                ("", ""),
                &[record],
                &[],
            );
            assert!(!said.contains("userdb"), "{record}: {said}");
        }
        let noise = [
            "d1/README",
            "d1/alice.user.bak",
            "d2/user",
            "d2/alice.users",
        ];
        let (_, said, _d) = preflight_accounts(None, None, nss, ("", ""), &noise, &[]);
        assert!(!said.contains("userdb"), "{said}");
    }

    // F3a: only the sources whose ids a file lists are local; any other one needs the admin's base. A base the server has already
    // recorded stands without the option.
    #[cfg(unix)]
    #[test]
    fn the_preflight_asks_for_a_base_for_every_account_source_a_file_does_not_list() {
        for local in [
            "passwd: files systemd\ngroup: files systemd\n",
            "passwd: compat systemd extrausers\ngroup: compat systemd extrausers\n",
            "passwd: files [SUCCESS=merge] systemd\nhosts: files dns sss\n",
        ] {
            let (_, said, _d) = preflight(None, None, local, &[]);
            assert!(!said.contains("source other than files"), "{local}: {said}");
        }
        for (remote, source) in [
            ("passwd: files cache_oslogin oslogin\n", "cache_oslogin"),
            ("passwd: files systemd\ngroup: files aad\n", "aad"),
            ("passwd: files nis\n", "nis"),
            ("group: files db\n", "db"),
            ("passwd: files [NOTFOUND=return] sss # x\n", "sss"),
            ("passwd: files vendorx\n", "vendorx"),
        ] {
            let (code, said, _d) = preflight(None, None, remote, &[]);
            assert_eq!(code, 1, "{remote}: {said}");
            assert!(said.contains(&format!("({source} in")), "{remote}: {said}");
            // The admin's base, given now or recorded before, is what lets it through.
            let (_, said, _d) = preflight(Some(0x6000_0000), None, remote, &[]);
            assert!(
                !said.contains("source other than files"),
                "{remote}: {said}"
            );
            let (_, said, _d) = preflight(
                None,
                Some("{\n  \"subid_base\": 1610612736,\n  \"subid_ranges\": {}\n}\n"),
                remote,
                &[],
            );
            assert!(
                !said.contains("source other than files"),
                "{remote}: {said}"
            );
        }
    }

    // N2: a base that would move ranges crewmates already have is refused before anything is written, not at the server's setup.
    #[cfg(unix)]
    #[test]
    fn a_base_that_cannot_move_existing_ranges_is_refused_by_the_preflight() {
        let local = "passwd: files\n";
        let with = "{\n  \"subid_ranges\": {\n    \"atlas-cm-aaaaaaaaaaaa\": 0\n  },\n  \"subid_next\": 1\n}\n";
        let (code, said, d) = preflight(Some(0x6000_0000), Some(with), local, &[]);
        assert_eq!(code, 1, "{said}");
        assert!(
            said.contains("already have subuid ranges from 1879048192"),
            "{said}"
        );
        assert!(!d.path().join("log").exists(), "nothing changed");
        // The base they already have is no change, and without ranges any base is fine.
        let same = with.replace(
            "{\n  \"subid_ranges",
            "{\n  \"subid_base\": 1610612736,\n  \"subid_ranges",
        );
        for (base, text) in [
            (0x6000_0000, same.as_str()),
            (0x7000_0000, with),
            (
                0x6000_0000,
                "{\n  \"subid_ranges\": {},\n  \"subid_next\": 0\n}\n",
            ),
        ] {
            let (_, said, _d) = preflight(Some(base), Some(text), local, &[]);
            assert!(!said.contains("cannot move"), "{base:#x}: {said}");
        }
        let (_, said, _d) = preflight(Some(0x6000_0000), None, local, &[]);
        assert!(!said.contains("cannot move"), "{said}");
    }

    // N2: what the group step would refuse is refused by the pre-flight, and a refused install has created, added and
    // restarted nothing.
    #[cfg(unix)]
    #[test]
    fn a_refused_group_or_override_leaves_the_server_untouched_in_the_preflight() {
        let members = (
            "getent",
            "case $1 in group) echo 'atlas-crew-ctr:x:988:alice';; esac",
        );
        let (code, said, d) = preflight(Some(0x6000_0000), None, "passwd: files\n", &[members]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("has members"), "{said}");
        assert!(!d.path().join("log").exists(), "nothing changed");
        let primary = (
            "getent",
            "case $1 in group) echo 'atlas-crew-ctr:x:988:';; passwd) echo 'bob:x:1000:988::/h:/bin/sh';; esac",
        );
        let (code, said, d) = preflight(Some(0x6000_0000), None, "passwd: files\n", &[primary]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("primary group"), "{said}");
        assert!(!d.path().join("log").exists());
        // Somebody else's override on a rootlesskit, which the step would refuse half way through the install.
        let foreign = (
            "dpkg-statoverride",
            "[ \"$1\" = --list ] && echo \"root docker 750 $2\"; [ \"$1\" = --list ] || echo \"$@\" >> \"$LOG\"; exit 0",
        );
        let (code, said, d) = preflight(Some(0x6000_0000), None, "passwd: files\n", &[foreign]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("dpkg-statoverride already"), "{said}");
        assert!(!d.path().join("log").exists());
        // A refresh has no other pre-flight: its own read-only check says the same.
        let (code, said, d) = run_script(
            &containers_group_check_script(),
            &[foreign, ("sudo", "echo sudo \"$@\" >> \"$LOG\"")],
        );
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("dpkg-statoverride already"), "{said}");
        assert!(!d.path().join("log").exists());
        // And with nothing in the way it passes.
        let (code, said, _d) = run_script(&containers_group_check_script(), &[]);
        assert_eq!(code, 0, "{said}");
    }

    // Uninstall takes the group restriction off rootlesskit again, and only an override that names our group.
    #[test]
    fn uninstall_stops_the_containers_unit_removes_its_files_and_the_rootlesskit_restriction() {
        let sh = uninstall_script();
        let at = |n: &str| sh.find(n).unwrap_or_else(|| panic!("{n} in {sh}"));
        for want in [
            "systemctl stop atlas-crew-containers.socket atlas-crew-containers.service",
            "systemctl disable atlas-crew-containers.socket",
            "/etc/systemd/system/atlas-crew-containers.socket /etc/systemd/system/atlas-crew-containers.service",
            "/sys/fs/cgroup/system.slice/atlas-crew-containers.service/cm-*/cgroup.kill",
            "dpkg-statoverride --remove",
            "groupdel atlas-crew-ctr",
        ] {
            assert!(sh.contains(want), "{want} in {sh}");
        }
        // The daemons' leaves end and the users go before the unit and the group do.
        assert!(at("cgroup.kill") < at("userdel"));
        assert!(at("userdel") < at("systemctl stop atlas-crew-containers"));
        assert!(at("systemctl stop atlas-crew-containers") < at("groupdel"));
        // Only what is ours: an override naming another group is not matched.
        assert!(sh.contains("$2==\"atlas-crew-ctr\""));
    }
}
