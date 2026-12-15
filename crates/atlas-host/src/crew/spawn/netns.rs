//! A network namespace per crewmate (#968, #969): its own loopback, a veth to the host, and the egress chain on the
//! host side of that veth. Design: `docs/architecture/crew-autonomous-organizations/crew-network-and-containers.md`.
//!
//! What lives where:
//!
//! * this module, **plain data**: the address plan ([`Prefix`], [`NetAddr`]), the state file ([`NetState`], `netns.json`),
//!   the nftables text ([`netns_ruleset`]), the resolver split ([`resolvers_of`]) and the route check ([`route_overlap`]);
//! * [`Namespaces`] (Linux): the namespaces the provisioning service holds, one file descriptor each, kept across a restart
//!   of the service by systemd's file descriptor store ([`fdstore`]);
//! * [`DnsForwarder`]: answers a crewmate's lookups on the loopback address its `resolv.conf` names (systemd-resolved's stub,
//!   `127.0.0.53`, is the host's loopback, not the crewmate's), sending them out through the crewmate's own veth so the
//!   chain judges them like every other packet.
//!
//! The spawn helper joins a crewmate's namespace in the child it forks, before it changes uid ([`super::exec`]); nothing
//! of the crewmate runs in the host's namespace once the server is in namespace mode.

use std::collections::BTreeMap;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::layout::{COMPAT_SOURCE, GUARD_PORTS, HOOK_PORT, USERDB_SUFFIXES};
use super::provision::{NEVER, NEVER6, Policy, deny_rules, dns_rules, port_rules};
use super::validate::{Refused, slug_of};

use super::layout::LOCAL_ACCOUNT_SOURCES;
pub use super::layout::{
    FORWARD_SYSCTL_FILE, HOST_IF_PREFIX, NAT_TABLE, NET_MARK, NET_RULES_FILE, NET_STATE_FILE,
    NET_TABLE, SUBID_BASE, check_subid_base,
};
/// RFC 2544's benchmark range: never routed on the internet, in none of [`NEVER`], not used by a cloud's own network.
pub const DEFAULT_PREFIX: &str = "198.18.0.0/15";
/// The crewmate's side of its veth, inside its namespace.
pub const PEER_IF: &str = "vc";
/// How many blocks fit between [`SUBID_BASE`] and 2^31.
pub const SUBID_RANGES: u32 = (0x8000_0000 - SUBID_BASE) / SUBID_COUNT;
/// Width of one crewmate's subuid/subgid range.
pub const SUBID_COUNT: u32 = 65_536;
/// systemd's "foreign" uid range (`0x7FFE0000` to `0x7FFEFFFF`, v257 and later): the ids of a container image's own users when
/// the image is mapped by `systemd-nspawn` and `mountfsd`. Never part of a crewmate's range.
pub const FOREIGN_UIDS: std::ops::Range<u32> = 0x7FFE_0000..0x7FFF_0000;

/// A block of addresses the crewmates' `/30`s are cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefix {
    base: u32,
    len: u8,
}

impl Prefix {
    /// `198.18.0.0/15`. The length is 8 to 26 (at least 16 crewmates fit) and the address must be the start of its block.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (addr, len) = text
            .trim()
            .split_once('/')
            .ok_or_else(|| format!("{text:?} is not an address range (a.b.c.d/n)"))?;
        let ip: Ipv4Addr = addr
            .parse()
            .map_err(|_| format!("{text:?}: {addr:?} is not an IPv4 address"))?;
        let len: u8 = len
            .parse()
            .map_err(|_| format!("{text:?}: no prefix length"))?;
        if !(8..=26).contains(&len) {
            return Err(format!(
                "{text:?}: a prefix of /{len} is outside /8 to /26 (each crewmate takes a /30)"
            ));
        }
        let base = u32::from(ip);
        if base & !mask(len) != 0 {
            return Err(format!(
                "{text:?} is not the start of its block ({}/{len})",
                Ipv4Addr::from(base & mask(len))
            ));
        }
        Ok(Self { base, len })
    }

    /// How many crewmates fit: one `/30` each.
    pub fn slots(&self) -> u32 {
        1 << (30 - self.len)
    }

    /// The gateway (host side) and the crewmate's own address of `slot`.
    pub fn pair(&self, slot: u32) -> Option<(Ipv4Addr, Ipv4Addr)> {
        (slot < self.slots()).then(|| {
            let net = self.base + slot * 4;
            (Ipv4Addr::from(net + 1), Ipv4Addr::from(net + 2))
        })
    }

    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        u32::from(ip) & mask(self.len) == self.base
    }
}

impl std::fmt::Display for Prefix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", Ipv4Addr::from(self.base), self.len)
    }
}

fn mask(len: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(len)).unwrap_or(0)
}

/// Where one crewmate sits on the host's side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetAddr {
    /// The host's end: where hostd listens for this crewmate (the hook port and its capture proxy).
    pub gateway: Ipv4Addr,
    /// The crewmate's own address; what its packets are sent from.
    pub peer: Ipv4Addr,
    /// The host's interface (`vh-<slug>`).
    pub host_if: String,
}

/// The host interface of `user`.
pub fn host_if(user: &str) -> Result<String, Refused> {
    Ok(format!("{HOST_IF_PREFIX}{}", slug_of(user)?))
}

/// `netns.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetState {
    pub version: u32,
    /// Whether crewmates run in namespaces. Written by the install after its self-test; false (or no file) is the mode
    /// every server had before: the crewmate shares the host's loopback behind its `meta skuid` chain.
    pub enabled: bool,
    /// The block the `/30`s come from.
    pub prefix: String,
    /// Slot of every crewmate that has one. Freed when the crewmate is deleted.
    #[serde(default)]
    pub slots: BTreeMap<String, u32>,
    /// The range index (a block of [`SUBID_COUNT`] above [`SUBID_BASE`]) of every crewmate that was given one. Kept after the
    /// crewmate is deleted: an index is never given twice, so a later crewmate cannot own files or processes the earlier one
    /// left in a container.
    #[serde(default)]
    pub subid_ranges: BTreeMap<String, u32>,
    /// The next index no crewmate has had.
    #[serde(default)]
    pub subid_next: u32,
    /// The first id of the block the ranges are cut from, set by the admin (`atlas crew install --subid-base`); `None` is
    /// [`SUBID_BASE`], which is only given on a server whose accounts are all local ([`remote_accounts`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subid_base: Option<u32>,
}

impl Default for NetState {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            enabled: false,
            prefix: DEFAULT_PREFIX.to_string(),
            slots: BTreeMap::new(),
            subid_ranges: BTreeMap::new(),
            subid_next: 0,
            subid_base: None,
        }
    }
}

impl NetState {
    const VERSION: u32 = 1;

    /// The file at `path`: no file is the default (namespace mode off); a file that cannot be read is an error, never the
    /// default (an unreadable record must not quietly put every crewmate back on the host's loopback).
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
                    "{}: {e} (remove the file to turn namespaces off)",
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
        state.prefix().map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            )
        })?;
        // A base that is not one `--subid-base` could have set would wrap the ranges into ids of real users, or shift every block.
        if let Some(base) = state.subid_base {
            check_subid_base(base).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: subid_base: {e}", path.display()),
                )
            })?;
        }
        // A range index outside the block would wrap into ids of real users: a corrupt or tampered file is refused, never read.
        if state.subid_next > state.subid_blocks()
            || state
                .subid_ranges
                .values()
                .any(|i| *i >= state.subid_blocks())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: a subuid range index is out of bounds", path.display()),
            ));
        }
        Ok(state)
    }

    /// Hold the file's lock (`netns.lock` beside it, `flock`) until the guard is dropped. Whoever reads the state, changes it and writes it
    /// back (the provisioning service for every crewmate, `crew install`'s `--net-setup`) takes it first, so two of them never
    /// write back an older address or range counter over the other's.
    pub fn lock(path: &Path) -> io::Result<NetLock> {
        use std::os::fd::AsRawFd;
        // A name of its own (the first build with a lock used `netns.json.lock`, created 0644): a crewmate that opened that one keeps a
        // descriptor of it across an update, and has nothing to do with this inode.
        let lock = path.with_extension("lock");
        // Root's alone: a crewmate that could open this file could hold the lock and freeze the provisioning service.
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&lock)?;
        // On the descriptor, not the path: nothing can be swapped in between.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        // SAFETY: flock on a descriptor this function owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(NetLock(file))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut data = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        data.push(b'\n');
        atlas_core::fs::write_atomic(path, &data, atlas_core::fs::Mode::OwnerOnly)
    }

    pub fn prefix(&self) -> Result<Prefix, String> {
        Prefix::parse(&self.prefix)
    }

    /// The slot of `user`: the one it has, else the lowest free one.
    pub fn slot_for(&mut self, user: &str) -> Result<u32, String> {
        slug_of(user).map_err(|e| e.to_string())?;
        if let Some(s) = self.slots.get(user) {
            return Ok(*s);
        }
        let taken: std::collections::BTreeSet<u32> = self.slots.values().copied().collect();
        let max = self.prefix()?.slots();
        let slot = (0..max)
            .find(|s| !taken.contains(s))
            .ok_or_else(|| format!("all {max} addresses of {} are taken", self.prefix))?;
        self.slots.insert(user.to_string(), slot);
        Ok(slot)
    }

    /// Where `user` sits, if it has a slot.
    pub fn addr_of(&self, user: &str) -> Option<NetAddr> {
        let slot = *self.slots.get(user)?;
        let (gateway, peer) = self.prefix().ok()?.pair(slot)?;
        Some(NetAddr {
            gateway,
            peer,
            host_if: host_if(user).ok()?,
        })
    }

    /// The first id of the block the ranges are cut from.
    pub fn subid_base(&self) -> u32 {
        self.subid_base.unwrap_or(SUBID_BASE)
    }

    /// How many ranges fit between [`NetState::subid_base`] and 2^31.
    pub fn subid_blocks(&self) -> u32 {
        0x8000_0000u32.saturating_sub(self.subid_base()) / SUBID_COUNT
    }

    /// The subuid/subgid range of `user`: `(start, count)`, when it was given one.
    pub fn subids_of(&self, user: &str) -> Option<(u32, u32)> {
        let index = *self.subid_ranges.get(user)?;
        let start = index
            .checked_mul(SUBID_COUNT)
            .and_then(|o| self.subid_base().checked_add(o))?;
        (index < self.subid_blocks()).then_some((start, SUBID_COUNT))
    }

    /// The range of `user`: the one it has, else the next that no crewmate ever had and that overlaps none of `taken`: what
    /// `/etc/subuid` and `/etc/subgid` give to someone else, the ids of every local account and group, the id ranges a directory
    /// service maps ([`idmap_ranges`]). The foreign range of systemd is never given.
    pub fn subids_for(&mut self, user: &str, taken: &[(u32, u32)]) -> Result<(u32, u32), String> {
        slug_of(user).map_err(|e| e.to_string())?;
        let overlaps = |start: u32| {
            let end = start.saturating_add(SUBID_COUNT);
            taken
                .iter()
                .find(|(s, c)| *s < end && start < s.saturating_add(*c))
        };
        // The range it has is checked again every time: a root tool or the admin may have written an overlapping line since.
        if let Some((start, count)) = self.subids_of(user) {
            return match overlaps(start) {
                Some((s, c)) => Err(format!(
                    "the range {start}-{} of this crewmate overlaps {s}:{c} (/etc/subuid, /etc/subgid, an account or group of this machine, or an id range of its directory service)",
                    start.saturating_add(count) - 1
                )),
                None => Ok((start, count)),
            };
        }
        let (base, blocks) = (self.subid_base(), self.subid_blocks());
        let mut index = self.subid_next;
        while index < blocks {
            let Some(start) = index
                .checked_mul(SUBID_COUNT)
                .and_then(|o| base.checked_add(o))
            else {
                break;
            };
            index += 1;
            if overlaps(start).is_some() || FOREIGN_UIDS.contains(&start) {
                continue;
            }
            self.subid_ranges.insert(user.to_string(), index - 1);
            self.subid_next = index;
            return Ok((start, SUBID_COUNT));
        }
        Err(format!("all {blocks} subuid ranges are used"))
    }
}

/// The sources `nsswitch.conf` names for passwd and group, in order, without the `[NOTFOUND=return]` actions between them.
fn account_sources(nsswitch: &str) -> Vec<String> {
    nsswitch
        .lines()
        .map(|l| l.split('#').next().unwrap_or_default())
        .filter_map(|l| l.split_once(':'))
        .filter(|(db, _)| matches!(db.trim(), "passwd" | "group"))
        .flat_map(|(_, sources)| {
            // `[NOTFOUND=return]` and the like say what to do after a source; they are not sources.
            let mut plain = String::new();
            let mut skip = false;
            for c in sources.chars() {
                match c {
                    '[' => skip = true,
                    ']' => skip = false,
                    _ if !skip => plain.push(c),
                    _ => {}
                }
            }
            plain
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The first source `nsswitch.conf` names for passwd or group that is not one whose ids a file lists
/// ([`LOCAL_ACCOUNT_SOURCES`]: `files`, `compat`, `systemd`, `extrausers`): `sss`, `winbind`, `ldap`, `oslogin`, `aad`, `nis`,
/// `db`, anything a third party adds. Those hand out accounts that `getpwuid` can find and no file lists, so a block of ids
/// cannot be proved free by reading files. A list of the local ones, not of the remote ones: a source nobody here has heard of
/// is not proved to stay out of the block.
pub fn remote_accounts(nsswitch: &str) -> Option<String> {
    account_sources(nsswitch)
        .into_iter()
        .find(|src| !LOCAL_ACCOUNT_SOURCES.contains(&src.as_str()))
}

/// Why the ids of this server's accounts cannot be proved free of the default subuid base by reading files, when they cannot:
/// a source other than the local ones ([`remote_accounts`]); `compat` with a line starting with `+` in `/etc/passwd` or
/// `/etc/group` (NIS accounts no file lists); any systemd userdb record in `userdb` ([`USERDB_SUFFIXES`]), whose JSON can carry
/// any uid or gid. The text fits "takes accounts from ...". `None` when all of them are in the files that are read.
///
/// The records are not parsed: one is enough to need the admin's base, which is also what the install's pre-flight (a shell, no
/// JSON parser) can say, so the two cannot disagree.
pub fn unlisted_accounts(
    nsswitch: &str,
    passwd: &str,
    group: &str,
    userdb: &[PathBuf],
) -> Option<String> {
    if let Some(source) = remote_accounts(nsswitch) {
        return Some(format!(
            "a source other than files ({source} in nsswitch.conf)"
        ));
    }
    let plus = |text: &str| text.lines().any(|l| l.starts_with('+'));
    if account_sources(nsswitch).iter().any(|s| s == COMPAT_SOURCE)
        && let Some(db) = [("passwd", passwd), ("group", group)]
            .into_iter()
            .find_map(|(db, text)| plus(text).then_some(db))
    {
        return Some(format!(
            "NIS accounts (a line starting with `+` in {db}, and {COMPAT_SOURCE} in nsswitch.conf)"
        ));
    }
    userdb.iter().find_map(|dir| {
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|n| USERDB_SUFFIXES.iter().any(|s| n.ends_with(s)))
            .map(|n| format!("systemd userdb records ({})", dir.join(n).display()))
    })
}

/// Every id of an account in `passwd` or a group in `group` (`name:x:id:...`): single ids, as ranges of one.
pub fn account_ids(passwd: &str, group: &str) -> Vec<(u32, u32)> {
    let ids = |text: &str, field: usize| -> Vec<(u32, u32)> {
        text.lines()
            .filter_map(|l| l.split(':').nth(field)?.trim().parse::<u32>().ok())
            .map(|id| (id, 1))
            .collect()
    };
    let mut v = ids(passwd, 2);
    v.extend(ids(passwd, 3));
    v.extend(ids(group, 2));
    v
}

/// The id ranges a directory service maps accounts into, from `sssd.conf` (`ldap_idmap_range_min`/`_max`, and for a domain with
/// `id_provider = ad` or `ldap_id_mapping = true` and no explicit range, SSSD's default of 200000 to 2000200000) and from
/// `smb.conf` (`idmap config DOMAIN : range = A-B`). A block that overlaps one is never given.
pub fn idmap_ranges(sssd: &str, smb: &str) -> Vec<(u32, u32)> {
    let mut out = vec![];
    // sssd.conf: INI sections; the pieces of the section in progress.
    let mut section: Option<(Option<u32>, Option<u32>, bool)> = None;
    let close = |sec: Option<(Option<u32>, Option<u32>, bool)>, out: &mut Vec<(u32, u32)>| {
        if let Some((min, max, maps)) = sec
            && (min.is_some() || max.is_some() || maps)
        {
            let (lo, hi) = (min.unwrap_or(200_000), max.unwrap_or(2_000_200_000));
            out.push((lo, hi.saturating_sub(lo).saturating_add(1)));
        }
    };
    for line in sssd.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            close(section.take(), &mut out);
            // The line [`read_sssd`] puts between files: keys that follow it belong to no domain.
            section = (line != SSSD_FILE_BOUNDARY).then_some((None, None, false));
        } else if let (Some(sec), Some((k, v))) = (section.as_mut(), line.split_once('=')) {
            let (k, v) = (k.trim(), v.trim());
            match k {
                "ldap_idmap_range_min" => sec.0 = v.parse().ok(),
                "ldap_idmap_range_max" => sec.1 = v.parse().ok(),
                "id_provider" if v == "ad" => sec.2 = true,
                "ldap_id_mapping" if v.eq_ignore_ascii_case("true") => sec.2 = true,
                _ => {}
            }
        }
    }
    close(section.take(), &mut out);
    for line in smb.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("idmap config") else {
            continue;
        };
        let Some((key, value)) = rest.split_once('=') else {
            continue;
        };
        if !key.trim_end().ends_with("range") {
            continue;
        }
        if let Some((a, b)) = value.trim().split_once('-')
            && let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>())
        {
            out.push((a, b.saturating_sub(a).saturating_add(1)));
        }
    }
    out
}

const SSSD_FILE_BOUNDARY: &str = "[atlas-file-boundary]";

/// `sssd.conf` followed by the `conf.d/*.conf` beside it in name order (SSSD reads them in that order; realmd and most packages
/// put their domains there), each file set off by a section line of its own so that keys of one never land in the section of
/// another. A file that cannot be read adds nothing.
pub fn read_sssd(conf: &Path) -> String {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let mut text = read(conf);
    let mut drops: Vec<_> = conf
        .parent()
        .map(|d| d.join("conf.d"))
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "conf")
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    drops.sort();
    for d in drops {
        text.push_str(&format!("\n{SSSD_FILE_BOUNDARY}\n"));
        text.push_str(&read(&d));
    }
    text
}

/// `smb.conf` followed by the files its `include = <path>` lines name: one level, as a path without a macro (`%U`, `%m`) can
/// be read ahead of time. An included file's own includes are not followed.
pub fn read_smb(conf: &Path) -> String {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let mut text = read(conf);
    let includes: Vec<String> = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim() == "include")
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty() && !v.contains('%'))
        .collect();
    for path in includes {
        text.push('\n');
        text.push_str(&read(Path::new(&path)));
    }
    text
}

/// The ranges `/etc/subuid` or `/etc/subgid` (`name:start:count` lines) give to anyone but `except`.
pub fn subid_ranges_of(text: &str, except: &str) -> Vec<(u32, u32)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let (name, start, count) = (f.next()?, f.next()?, f.next()?);
            (name != except).then_some((start.trim().parse().ok()?, count.trim().parse().ok()?))
        })
        .collect()
}

/// Whether the file gives `user` exactly `(start, count)`.
pub fn has_subid_range(text: &str, user: &str, start: u32, count: u32) -> bool {
    text.lines()
        .any(|l| l.trim() == format!("{user}:{start}:{count}"))
}

/// Rewrite `path` without the `containers` switch of the build that offered containers (#1003 removed it): a state file that has it
/// is read and written back once, so a server that updates (which restarts the provisioning service) no longer carries
/// "containers on". Nothing to do for a file without it, or no file. `true` when it was rewritten.
pub fn drop_legacy_containers(path: &Path) -> io::Result<bool> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(false);
    };
    if !text.contains("\"containers\"") {
        return Ok(false);
    }
    let _lock = NetState::lock(path)?;
    let mut state = NetState::load(path)?;
    // No range of that build is owned by this one (see `legacy_subid_lines`): none is remembered.
    state.subid_ranges.clear();
    state.subid_next = 0;
    state.save(path)?;
    Ok(true)
}

/// The `name:start:count` lines of `/etc/subuid` or `/etc/subgid` that a crewmate user (`atlas-cm-<12 hex>`) has outside the block
/// of [`SUBID_BASE`] up to 2^31: what the build that offered containers wrote, from 600 000 up, one block per slot.
pub fn legacy_subid_lines(text: &str, base: u32) -> Vec<(String, u32, u32)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let (name, start, count) = (f.next()?, f.next()?, f.next()?);
            slug_of(name).ok()?;
            let (start, count): (u32, u32) =
                (start.trim().parse().ok()?, count.trim().parse().ok()?);
            let inside =
                start >= base && start.checked_add(count).is_some_and(|e| e <= 0x8000_0000);
            (!inside).then(|| (name.to_string(), start, count))
        })
        .collect()
}

/// The lock of [`NetState::lock`]: released when dropped.
#[derive(Debug)]
pub struct NetLock(#[allow(dead_code)] std::fs::File);

/// Whether the server runs crewmates in namespaces, as the spawn helper asks it for every spawn. Unreadable counts as on
/// when a file is there at all: a helper that cannot tell must not start a crewmate on the host's loopback.
pub fn enabled_in(path: &Path) -> io::Result<bool> {
    match NetState::load(path) {
        Ok(s) => Ok(s.enabled),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

// ---- the rules --------------------------------------------------------------------------------

/// `(user, what it may reach, where it sits)`.
pub type NetUser = (String, Policy, NetAddr);

/// `rules[start..]` with every `accept` that is not the established-connection one marking its connection with [`NET_MARK`]
/// first. The deny rules (`rules[start..deny_end]`) are rejects and untouched; the first accept after them is the
/// established one, which is already marked.
fn marked(rules: String, start: usize, deny_end: usize) -> String {
    let (head, tail) = rules.split_at(start);
    let (deny, accepts) = tail.split_at(deny_end - start);
    let mut out = format!("{head}{deny}");
    for line in accepts.split_inclusive('\n') {
        match line.strip_suffix(" accept\n") {
            Some(rule) if !rule.trim_start().starts_with("ct state ") => {
                out.push_str(&format!("{rule} ct mark set {NET_MARK} accept\n"));
            }
            _ => out.push_str(line),
        }
    }
    out
}

/// The nftables text of namespace mode: a table of forward and input chains keyed by the host side of each veth, and the
/// translation of the crewmates' addresses on their way out. Replaced as a whole (`nft -f` applies it or none of it).
///
/// A crewmate's forward chain is its output chain of the shared-loopback mode without loopback: the hook port and the
/// capture proxy are the input chain's (its own gateway address, those two ports, nothing else of this machine), and
/// the chain also drops the crewmates' own block, so no crewmate reaches another by its address.
pub fn netns_ruleset(users: &[NetUser], prefix: &Prefix) -> String {
    let mut out = format!(
        "table inet {NET_TABLE}\ndelete table inet {NET_TABLE}\ntable inet {NET_TABLE} {{\n"
    );
    for (user, policy, addr) in users {
        let chain = chain_suffix(user);
        out.push_str(&format!("  chain fwd_{chain} {{\n"));
        // What the chain lets out carries `NET_MARK` on its connection: Docker's `DOCKER-USER` accepts that mark (and no longer
        // a whole interface), so a flush of this table leaves Docker's own drop in force.
        let start = out.len();
        out.push_str(&deny_rules(policy));
        let deny_end = out.len();
        out.push_str("    ct state established,related accept\n");
        // No resolver to forward to means no lookups, not lookups to any address: port 53 to a VPC's resolver or to an
        // arbitrary host is what the private drop below is there to refuse.
        if !policy.dns.is_empty() {
            out.push_str(&dns_rules(policy));
        }
        for dest in &policy.allow {
            let fam = if dest.contains(':') { "ip6" } else { "ip" };
            out.push_str(&format!("    {fam} daddr {dest} accept\n"));
        }
        out.push_str(&format!(
            "    ip daddr {{ {}, {prefix} }} drop\n",
            NEVER.join(", ")
        ));
        out.push_str(&format!("    ip6 daddr {{ {} }} drop\n", NEVER6.join(", ")));
        out.push_str(&port_rules(policy));
        out.push_str("    drop\n  }\n");
        out = marked(out, start, deny_end);
        out.push_str(&format!("  chain in_{chain} {{\n"));
        out.push_str("    ct state established,related accept\n");
        out.push_str(&format!(
            "    ip daddr {} tcp dport {HOOK_PORT} accept\n",
            addr.gateway
        ));
        out.push_str(&format!(
            "    ip daddr {} tcp dport {}-{} accept\n",
            addr.gateway,
            GUARD_PORTS.start(),
            GUARD_PORTS.end()
        ));
        out.push_str("    drop\n  }\n");
    }
    out.push_str("  chain forward {\n    type filter hook forward priority -5; policy accept;\n");
    out.push_str(&format!(
        "    iifname \"{HOST_IF_PREFIX}*\" oifname \"{HOST_IF_PREFIX}*\" drop\n"
    ));
    if !users.is_empty() {
        let map: Vec<String> = users
            .iter()
            .map(|(u, _, a)| format!("\"{}\" : jump fwd_{}", a.host_if, chain_suffix(u)))
            .collect();
        out.push_str(&format!("    iifname vmap {{ {} }}\n", map.join(", ")));
    }
    out.push_str(&format!(
        "    oifname \"{HOST_IF_PREFIX}*\" ct state established,related accept\n"
    ));
    out.push_str(&format!(
        "    iifname \"{HOST_IF_PREFIX}*\" drop\n    oifname \"{HOST_IF_PREFIX}*\" drop\n  }}\n"
    ));
    out.push_str("  chain input {\n    type filter hook input priority -5; policy accept;\n");
    if !users.is_empty() {
        let map: Vec<String> = users
            .iter()
            .map(|(u, _, a)| format!("\"{}\" : jump in_{}", a.host_if, chain_suffix(u)))
            .collect();
        out.push_str(&format!("    iifname vmap {{ {} }}\n", map.join(", ")));
    }
    out.push_str(&format!(
        "    iifname \"{HOST_IF_PREFIX}*\" drop\n  }}\n}}\n"
    ));
    out.push_str(&format!(
        "table ip {NAT_TABLE}\ndelete table ip {NAT_TABLE}\ntable ip {NAT_TABLE} {{\n  chain postrouting {{\n    type nat hook postrouting priority 100; policy accept;\n    ip saddr {prefix} oifname != \"{HOST_IF_PREFIX}*\" masquerade\n  }}\n}}\n"
    ));
    out
}

fn chain_suffix(user: &str) -> String {
    user.trim_start_matches(super::validate::USER_PREFIX)
        .to_string()
}

// ---- resolvers --------------------------------------------------------------------------------

/// What a crewmate's name lookups need, from the machine's `resolv.conf`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolvers {
    /// Loopback addresses the machine's `resolv.conf` names (`127.0.0.53`): a crewmate's own loopback has nothing there, so a
    /// forwarder answers on each of them inside its namespace.
    pub listen: Vec<Ipv4Addr>,
    /// Where those lookups really go, and what a crewmate's chain lets it send port 53 to: the machine's non-loopback
    /// resolvers, else the ones systemd-resolved itself uses (`/run/systemd/resolve/resolv.conf`).
    pub upstream: Vec<Ipv4Addr>,
}

/// Split `etc` (`/etc/resolv.conf`) and `resolved` (systemd-resolved's own list, if the machine has it).
pub fn resolvers_of(etc: &str, resolved: Option<&str>) -> Resolvers {
    let names = |text: &str| -> Vec<Ipv4Addr> {
        let mut v: Vec<Ipv4Addr> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix("nameserver"))
            .filter_map(|a| a.trim().split('%').next()?.parse().ok())
            .collect();
        v.dedup();
        v
    };
    let ours = names(etc);
    let (loopback, mut upstream): (Vec<_>, Vec<_>) =
        ours.into_iter().partition(Ipv4Addr::is_loopback);
    if upstream.is_empty() {
        upstream = names(resolved.unwrap_or(""))
            .into_iter()
            .filter(|a| !a.is_loopback())
            .collect();
    }
    let mut listen = loopback;
    listen.sort();
    listen.dedup();
    upstream.sort();
    upstream.dedup();
    Resolvers { listen, upstream }
}

// ---- the routes of this machine ---------------------------------------------------------------

/// A route of `/proc/net/route` that overlaps `prefix`, as text, or `None`. The default route (mask 0) is every address and
/// says nothing: only connected and static routes count.
pub fn route_overlap(prefix: &Prefix, proc_net_route: &str) -> Option<String> {
    // The kernel prints the address's four bytes as one native-endian number.
    let hex = |s: &str| {
        u32::from_str_radix(s, 16)
            .ok()
            .map(|n| u32::from_be_bytes(n.to_ne_bytes()))
    };
    for line in proc_net_route.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(iface), Some(dest), Some(mask_f)) = (f.first(), f.get(1), f.get(7)) else {
            continue;
        };
        let (Some(dest), Some(m)) = (hex(dest), hex(mask_f)) else {
            continue;
        };
        if m == 0 {
            continue;
        }
        let ours_mask = mask(prefix.len);
        // Two blocks overlap when the shorter mask's block holds the other's base.
        let common = ours_mask & m;
        if dest & common == prefix.base & common {
            return Some(format!(
                "{}/{} on {iface}",
                Ipv4Addr::from(dest),
                m.leading_ones()
            ));
        }
    }
    None
}

// ---- the install's switch ---------------------------------------------------------------------

/// What `atlas crew install` asks of [`setup`].
#[derive(Debug, Clone, Default)]
pub struct SetupOpts {
    /// The block to cut the `/30`s from; `None` keeps the one in `netns.json`, else [`DEFAULT_PREFIX`]. Naming one makes an
    /// overlap with a route of this machine an error instead of a fall back to the old mode.
    pub prefix: Option<String>,
    /// Turn namespace mode off (crewmates share the host's loopback behind their `meta skuid` chains, as before #968).
    pub off: bool,
    /// The first id of the block the crewmates' subuid ranges come from (`--subid-base`); `None` keeps the one in `netns.json`.
    /// Cannot change while a crewmate has a range.
    pub subid_base: Option<u32>,
}

/// Decide, by looking at this machine, whether crewmates can run in namespaces, and record the answer in `state_path`.
/// Returns what to tell the operator, line by line. `Err` only for what the operator asked for and this machine refuses (a
/// prefix that overlaps one of its routes); a machine that simply cannot do it keeps the old mode and says so.
///
/// The self-test makes a real namespace with a real veth, addresses and a default route (the highest slot of the block, which
/// no crewmate has), checks the rules text with `nft -c`, and removes it all again.
#[cfg(target_os = "linux")]
pub fn setup(opts: &SetupOpts, state_path: &Path) -> Result<Vec<String>, String> {
    let _lock = NetState::lock(state_path).map_err(|e| e.to_string())?;
    let mut state = NetState::load(state_path).map_err(|e| e.to_string())?;
    let mut said = vec![];
    if let Some(base) = opts.subid_base {
        check_subid_base(base)?;
        if state.subid_base() != base && !state.subid_ranges.is_empty() {
            return Err(format!(
                "{} crewmates already have subuid ranges from {:#x}: the base cannot change while they exist",
                state.subid_ranges.len(),
                state.subid_base()
            ));
        }
        state.subid_base = Some(base);
        said.push(format!("the crewmates' subuid ranges start at {base:#x}"));
        if base < SUBID_BASE {
            said.push(format!(
                "warning: {base:#x} is below {SUBID_BASE:#x}: systemd-nspawn's `--private-users=pick` takes ids from \
                 0x80000 to 0x6fffffff without writing them to /etc/subuid, so a block there can overlap a container of its"
            ));
        }
    }
    if opts.off {
        state.enabled = false;
        state.save(state_path).map_err(|e| e.to_string())?;
        said.push("network namespaces are off: crewmates share this server's loopback".to_string());
        return Ok(said);
    }
    let explicit = opts.prefix.is_some();
    let wanted = opts.prefix.clone().unwrap_or_else(|| state.prefix.clone());
    let prefix = Prefix::parse(&wanted)?;
    if !state.slots.is_empty() && prefix.to_string() != state.prefix {
        return Err(format!(
            "{} crewmates already have addresses in {}: it cannot change while they exist",
            state.slots.len(),
            state.prefix
        ));
    }
    let keep_old = |state: &mut NetState,
                    why: String,
                    said: &mut Vec<String>|
     -> Result<(), String> {
        state.enabled = false;
        state.save(state_path).map_err(|e| e.to_string())?;
        said.push(format!(
            "network namespaces stay off ({why}): crewmates share this server's loopback, so a server of their own on localhost is out of their reach"
        ));
        Ok(())
    };
    // The crewmates' own veths are routes of this block too (a second install finds them): they are not a conflict.
    let routes: String = std::fs::read_to_string("/proc/net/route")
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with(HOST_IF_PREFIX))
        .map(|l| format!("{l}\n"))
        .collect();
    if let Some(hit) = route_overlap(&prefix, &routes) {
        let why = format!("{prefix} overlaps a route of this server, {hit}");
        if explicit {
            return Err(why);
        }
        keep_old(&mut state, why, &mut said)?;
        return Ok(said);
    }
    // IPv4 out: a server that has only IPv6 (NAT64/DNS64) would give a crewmate no way to reach anything.
    if !routes.lines().skip(1).any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.get(1) == Some(&"00000000") && f.get(7) == Some(&"00000000")
    }) {
        keep_old(&mut state, "no IPv4 default route".to_string(), &mut said)?;
        return Ok(said);
    }
    if let Err(e) = selftest(&prefix) {
        keep_old(&mut state, format!("the self-test failed: {e}"), &mut said)?;
        return Ok(said);
    }
    if let Err(e) = enable_forwarding() {
        keep_old(
            &mut state,
            format!("cannot let new interfaces forward: {e}"),
            &mut said,
        )?;
        return Ok(said);
    }
    state.enabled = true;
    state.prefix = prefix.to_string();
    state.save(state_path).map_err(|e| e.to_string())?;
    said.push(format!(
        "network namespaces are on: each crewmate has its own loopback and a /30 of {prefix} ({} crewmates fit)",
        prefix.slots()
    ));
    Ok(said)
}

/// New interfaces forward packets, now and after a reboot. The packets a crewmate's veth receives are forwarded to the server's
/// uplink, so the interface must; the rules (`inet atlas_crew_net`) decide which.
#[cfg(target_os = "linux")]
fn enable_forwarding() -> io::Result<()> {
    std::fs::write(
        FORWARD_SYSCTL_FILE,
        "# Atlas Crew: a crewmate's veth is made later and takes this value: its packets are forwarded, and its chain decides which.\nnet.ipv4.conf.default.forwarding = 1\n",
    )?;
    run_tool(&["sysctl", "-w", "net.ipv4.conf.default.forwarding=1"])
}

#[cfg(not(target_os = "linux"))]
pub fn setup(_opts: &SetupOpts, _state_path: &Path) -> Result<Vec<String>, String> {
    Err("network namespaces need Linux".into())
}

/// A namespace with a veth, the addresses and the route of the last slot, and the rules text accepted by `nft -c`.
#[cfg(target_os = "linux")]
fn selftest(prefix: &Prefix) -> Result<(), String> {
    let slot = prefix.slots() - 1;
    let (gateway, peer) = prefix.pair(slot).ok_or("no address to test with")?;
    let addr = NetAddr {
        gateway,
        peer,
        host_if: "vh-selftest00".to_string(),
    };
    let user = "atlas-cm-5e1f7e570000";
    let rules = netns_ruleset(
        &[(user.to_string(), Policy::default(), addr.clone())],
        prefix,
    );
    let dir =
        std::env::temp_dir().join(format!("atlas-crew-netns-selftest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("rules.nft");
    std::fs::write(&file, rules).map_err(|e| e.to_string())?;
    let check = run_tool(&["nft", "-c", "-f", &file.to_string_lossy()]);
    let _ = std::fs::remove_dir_all(&dir);
    check.map_err(|e| format!("nft rejects the rules: {e}"))?;
    let nets = Namespaces::default();
    let result = nets
        .ensure(user, &addr, &Resolvers::default())
        .map_err(|e| e.to_string())
        .and_then(|()| {
            let fd = nets.fd(user).map_err(|e| e.to_string())?;
            let out = sys::in_namespace(&fd, || {
                let o = std::process::Command::new("ip")
                    .args(["-br", "addr"])
                    .env_clear()
                    .output()?;
                Ok(String::from_utf8_lossy(&o.stdout).into_owned())
            })
            .map_err(|e| e.to_string())?;
            if out.contains(&peer.to_string()) && out.contains("lo") {
                Ok(())
            } else {
                Err(format!("the namespace has no address: {out}"))
            }
        });
    let _ = nets.remove(user, Some(&addr));
    result
}

// ---- file descriptors that outlive the service ------------------------------------------------

/// systemd's file descriptor store: the provisioning service hands it one descriptor of each crewmate's namespace
/// (`FDSTORE=1`), and gets them back on its next start (a restart, an upgrade, a rollback) as extra `LISTEN_FDS`. A
/// namespace nobody holds is gone, with its veth; a crewmate whose agent is still running would lose its network.
#[cfg(target_os = "linux")]
pub mod fdstore {
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::net::UnixDatagram;

    /// The prefix of the name each stored descriptor is given.
    pub const NAME_PREFIX: &str = "netns-";

    /// Hand `fd` to systemd under `name`. Needs `NOTIFY_SOCKET` (set when the unit has a file descriptor store).
    pub fn store(name: &str, fd: RawFd) -> io::Result<()> {
        let path = std::env::var("NOTIFY_SOCKET").map_err(|_| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "not started by systemd with a file descriptor store",
            )
        })?;
        if !path.starts_with('/') {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "an abstract NOTIFY_SOCKET",
            ));
        }
        let sock = UnixDatagram::unbound()?;
        sock.connect(&path)?;
        let msg = format!("FDSTORE=1\nFDNAME={name}\n");
        crate::handoff::send_with_fds(sock.as_raw_fd(), msg.as_bytes(), &[fd])
    }

    /// Ask systemd to forget `name` (the crewmate is gone). Best effort: a store that keeps a stale descriptor only keeps an
    /// empty namespace alive until the service stops.
    pub fn remove(name: &str) {
        if let Ok(path) = std::env::var("NOTIFY_SOCKET")
            && path.starts_with('/')
            && let Ok(sock) = UnixDatagram::unbound()
            && sock.connect(&path).is_ok()
        {
            let _ = sock.send(format!("FDSTOREREMOVE=1\nFDNAME={name}\n").as_bytes());
        }
    }

    /// The stored descriptors this process was started with: `(name, fd)`, close-on-exec. Names that are not ours are left
    /// alone (the listening socket is the first, fd 3).
    pub fn recovered() -> Vec<(String, OwnedFd)> {
        let (Some(pid), Some(n), Some(names)) = (
            std::env::var("LISTEN_PID")
                .ok()
                .and_then(|v| v.parse::<u32>().ok()),
            std::env::var("LISTEN_FDS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok()),
            std::env::var("LISTEN_FDNAMES").ok(),
        ) else {
            return vec![];
        };
        if pid != std::process::id() {
            return vec![];
        }
        let mut out = vec![];
        for (i, name) in names.split(':').enumerate().take(n) {
            if !name.starts_with(NAME_PREFIX) {
                continue;
            }
            let fd = 3 + i as RawFd;
            // SAFETY: systemd handed these descriptors to this process (LISTEN_PID matched) and nothing else owns them.
            let owned = unsafe { OwnedFd::from_raw_fd(fd) };
            // SAFETY: plain fcntl on a descriptor we own: nothing a crewmate starts may inherit a namespace handle.
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            out.push((name.to_string(), owned));
        }
        out
    }
}

// ---- namespaces (Linux) -----------------------------------------------------------------------

/// Run `argv` (looked up in the usual sbin directories) and fail with its stderr.
#[cfg(target_os = "linux")]
fn run_tool(argv: &[&str]) -> io::Result<()> {
    let bin = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]
        .iter()
        .map(|d| format!("{d}/{}", argv[0]))
        .find(|p| Path::new(p).is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is not installed", argv[0]),
            )
        })?;
    let out = std::process::Command::new(bin)
        .args(&argv[1..])
        .env_clear()
        .stdin(std::process::Stdio::null())
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{}: {}",
        argv.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    )))
}

/// The namespace functions: one thread does each, because `setns` and `unshare` change the calling thread only.
#[cfg(target_os = "linux")]
pub mod sys {
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd, RawFd};

    /// A new network namespace, held by the descriptor returned (it lives while one is open or a process is in it).
    pub fn new_namespace() -> io::Result<OwnedFd> {
        std::thread::scope(|s| {
            s.spawn(|| -> io::Result<OwnedFd> {
                // SAFETY: unshare of this thread's network namespace; no memory is involved.
                if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(File::open("/proc/thread-self/ns/net")?.into())
            })
            .join()
            .map_err(|_| io::Error::other("the namespace thread panicked"))?
        })
    }

    /// Join the network namespace `fd` for the calling thread. What a forked child does before it changes uid.
    pub fn join(fd: RawFd) -> io::Result<()> {
        // SAFETY: setns on a descriptor the caller holds; no memory is involved.
        if unsafe { libc::setns(fd, libc::CLONE_NEWNET) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Run `f` on a thread that has joined the namespace `fd`. What `f` opens (a socket, a process it starts) is in it.
    pub fn in_namespace<T: Send>(
        fd: &impl AsRawFd,
        f: impl FnOnce() -> io::Result<T> + Send,
    ) -> io::Result<T> {
        in_namespace_with(fd, None, f)
    }

    /// [`in_namespace`] on a thread of `stack` bytes of stack (`None`: the default). The size is what a test uses to make the
    /// OS refuse the thread, which in production is a crewmate's capped pids.
    pub(crate) fn in_namespace_with<T: Send>(
        fd: &impl AsRawFd,
        stack: Option<usize>,
        f: impl FnOnce() -> io::Result<T> + Send,
    ) -> io::Result<T> {
        let raw = fd.as_raw_fd();
        std::thread::scope(|s| {
            // `Builder`: a thread the OS cannot create (the pids of a crewmate's leaves are capped) is an error, not a panic.
            let mut thread = std::thread::Builder::new().name("netns-lookup".into());
            if let Some(stack) = stack {
                thread = thread.stack_size(stack);
            }
            thread
                .spawn_scoped(s, move || {
                    join(raw)?;
                    f()
                })?
                .join()
                .map_err(|_| io::Error::other("the namespace thread panicked"))?
        })
    }

    /// The namespace of this process's main thread: where `ip link add ... netns <pid>` puts the host end.
    pub fn same_namespace(a: RawFd, b: RawFd) -> bool {
        // SAFETY: two valid descriptors; `fstat` fills a local struct.
        unsafe {
            let (mut x, mut y): (libc::stat, libc::stat) = (std::mem::zeroed(), std::mem::zeroed());
            libc::fstat(a, &mut x) == 0
                && libc::fstat(b, &mut y) == 0
                && x.st_ino == y.st_ino
                && x.st_dev == y.st_dev
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::{Namespaces, build_veth_commands};

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::sync::Arc;

    use parking_lot::Mutex;

    use std::path::Path;

    use super::{DnsForwarder, NetAddr, PEER_IF, Resolvers, run_tool, slug_of, sys};

    /// What `ip` runs, in order, to connect a namespace: `host` in the host's namespace, `inner` inside the crewmate's.
    /// `own_pid` is the process whose namespace the host end of the veth moves to.
    pub fn build_veth_commands(
        addr: &NetAddr,
        own_pid: u32,
    ) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let gw = format!("{}/30", addr.gateway);
        let peer = format!("{}/30", addr.peer);
        let host = vec![
            s(&["ip", "addr", "add", &gw, "dev", &addr.host_if]),
            s(&["ip", "link", "set", &addr.host_if, "up"]),
        ];
        let inner = vec![
            // Created inside, with its other end sent to this process's namespace: only a `CAP_NET_ADMIN` that is in the
            // namespace can configure its own end, and this process has it in both.
            s(&[
                "ip",
                "link",
                "add",
                PEER_IF,
                "type",
                "veth",
                "peer",
                "name",
                &addr.host_if,
                "netns",
                &own_pid.to_string(),
            ]),
            s(&["ip", "link", "set", "lo", "up"]),
            s(&["ip", "addr", "add", &peer, "dev", PEER_IF]),
            s(&["ip", "link", "set", PEER_IF, "up"]),
            s(&[
                "ip",
                "route",
                "add",
                "default",
                "via",
                &addr.gateway.to_string(),
            ]),
        ];
        (host, inner)
    }

    fn run_all(cmds: &[Vec<String>]) -> io::Result<()> {
        for c in cmds {
            run_tool(&c.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        Ok(())
    }

    struct Held {
        fd: Arc<OwnedFd>,
        forwarder: Option<DnsForwarder>,
        listening: Vec<std::net::Ipv4Addr>,
    }

    /// The namespaces this process holds, by crewmate user.
    #[derive(Default)]
    pub struct Namespaces {
        held: Mutex<HashMap<String, Held>>,
        /// Where lookups go; shared with every forwarder, so a change of resolver is seen by the next query.
        upstream: Arc<Mutex<Vec<std::net::Ipv4Addr>>>,
    }

    impl Namespaces {
        /// Take a namespace systemd kept for `user` across a restart. Its veth is checked at the next [`Self::ensure`].
        pub fn adopt(&self, user: &str, fd: OwnedFd) {
            self.held.lock().insert(
                user.to_string(),
                Held {
                    fd: Arc::new(fd),
                    forwarder: None,
                    listening: vec![],
                },
            );
        }

        /// Take every namespace systemd handed back as this process started ([`super::fdstore::recovered`]): a restart of the
        /// provisioning service must not end the network of an agent that is still running in one. A stored name that is not a
        /// crewmate's is released.
        pub fn adopt_recovered(&self) {
            self.adopt_stored(super::fdstore::recovered());
        }

        /// [`Self::adopt_recovered`] for descriptors the caller has.
        pub fn adopt_stored(&self, stored: Vec<(String, OwnedFd)>) {
            for (name, fd) in stored {
                match name.strip_prefix(super::fdstore::NAME_PREFIX) {
                    Some(user) if slug_of(user).is_ok() => self.adopt(user, fd),
                    _ => super::fdstore::remove(&name),
                }
            }
        }

        /// Make `user`'s namespace if this process does not hold one, connect it, and answer lookups in it. Idempotent. Fails
        /// with the command that failed.
        pub fn ensure(&self, user: &str, addr: &NetAddr, res: &Resolvers) -> io::Result<()> {
            *self.upstream.lock() = res.upstream.clone();
            let mut held = self.held.lock();
            let fresh = !held.contains_key(user);
            if fresh {
                // A veth with this name and no namespace of ours behind it is one a previous process left (its descriptor was
                // lost): the crewmate's namespace is a new one, so the old link goes. A crewmate still in the old namespace
                // loses its network, which is the cost of an old systemd that kept nothing.
                if link_exists(&addr.host_if) {
                    run_tool(&["ip", "link", "del", &addr.host_if])?;
                }
                let fd = sys::new_namespace()?;
                held.insert(
                    user.to_string(),
                    Held {
                        fd: Arc::new(fd),
                        forwarder: None,
                        listening: vec![],
                    },
                );
                // Kept by systemd across a restart of this service (best effort: an old systemd, or a run by hand, has no store).
                #[cfg(not(test))]
                if let Some(h) = held.get(user) {
                    let _ = super::fdstore::store(
                        &format!("{}{user}", super::fdstore::NAME_PREFIX),
                        h.fd.as_raw_fd(),
                    );
                }
            }
            let entry = held.get_mut(user).expect("inserted above");
            if !link_exists(&addr.host_if) {
                let (host, inner) = build_veth_commands(addr, std::process::id());
                let own = std::fs::File::open("/proc/self/ns/net")?;
                if sys::same_namespace(own.as_raw_fd(), entry.fd.as_raw_fd()) {
                    return Err(io::Error::other("the crewmate's namespace is the host's"));
                }
                sys::in_namespace(&*entry.fd, || run_all(&inner))?;
                run_all(&host)?;
            }
            if entry.forwarder.is_none() || entry.listening != res.listen {
                entry.forwarder = None; // stops the old one
                entry.listening = res.listen.clone();
                if !res.listen.is_empty() {
                    entry.forwarder = Some(DnsForwarder::start_in(
                        entry.fd.clone(),
                        addr.peer,
                        &res.listen,
                        self.upstream.clone(),
                    )?);
                }
            }
            Ok(())
        }

        /// A duplicate of `user`'s namespace descriptor, for the spawn helper.
        pub fn fd(&self, user: &str) -> io::Result<OwnedFd> {
            self.held
                .lock()
                .get(user)
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        "no namespace for this crewmate yet",
                    )
                })?
                .fd
                .try_clone()
        }

        /// Forget `user`'s namespace and delete its veth.
        pub fn remove(&self, user: &str, addr: Option<&NetAddr>) -> io::Result<()> {
            self.held.lock().remove(user);
            super::fdstore::remove(&format!("{}{user}", super::fdstore::NAME_PREFIX));
            if let Some(a) = addr
                && link_exists(&a.host_if)
            {
                run_tool(&["ip", "link", "del", &a.host_if])?;
            }
            Ok(())
        }

        /// Point every forwarder at a new set of upstream resolvers.
        pub fn set_upstream(&self, upstream: Vec<std::net::Ipv4Addr>) {
            *self.upstream.lock() = upstream;
        }
    }

    /// Whether the host has an interface `name`.
    fn link_exists(name: &str) -> bool {
        Path::new("/sys/class/net").join(name).exists()
    }
}

#[cfg(not(target_os = "linux"))]
pub use stub::Namespaces;

#[cfg(not(target_os = "linux"))]
mod stub {
    use std::io;
    use std::os::fd::OwnedFd;

    use super::{NetAddr, Resolvers};

    /// Network namespaces are Linux's: elsewhere a crew server has no isolation to put them in.
    #[derive(Default)]
    pub struct Namespaces;

    impl Namespaces {
        pub fn adopt(&self, _user: &str, _fd: OwnedFd) {}

        pub fn adopt_recovered(&self) {}
        pub fn ensure(&self, _user: &str, _addr: &NetAddr, _res: &Resolvers) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
        pub fn fd(&self, _user: &str) -> io::Result<OwnedFd> {
            Err(io::ErrorKind::Unsupported.into())
        }
        pub fn remove(&self, _user: &str, _addr: Option<&NetAddr>) -> io::Result<()> {
            Ok(())
        }
        pub fn set_upstream(&self, _upstream: Vec<std::net::Ipv4Addr>) {}
    }
}

// ---- the DNS forwarder ------------------------------------------------------------------------

mod dns {
    use std::io::{self, Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use parking_lot::Mutex;

    /// Queries in flight at once per forwarder: the crewmate that asks is not trusted, and each query takes a thread of a
    /// root service.
    const MAX_INFLIGHT: usize = 32;
    const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
    const POLL: Duration = Duration::from_millis(500);

    /// How a query reaches the real resolver. The production one sends from a socket **inside the crewmate's namespace**, so
    /// the query is the crewmate's packet and its chain judges it; a test sends from here.
    pub trait Upstream: Send + Sync + 'static {
        /// Send one UDP query to each server in turn until one answers.
        fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>>;
        /// A TCP connection to the first server that accepts one.
        fn tcp(&self) -> io::Result<TcpStream>;
    }

    /// What answers on the addresses a crewmate's `resolv.conf` names. Stops when dropped.
    pub struct DnsForwarder {
        stop: Arc<AtomicBool>,
    }

    impl Drop for DnsForwarder {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    impl DnsForwarder {
        /// Serve on `udp` and `tcp` (already bound, in whatever namespace the caller put them in).
        pub fn serve(
            udp: Vec<UdpSocket>,
            tcp: Vec<TcpListener>,
            upstream: Arc<dyn Upstream>,
        ) -> io::Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let inflight = Arc::new(AtomicUsize::new(0));
            for sock in udp {
                sock.set_read_timeout(Some(POLL))?;
                let (stop, up, inflight) = (stop.clone(), upstream.clone(), inflight.clone());
                std::thread::Builder::new()
                    .name("crew-dns-udp".into())
                    .spawn(move || {
                        let mut buf = [0u8; 4096];
                        while !stop.load(Ordering::SeqCst) {
                            let Ok((n, from)) = sock.recv_from(&mut buf) else {
                                continue;
                            };
                            if inflight.fetch_add(1, Ordering::SeqCst) >= MAX_INFLIGHT {
                                inflight.fetch_sub(1, Ordering::SeqCst);
                                continue;
                            }
                            let (q, up, inflight) =
                                (buf[..n].to_vec(), up.clone(), inflight.clone());
                            let Ok(reply_sock) = sock.try_clone() else {
                                inflight.fetch_sub(1, Ordering::SeqCst);
                                continue;
                            };
                            std::thread::spawn(move || {
                                if let Ok(answer) = up.udp(&q) {
                                    let _ = reply_sock.send_to(&answer, from);
                                }
                                inflight.fetch_sub(1, Ordering::SeqCst);
                            });
                        }
                    })?;
            }
            for listener in tcp {
                listener.set_nonblocking(true)?;
                let (stop, up, inflight) = (stop.clone(), upstream.clone(), inflight.clone());
                std::thread::Builder::new()
                    .name("crew-dns-tcp".into())
                    .spawn(move || {
                        while !stop.load(Ordering::SeqCst) {
                            let Ok((conn, _)) = listener.accept() else {
                                std::thread::sleep(Duration::from_millis(100));
                                continue;
                            };
                            if inflight.fetch_add(1, Ordering::SeqCst) >= MAX_INFLIGHT {
                                inflight.fetch_sub(1, Ordering::SeqCst);
                                continue;
                            }
                            let (up, inflight) = (up.clone(), inflight.clone());
                            std::thread::spawn(move || {
                                let _ = pipe(conn, &*up);
                                inflight.fetch_sub(1, Ordering::SeqCst);
                            });
                        }
                    })?;
            }
            Ok(Self { stop })
        }
    }

    /// Copy both ways between a client and the upstream until either ends or an idle window passes.
    fn pipe(client: TcpStream, up: &dyn Upstream) -> io::Result<()> {
        client.set_nonblocking(false)?;
        let server = up.tcp()?;
        for s in [&client, &server] {
            s.set_read_timeout(Some(QUERY_TIMEOUT))?;
            s.set_write_timeout(Some(QUERY_TIMEOUT))?;
        }
        let (mut c2, mut s2) = (client.try_clone()?, server.try_clone()?);
        let t = std::thread::spawn(move || {
            let _ = io::copy(&mut c2, &mut s2);
            let _ = s2.shutdown(std::net::Shutdown::Write);
        });
        let (mut c, mut s) = (client, server);
        let _ = io::copy(&mut s, &mut c);
        let _ = c.flush();
        let _ = t.join();
        Ok(())
    }

    /// An [`Upstream`] over plain sockets of this process (tests, and a server with no namespaces).
    pub struct Direct {
        pub servers: Arc<Mutex<Vec<Ipv4Addr>>>,
        pub port: u16,
    }

    impl Upstream for Direct {
        fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
            exchange(&self.servers.lock().clone(), self.port, query, || {
                UdpSocket::bind("0.0.0.0:0")
            })
        }
        fn tcp(&self) -> io::Result<TcpStream> {
            let servers = self.servers.lock().clone();
            first_tcp(&servers, self.port)
        }
    }

    /// One query to each of `servers` in turn from a socket `make` opens, until one answers.
    pub fn exchange(
        servers: &[Ipv4Addr],
        port: u16,
        query: &[u8],
        make: impl Fn() -> io::Result<UdpSocket>,
    ) -> io::Result<Vec<u8>> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no upstream resolver");
        for s in servers {
            let sock = make()?;
            sock.set_read_timeout(Some(QUERY_TIMEOUT))?;
            sock.connect(SocketAddr::from((*s, port)))?;
            if let Err(e) = sock.send(query) {
                last = e;
                continue;
            }
            let mut buf = vec![0u8; 4096];
            match sock.recv(&mut buf) {
                Ok(n) => {
                    buf.truncate(n);
                    return Ok(buf);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    pub fn first_tcp(servers: &[Ipv4Addr], port: u16) -> io::Result<TcpStream> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no upstream resolver");
        for s in servers {
            match TcpStream::connect_timeout(&SocketAddr::from((*s, port)), QUERY_TIMEOUT) {
                Ok(c) => return Ok(c),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    #[allow(dead_code)]
    fn _assert_read(_: &mut dyn Read) {}
}

pub use dns::{Direct, DnsForwarder, Upstream, exchange};

#[cfg(target_os = "linux")]
impl DnsForwarder {
    /// Listen on `listen` (port 53, UDP and TCP) **inside** the namespace `fd`, and forward from sockets that are inside it
    /// too, bound to the crewmate's own address `peer`: what leaves is the crewmate's traffic, so its chain decides.
    pub fn start_in(
        fd: std::sync::Arc<std::os::fd::OwnedFd>,
        peer: Ipv4Addr,
        listen: &[Ipv4Addr],
        upstream: std::sync::Arc<parking_lot::Mutex<Vec<Ipv4Addr>>>,
    ) -> io::Result<Self> {
        use std::net::{TcpListener, UdpSocket};
        let (udp, tcp) = sys::in_namespace(&*fd, || {
            let mut udp = vec![];
            let mut tcp = vec![];
            for a in listen {
                udp.push(UdpSocket::bind((*a, 53))?);
                tcp.push(TcpListener::bind((*a, 53))?);
            }
            Ok((udp, tcp))
        })?;
        struct InNs {
            fd: std::sync::Arc<std::os::fd::OwnedFd>,
            peer: Ipv4Addr,
            servers: std::sync::Arc<parking_lot::Mutex<Vec<Ipv4Addr>>>,
        }
        impl Upstream for InNs {
            fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
                let servers = self.servers.lock().clone();
                sys::in_namespace(&*self.fd, || {
                    exchange(&servers, 53, query, || UdpSocket::bind((self.peer, 0)))
                })
            }
            fn tcp(&self) -> io::Result<std::net::TcpStream> {
                let servers = self.servers.lock().clone();
                sys::in_namespace(&*self.fd, || dns::first_tcp(&servers, 53))
            }
        }
        Self::serve(
            udp,
            tcp,
            std::sync::Arc::new(InNs {
                fd,
                peer,
                servers: upstream,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

    fn user(c: char) -> String {
        format!("atlas-cm-{}", c.to_string().repeat(12))
    }

    fn pol() -> Policy {
        Policy::default()
    }

    // A server that ran the build that offered containers has `"containers": true` in its state: it is ignored, and the next
    // write drops it (the old build's switch is gone, nothing reads it).
    // `crew update` restarts the provisioning service: a legacy "containers on" is gone from the file after that.
    // N6: a crewmate that could open the lock file could hold it and freeze the provisioning service.
    #[test]
    fn the_lock_file_is_root_only_and_an_older_world_readable_one_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        let lock = dir.path().join("netns.lock");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        drop(NetState::lock(&path).unwrap());
        assert_eq!(mode(&lock), 0o600);
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(NetState::lock(&path).unwrap());
        assert_eq!(mode(&lock), 0o600);
    }

    #[test]
    fn only_a_crewmates_ranges_outside_the_block_are_legacy() {
        let inside = SUBID_BASE;
        let text = format!(
            "alice:100000:65536\natlas-cm-aaaaaaaaaaaa:600000:65536\natlas-cm-bbbbbbbbbbbb:{inside}:65536\natlas-cm-cccccccccccc:{}:65536\nbroken\n",
            0x8000_0000u32 - 10
        );
        assert_eq!(
            legacy_subid_lines(&text, SUBID_BASE),
            vec![
                ("atlas-cm-aaaaaaaaaaaa".to_string(), 600_000, 65_536),
                (
                    "atlas-cm-cccccccccccc".to_string(),
                    0x8000_0000 - 10,
                    65_536
                ),
            ]
        );
    }

    #[test]
    fn the_legacy_containers_switch_is_dropped_from_the_state_file_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        assert!(!drop_legacy_containers(&path).unwrap(), "no file: nothing");
        std::fs::write(
            &path,
            r#"{"version":1,"enabled":true,"prefix":"198.18.0.0/15","slots":{"atlas-cm-aaaaaaaaaaaa":3},"containers":true}"#,
        )
        .unwrap();
        assert!(drop_legacy_containers(&path).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("containers"), "{text}");
        assert_eq!(
            NetState::load(&path).unwrap().slots.len(),
            1,
            "the slots stay"
        );
        assert!(!drop_legacy_containers(&path).unwrap(), "once");
    }

    #[test]
    fn a_legacy_state_file_with_containers_on_is_read_and_rewritten_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        std::fs::write(
            &path,
            r#"{"version":1,"enabled":true,"prefix":"198.18.0.0/15","slots":{},"containers":true}"#,
        )
        .unwrap();
        let s = NetState::load(&path).unwrap();
        assert!(s.enabled);
        s.save(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("containers")
        );
    }

    // N4: an index from a corrupt or tampered file would wrap into the ids of real users.
    #[test]
    fn a_range_index_outside_the_block_is_refused_when_the_file_is_read_and_never_wraps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        let mut s = NetState::default();
        let u = user('a');
        s.subid_ranges.insert(u.clone(), SUBID_RANGES);
        s.save(&path).unwrap();
        assert!(NetState::load(&path).is_err());
        s.subid_ranges.insert(u.clone(), u32::MAX / 2);
        assert_eq!(s.subids_of(&u), None, "a huge index is no range");
        s.subid_ranges.insert(u.clone(), SUBID_RANGES - 1);
        s.subid_next = SUBID_RANGES + 1;
        s.save(&path).unwrap();
        assert!(NetState::load(&path).is_err(), "a counter past the block");
        s.subid_next = SUBID_RANGES;
        s.save(&path).unwrap();
        let ok = NetState::load(&path).unwrap();
        let (start, count) = ok.subids_of(&u).unwrap();
        assert_eq!(
            start as u64 + count as u64,
            0x8000_0000,
            "the last block ends at 2^31"
        );
    }

    // F3: the ids of the machine's accounts and groups, and the ranges a directory service maps, are `taken`; systemd's foreign
    // range is never given.
    #[test]
    fn a_block_with_an_account_or_in_a_mapped_range_is_skipped_and_systemds_foreign_range_is_never_given()
     {
        let mut s = NetState::default();
        let (a, b) = (user('a'), user('b'));
        // A local user of the first block, found by reading the files (not by sampling): any id of the block counts.
        let passwd = format!("alice:x:{}:{}::/home/alice:/bin/sh\n", SUBID_BASE + 7, 100);
        let taken = account_ids(&passwd, "");
        let (start, _) = s.subids_for(&a, &taken).unwrap();
        assert_eq!(
            start,
            SUBID_BASE + SUBID_COUNT,
            "the first block holds an account"
        );
        // A group's gid too.
        let taken = account_ids("", &format!("staff:x:{}:\n", start + 65_535));
        let mut s2 = NetState {
            subid_next: 1,
            ..NetState::default()
        };
        assert_eq!(
            s2.subids_for(&b, &taken).unwrap().0,
            SUBID_BASE + 2 * SUBID_COUNT
        );
        // The foreign range is skipped even when nothing resolves in it.
        let mut s3 = NetState {
            subid_next: (FOREIGN_UIDS.start - SUBID_BASE) / SUBID_COUNT,
            ..NetState::default()
        };
        let (start, _) = s3.subids_for(&b, &[]).unwrap();
        assert_eq!(start, FOREIGN_UIDS.end, "the block after systemd's");
    }

    // F3a: a directory service in NSS, and the id ranges it maps accounts into.
    #[test]
    fn a_directory_service_in_nsswitch_is_found_and_its_id_ranges_are_read() {
        let remote = |t: &str| remote_accounts(t);
        assert_eq!(
            remote("passwd: files systemd\ngroup: files systemd\n"),
            None
        );
        assert_eq!(
            remote("passwd: compat systemd extrausers\ngroup: compat extrausers\n"),
            None
        );
        assert_eq!(
            remote("passwd:         files sss systemd\n").as_deref(),
            Some("sss")
        );
        assert_eq!(
            remote("group: files winbind # comment\n").as_deref(),
            Some("winbind")
        );
        assert_eq!(remote("passwd: compat ldap\n").as_deref(), Some("ldap"));
        // Every other source is remote: a list of the local ones, not of the ones somebody thought of.
        for (text, want) in [
            ("passwd: files cache_oslogin oslogin\n", "cache_oslogin"),
            ("group: files aad\n", "aad"),
            ("passwd: files nis\n", "nis"),
            ("passwd: db files\n", "db"),
            ("passwd: files vendorx\n", "vendorx"),
        ] {
            assert_eq!(remote(text).as_deref(), Some(want), "{text}");
        }
        assert_eq!(
            remote("hosts: files sss\n"),
            None,
            "only passwd and group are about ids"
        );
        // What follows a source in brackets is an action, not a source, whatever it holds.
        assert_eq!(
            remote("passwd: files [SUCCESS=merge NOTFOUND=return] systemd\n"),
            None
        );
        assert_eq!(
            remote("passwd: files [NOTFOUND=return] sss\n").as_deref(),
            Some("sss")
        );
        // sssd: an explicit range, the AD default (no range written), and a domain that maps nothing.
        let sssd = "[sssd]\ndomains = a, b, c\n[domain/a]\nid_provider = ldap\nldap_idmap_range_min = 1000000\nldap_idmap_range_max = 1999999\n\
                    [domain/b]\nid_provider = ad\n[domain/c]\nid_provider = files\n";
        assert_eq!(
            idmap_ranges(sssd, ""),
            vec![(1_000_000, 1_000_000), (200_000, 2_000_000_001)]
        );
        let smb = "[global]\n   idmap config * : backend = tdb\n   idmap config * : range = 3000-7999\n   idmap config CORP : range = 10000 - 999999\n";
        assert_eq!(idmap_ranges("", smb), vec![(3000, 5000), (10_000, 990_000)]);
    }

    // F3a: the drop-ins of sssd and the files smb.conf includes are read too, in order.
    #[test]
    fn sssd_drop_ins_and_smb_includes_are_part_of_the_idmap_ranges() {
        let d = tempfile::tempdir().unwrap();
        let sssd = d.path().join("sssd.conf");
        std::fs::create_dir(d.path().join("conf.d")).unwrap();
        std::fs::write(&sssd, "[sssd]\ndomains = a\n").unwrap();
        std::fs::write(
            d.path().join("conf.d/20-b.conf"),
            "[domain/b]\nid_provider = ldap\nldap_idmap_range_min = 3000000\nldap_idmap_range_max = 3999999\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("conf.d/10-a.conf"),
            "[domain/a]\nid_provider = ad\n",
        )
        .unwrap();
        // Not a drop-in: wrong suffix, and a hidden file.
        std::fs::write(
            d.path().join("conf.d/30-c.conf.bak"),
            "[domain/c]\nid_provider = ad\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("conf.d/.40.conf"),
            "[domain/d]\nid_provider = ad\n",
        )
        .unwrap();
        // A drop-in that is only keys never lands in the section of the one before it.
        std::fs::write(
            d.path().join("conf.d/15-keys.conf"),
            "ldap_idmap_range_min = 5\n",
        )
        .unwrap();
        assert_eq!(
            idmap_ranges(&read_sssd(&sssd), ""),
            vec![(200_000, 2_000_000_001), (3_000_000, 1_000_000)]
        );
        let extra = d.path().join("domains.conf");
        std::fs::write(&extra, "idmap config CORP : range = 10000-19999\n").unwrap();
        let smb = d.path().join("smb.conf");
        std::fs::write(
            &smb,
            format!(
                "[global]\n   idmap config * : range = 3000-7999\n   include = {}\n   include = /nonexistent/%U.conf\n",
                extra.display()
            ),
        )
        .unwrap();
        // The included file's own include is not followed (one level).
        let deeper = d.path().join("deeper.conf");
        std::fs::write(&deeper, "idmap config DEEP : range = 50000-59999\n").unwrap();
        std::fs::write(
            &extra,
            format!(
                "idmap config CORP : range = 10000-19999\ninclude = {}\n",
                deeper.display()
            ),
        )
        .unwrap();
        assert_eq!(
            idmap_ranges("", &read_smb(&smb)),
            vec![(3000, 5000), (10_000, 10_000)]
        );
        // Nothing there: nothing read.
        assert_eq!(read_sssd(&d.path().join("none/sssd.conf")), "");
        assert_eq!(read_smb(&d.path().join("none.conf")), "");
    }

    // N1: a stored base that `--subid-base` could not have set is refused when the file is read, and a hand-made one never wraps.
    #[test]
    fn a_stored_subid_base_that_could_wrap_or_shift_the_blocks_is_refused_at_load() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("netns.json");
        let with = |base: u32| {
            let s = NetState {
                subid_base: Some(base),
                ..NetState::default()
            };
            std::fs::write(&path, serde_json::to_string(&s).unwrap()).unwrap();
            NetState::load(&path)
        };
        for bad in [0x9000_0000, 0x8000_0000, 0x7000_0001, 0, 0xFFFF_0000] {
            let e = with(bad).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{bad:#x}");
            assert!(e.to_string().contains("subid_base"), "{bad:#x}: {e}");
        }
        assert_eq!(with(0x6000_0000).unwrap().subid_base(), 0x6000_0000);
        // Even a state built in memory with such a base never gives a wrapped id.
        let mut s = NetState {
            subid_base: Some(0xFFFF_0000),
            ..NetState::default()
        };
        assert_eq!(s.subid_blocks(), 0);
        assert!(s.subids_for(&user('a'), &[]).is_err());
    }

    // The install says when a base lies where systemd-nspawn picks ids from.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_base_below_the_default_is_warned_about() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("netns.json");
        let opts = |base| SetupOpts {
            subid_base: Some(base),
            off: true,
            ..SetupOpts::default()
        };
        let said = setup(&opts(0x6000_0000), &path).unwrap();
        assert!(
            said.iter()
                .any(|l| l.contains("warning") && l.contains("nspawn")),
            "{said:?}"
        );
        let said = setup(&opts(0x7000_0000), &path).unwrap();
        assert!(!said.iter().any(|l| l.contains("warning")), "{said:?}");
    }

    // The admin's base: valid ones only, and the legacy purge treats ranges inside it as ours.
    #[test]
    fn an_admin_base_is_a_multiple_of_the_range_width_below_2_31_and_moves_the_block() {
        assert!(check_subid_base(0x6000_0000).is_ok());
        for bad in [0x6000_0001, 0, 0x7FFF_8000, 0x8000_0000, 65_536] {
            assert!(check_subid_base(bad).is_err(), "{bad:#x}");
        }
        let mut s = NetState {
            subid_base: Some(0x6000_0000),
            ..NetState::default()
        };
        let (start, _) = s.subids_for(&user('a'), &[]).unwrap();
        assert_eq!(start, 0x6000_0000);
        assert_eq!(s.subids_of(&user('a')), Some((0x6000_0000, SUBID_COUNT)));
        let text = format!("{}:{}:65536\n", user('a'), 0x6000_0000u32);
        assert!(legacy_subid_lines(&text, 0x6000_0000).is_empty());
        assert_eq!(legacy_subid_lines(&text, SUBID_BASE).len(), 1);
    }

    // N2: a range a crewmate already has is checked again at every request.
    #[test]
    fn a_range_that_someone_else_now_overlaps_is_refused_naming_the_colliding_line() {
        let mut s = NetState::default();
        let a = user('a');
        let (start, _) = s.subids_for(&a, &[]).unwrap();
        let e = s.subids_for(&a, &[(start + 10, 5)]).unwrap_err();
        assert!(
            e.contains("overlaps") && e.contains(&format!("{}:5", start + 10)),
            "{e}"
        );
        assert_eq!(s.subids_for(&a, &[(start + 65_536, 5)]).unwrap().0, start);
    }

    // N3: two writers (the provisioning service and the install) never write an older state over the other's.
    #[test]
    fn concurrent_read_change_write_cycles_under_the_lock_lose_no_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::sync::Arc::new(dir.path().join("netns.json"));
        NetState::default().save(&path).unwrap();
        let threads: Vec<_> = (0..8u8)
            .map(|n| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for k in 0..10u8 {
                        let _l = NetState::lock(&path).unwrap();
                        let mut s = NetState::load(&path).unwrap();
                        let u = format!("atlas-cm-{n:02x}{k:02x}00000000");
                        // (a read-modify-write with a pause in the middle, where an unlocked writer would lose the other's slot)
                        s.slot_for(&u).unwrap();
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        s.save(&path).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(NetState::load(&path).unwrap().slots.len(), 80);
    }

    #[test]
    fn what_a_crewmates_chain_lets_out_carries_the_mark_docker_user_accepts_and_nothing_else_is_accepted()
     {
        let mut s = NetState::default();
        let a = user('a');
        s.slot_for(&a).unwrap();
        let p = Policy {
            dns: vec!["1.1.1.1".to_string()],
            allow: vec!["100.65.0.9".to_string()],
            ..Default::default()
        };
        let rules = netns_ruleset(
            &[(a.clone(), p, s.addr_of(&a).unwrap())],
            &s.prefix().unwrap(),
        );
        let chain = rules
            .split("chain fwd_aaaaaaaaaaaa {")
            .nth(1)
            .unwrap()
            .split("chain in_")
            .next()
            .unwrap();
        for line in chain.lines().filter(|l| l.trim_end().ends_with("accept")) {
            let established = line.contains("ct state established,related");
            assert!(
                established ^ line.contains(&format!("ct mark set {NET_MARK} accept")),
                "{line}"
            );
        }
        for want in [
            "th dport 53 ct mark set",
            "ip daddr 100.65.0.9 ct mark set",
            "tcp dport { 22, 80, 443 } ct mark set",
        ] {
            assert!(chain.contains(want), "{want} in {chain}");
        }
    }

    #[test]
    fn a_server_with_no_resolver_to_forward_to_opens_no_port_53_at_all() {
        let mut s = NetState::default();
        let a = user('a');
        s.slot_for(&a).unwrap();
        let mut p = Policy::default();
        let rules = netns_ruleset(
            &[(a.clone(), p.clone(), s.addr_of(&a).unwrap())],
            &s.prefix().unwrap(),
        );
        assert!(!rules.contains("dport 53"), "{rules}");
        p.dns = vec!["1.1.1.1".to_string()];
        let rules = netns_ruleset(
            &[(a.clone(), p, s.addr_of(&a).unwrap())],
            &s.prefix().unwrap(),
        );
        assert!(
            rules.contains("ip daddr { 1.1.1.1 } meta l4proto { udp, tcp } th dport 53 ct mark set 0xa71a accept"),
            "{rules}"
        );
    }

    #[test]
    fn a_prefix_gives_every_crewmate_its_own_pair_of_addresses() {
        let p = Prefix::parse(DEFAULT_PREFIX).unwrap();
        assert_eq!(p.slots(), 32768);
        assert_eq!(
            p.pair(0),
            Some(("198.18.0.1".parse().unwrap(), "198.18.0.2".parse().unwrap()))
        );
        assert_eq!(
            p.pair(1),
            Some(("198.18.0.5".parse().unwrap(), "198.18.0.6".parse().unwrap()))
        );
        assert_eq!(
            p.pair(32767).unwrap().1,
            "198.19.255.254".parse::<Ipv4Addr>().unwrap()
        );
        assert!(p.pair(32768).is_none());
        assert!(p.contains("198.19.4.4".parse().unwrap()));
        assert!(!p.contains("198.20.0.1".parse().unwrap()));
    }

    #[test]
    fn a_prefix_that_is_not_a_block_or_too_small_or_too_big_is_refused() {
        for bad in [
            "198.18.0.1/15",
            "198.18.0.0",
            "198.18.0.0/27",
            "198.18.0.0/7",
            "x/15",
            "198.18.0.0/x",
        ] {
            assert!(Prefix::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Prefix::parse("10.99.0.0/16").unwrap().slots(), 16384);
    }

    #[test]
    fn slots_are_unique_stable_and_reused_after_a_crewmate_is_gone() {
        let mut s = NetState::default();
        let (a, b, c) = (user('a'), user('b'), user('c'));
        assert_eq!(s.slot_for(&a), Ok(0));
        assert_eq!(s.slot_for(&b), Ok(1));
        assert_eq!(s.slot_for(&a), Ok(0), "asking again changes nothing");
        s.slots.remove(&a);
        assert_eq!(s.slot_for(&c), Ok(0), "the lowest free slot comes back");
        assert!(s.slot_for("root").is_err() && s.slot_for("atlas-cm-xyz").is_err());
        let addr = s.addr_of(&b).unwrap();
        assert_eq!(addr.host_if, "vh-bbbbbbbbbbbb");
        assert_eq!(addr.host_if.len(), 15, "the longest name Linux takes");
        assert_eq!(addr.gateway.to_string(), "198.18.0.5");
        assert_eq!(
            s.subids_of(&b),
            None,
            "a crewmate with no containers has no range"
        );
    }

    #[test]
    fn subuid_ranges_start_above_every_distribution_maximum_and_are_never_given_twice() {
        let mut s = NetState::default();
        let (a, b, c) = (user('a'), user('b'), user('c'));
        let first = s.subids_for(&a, &[]).unwrap();
        assert!(
            first.0 > 600_100_000 && first.0 < 0x8000_0000,
            "above SUB_UID_MAX: {first:?}"
        );
        assert_eq!(
            s.subids_for(&a, &[]).unwrap(),
            first,
            "asking again changes nothing"
        );
        let second = s.subids_for(&b, &[]).unwrap();
        assert_eq!(second.0, first.0 + SUBID_COUNT);
        // The crewmate is deleted (its slot is freed): its range is not handed to the next one.
        s.slots.remove(&a);
        let third = s.subids_for(&c, &[]).unwrap();
        assert_eq!(third.0, second.0 + SUBID_COUNT, "the first range came back");
        // The state keeps the counter across a reload.
        let reloaded: NetState = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(reloaded.subid_next, 3);
    }

    #[test]
    fn a_range_that_overlaps_one_in_etc_subuid_is_skipped_and_the_users_own_lines_are_not_taken() {
        let mut s = NetState::default();
        let a = user('a');
        let etc = format!(
            "alice:100000:65536\n{a}:{SUBID_BASE}:{SUBID_COUNT}\nbob:{}:10\nnot a line\n",
            SUBID_BASE + 5
        );
        let taken = subid_ranges_of(&etc, &a);
        assert_eq!(taken, vec![(100_000, 65_536), (SUBID_BASE + 5, 10)]);
        // bob's 10 ids fall inside the first block: the crewmate gets the next one.
        assert_eq!(
            s.subids_for(&a, &taken).unwrap().0,
            SUBID_BASE + SUBID_COUNT
        );
        assert!(has_subid_range(&etc, &a, SUBID_BASE, SUBID_COUNT));
        assert!(!has_subid_range(&etc, &a, SUBID_BASE + 1, SUBID_COUNT));
    }

    #[test]
    fn a_full_block_says_so_instead_of_reusing_an_address() {
        let mut s = NetState {
            prefix: "10.9.0.0/26".into(),
            ..Default::default()
        };
        for i in 0..16u32 {
            s.slots.insert(format!("atlas-cm-{i:012x}"), i);
        }
        let err = s.slot_for(&user('f')).unwrap_err();
        assert!(err.contains("all 16"), "{err}");
    }

    #[test]
    fn the_state_file_is_owner_only_survives_a_reload_and_a_bad_one_is_not_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        assert_eq!(
            NetState::load(&path).unwrap(),
            NetState::default(),
            "no file: namespaces off"
        );
        assert!(!enabled_in(&path).unwrap());
        let mut s = NetState {
            enabled: true,
            ..Default::default()
        };
        s.slot_for(&user('a')).unwrap();
        s.save(&path).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(NetState::load(&path).unwrap(), s);
        assert!(enabled_in(&path).unwrap());
        std::fs::write(&path, "{not json").unwrap();
        assert!(NetState::load(&path).is_err());
        assert!(
            enabled_in(&path).is_err(),
            "a file that cannot be read never means 'off'"
        );
    }

    #[test]
    fn the_rules_give_each_crewmate_forward_and_input_chains_keyed_by_its_veth() {
        let mut s = NetState::default();
        let (a, b) = (user('a'), user('b'));
        s.slot_for(&a).unwrap();
        s.slot_for(&b).unwrap();
        let users: Vec<NetUser> = [&a, &b]
            .iter()
            .map(|u| ((*u).clone(), pol(), s.addr_of(u).unwrap()))
            .collect();
        let rules = netns_ruleset(&users, &s.prefix().unwrap());
        // The tables are replaced whole.
        assert!(rules.starts_with("table inet atlas_crew_net\ndelete table inet atlas_crew_net\n"));
        // Each crewmate: its own chains.
        for chain in [
            "fwd_aaaaaaaaaaaa",
            "in_aaaaaaaaaaaa",
            "fwd_bbbbbbbbbbbb",
            "in_bbbbbbbbbbbb",
        ] {
            assert!(rules.contains(&format!("chain {chain} {{")), "{chain}");
        }
        // Dispatch by interface, and no crewmate to another crewmate.
        assert!(rules.contains(r#"iifname vmap { "vh-aaaaaaaaaaaa" : jump fwd_aaaaaaaaaaaa, "vh-bbbbbbbbbbbb" : jump fwd_bbbbbbbbbbbb }"#));
        let first_forward_rule = rules
            .split("chain forward {")
            .nth(1)
            .unwrap()
            .lines()
            .nth(2)
            .unwrap();
        assert_eq!(
            first_forward_rule.trim(),
            r#"iifname "vh-*" oifname "vh-*" drop"#
        );
        // Its own gateway address, the hook port and the capture proxy's ports, then nothing else of this machine.
        let ina = rules
            .split("chain in_aaaaaaaaaaaa {")
            .nth(1)
            .unwrap()
            .split('}')
            .next()
            .unwrap();
        assert!(
            ina.contains("ip daddr 198.18.0.1 tcp dport 47631 accept"),
            "{ina}"
        );
        assert!(
            ina.contains("ip daddr 198.18.0.1 tcp dport 47640-47671 accept"),
            "{ina}"
        );
        assert!(
            !ina.contains("198.18.0.5"),
            "another crewmate's gateway is not its own: {ina}"
        );
        assert!(ina.trim_end().ends_with("drop"), "{ina}");
        // The crewmates' own block is private to the crewmate: no crewmate reaches another by address or the gateway.
        let fa = rules
            .split("chain fwd_aaaaaaaaaaaa {")
            .nth(1)
            .unwrap()
            .split("chain in_")
            .next()
            .unwrap();
        assert!(fa.contains("198.18.0.0/15"), "{fa}");
        assert!(
            !fa.contains("127.0.0.1"),
            "namespace mode has no loopback rule: {fa}"
        );
        // NAT for the block.
        assert!(rules.contains("ip saddr 198.18.0.0/15 oifname != \"vh-*\" masquerade"));
        // No crewmates: still loadable (a table with chains that fall through).
        let none = netns_ruleset(&[], &s.prefix().unwrap());
        assert!(!none.contains("vmap") && none.contains("chain forward"));
    }

    #[test]
    fn a_crewmates_forward_chain_keeps_the_order_and_policy_of_its_output_chain() {
        let mut s = NetState::default();
        let a = user('a');
        s.slot_for(&a).unwrap();
        let policy = Policy {
            deny4: vec!["203.0.113.7".into()],
            reject_ssh: true,
            dns: vec!["1.1.1.1".into()],
            allow: vec!["100.65.0.9".into()],
            tcp_ports: vec![22, 80, 443, 8080],
            ..Default::default()
        };
        let rules = netns_ruleset(
            &[(a.clone(), policy, s.addr_of(&a).unwrap())],
            &s.prefix().unwrap(),
        );
        let chain = rules
            .split("chain fwd_aaaaaaaaaaaa {")
            .nth(1)
            .unwrap()
            .split("chain in_")
            .next()
            .unwrap();
        let at = |needle: &str| {
            chain
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} in {chain}"))
        };
        let (deny, ssh, est, dns, allow, never, ports, drop) = (
            at("ip daddr { 203.0.113.7 } reject"),
            at("tcp dport 22 reject with tcp reset"),
            at("ct state established,related accept"),
            at(
                "ip daddr { 1.1.1.1 } meta l4proto { udp, tcp } th dport 53 ct mark set 0xa71a accept",
            ),
            at("ip daddr 100.65.0.9 ct mark set 0xa71a accept"),
            at("ip daddr { 10.0.0.0/8"),
            at("tcp dport { 22, 80, 443, 8080 } ct mark set 0xa71a accept"),
            chain.rfind("    drop").unwrap(),
        );
        assert!(
            deny < ssh
                && ssh < est
                && est < dns
                && dns < allow
                && allow < never
                && never < ports
                && ports < drop,
            "{chain}"
        );
    }

    #[test]
    fn resolvers_split_a_loopback_stub_from_the_servers_behind_it() {
        // Ubuntu: the stub is systemd-resolved's loopback address, the real servers are in its own file.
        let r = resolvers_of(
            "nameserver 127.0.0.53\noptions edns0\nsearch x\n",
            Some("nameserver 1.1.1.1\nnameserver fe80::1%eth0\nnameserver 192.168.15.1\n"),
        );
        assert_eq!(r.listen, vec!["127.0.0.53".parse::<Ipv4Addr>().unwrap()]);
        assert_eq!(
            r.upstream,
            ["1.1.1.1", "192.168.15.1"]
                .map(|a| a.parse::<Ipv4Addr>().unwrap())
                .to_vec()
        );
        // A machine with real servers in /etc/resolv.conf: the crewmate asks them directly, nothing to forward.
        let r = resolvers_of(
            "nameserver 10.0.0.2\nnameserver 8.8.8.8\n",
            Some("nameserver 1.1.1.1\n"),
        );
        assert!(r.listen.is_empty());
        assert_eq!(r.upstream.len(), 2);
        // Only a loopback resolver and no list behind it: nothing to forward to.
        let r = resolvers_of("nameserver 127.0.0.1\n", None);
        assert_eq!((r.listen.len(), r.upstream.len()), (1, 0));
        // Two loopback addresses are both answered.
        let r = resolvers_of(
            "nameserver 127.0.0.53\nnameserver 127.0.0.1\n",
            Some("nameserver 9.9.9.9\n"),
        );
        assert_eq!(r.listen.len(), 2);
    }

    #[test]
    fn a_range_that_overlaps_a_route_of_the_machine_is_found_and_the_default_route_is_not_one() {
        let table = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
            eth0\t00000000\t010FA8C0\t0003\t0\t0\t0\t00000000\t0\t0\t0\n\
            eth0\t000FA8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\n\
            docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\n";
        assert_eq!(
            route_overlap(&Prefix::parse(DEFAULT_PREFIX).unwrap(), table),
            None
        );
        let hit = route_overlap(&Prefix::parse("192.168.0.0/16").unwrap(), table).unwrap();
        assert_eq!(hit, "192.168.15.0/24 on eth0");
        // A block that holds a route is as bad as one inside it.
        let hit = route_overlap(&Prefix::parse("172.0.0.0/8").unwrap(), table).unwrap();
        assert!(hit.starts_with("172.17.0.0/16"), "{hit}");
        // /proc/net/route is little-endian hex: 198.18.0.0/15 is 0000_12C6 with mask 0000_FEFF.
        let ours = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
            tun0\t000012C6\t0\t0001\t0\t0\t0\t0000FEFF\n";
        assert!(route_overlap(&Prefix::parse(DEFAULT_PREFIX).unwrap(), ours).is_some());
    }

    #[test]
    fn the_forwarder_answers_over_udp_and_tcp_through_its_upstream() {
        use std::net::{TcpListener, UdpSocket};
        use std::sync::Arc;
        // A resolver of its own that echoes the query back upper-cased, over both transports.
        let up_udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = up_udp.local_addr().unwrap().port();
        let up_tcp = TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            while let Ok((n, from)) = up_udp.recv_from(&mut buf) {
                let _ = up_udp.send_to(&buf[..n].to_ascii_uppercase(), from);
            }
        });
        std::thread::spawn(move || {
            while let Ok((mut c, _)) = up_tcp.accept() {
                use std::io::{Read, Write};
                let mut b = [0u8; 64];
                if let Ok(n) = c.read(&mut b) {
                    let _ = c.write_all(&b[..n].to_ascii_uppercase());
                }
            }
        });
        let servers = Arc::new(parking_lot::Mutex::new(vec![Ipv4Addr::LOCALHOST]));
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let (uaddr, taddr) = (udp.local_addr().unwrap(), tcp.local_addr().unwrap());
        let _fw =
            DnsForwarder::serve(vec![udp], vec![tcp], Arc::new(Direct { servers, port })).unwrap();

        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        c.send_to(b"who is example.com", uaddr).unwrap();
        let mut buf = [0u8; 64];
        let n = c.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"WHO IS EXAMPLE.COM");

        use std::io::{Read, Write};
        let mut t = std::net::TcpStream::connect(taddr).unwrap();
        t.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        t.write_all(b"tcp query").unwrap();
        let mut out = vec![0u8; 9];
        t.read_exact(&mut out).unwrap();
        assert_eq!(out, b"TCP QUERY");
    }

    #[test]
    fn a_dead_upstream_gives_no_answer_instead_of_hanging_the_forwarder() {
        use std::net::UdpSocket;
        let servers = std::sync::Arc::new(parking_lot::Mutex::new(vec![]));
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let _fw = DnsForwarder::serve(
            vec![udp],
            vec![],
            std::sync::Arc::new(Direct { servers, port: 53 }),
        )
        .unwrap();
        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_millis(600)))
            .unwrap();
        c.send_to(b"x", addr).unwrap();
        assert!(c.recv(&mut [0u8; 8]).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_commands_that_connect_a_namespace_make_the_veth_inside_and_send_its_host_end_out() {
        let mut s = NetState::default();
        s.slot_for(&user('a')).unwrap();
        let addr = s.addr_of(&user('a')).unwrap();
        let (host, inner) = build_veth_commands(&addr, 4242);
        assert_eq!(
            inner[0].join(" "),
            "ip link add vc type veth peer name vh-aaaaaaaaaaaa netns 4242"
        );
        assert!(
            inner
                .iter()
                .any(|c| c.join(" ") == "ip route add default via 198.18.0.1")
        );
        assert!(
            inner
                .iter()
                .any(|c| c.join(" ") == "ip addr add 198.18.0.2/30 dev vc")
        );
        assert_eq!(
            host[0].join(" "),
            "ip addr add 198.18.0.1/30 dev vh-aaaaaaaaaaaa"
        );
    }

    /// Needs root (a namespace, a veth): runs in the real-systemd end-to-end job and on a root shell.
    /// A restart of the provisioning service gets the namespaces back from systemd's store; the crewmate's agent that is still
    /// running in one must keep it (and its veth), not get a new, empty one at the next `NetnsFd`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and iproute2 on Linux (see docs/contributing.md)"]
    fn a_restarted_service_adopts_the_namespace_systemd_kept_and_does_not_rebuild_it() {
        if atlas_core::sys::euid() != 0
            || !Path::new("/usr/sbin/ip").exists() && !Path::new("/sbin/ip").exists()
        {
            crate::crew::spawn::testing::skipped(format_args!("needs root and iproute2"));
            return;
        }
        let user = "atlas-cm-0000000000e2".to_string();
        let mut s = NetState::default();
        s.slot_for(&user).unwrap();
        let addr = s.addr_of(&user).unwrap();
        let res = Resolvers::default();
        let before = Namespaces::default();
        before.ensure(&user, &addr, &res).unwrap();
        let kept = before.fd(&user).unwrap();
        // The restarted process: a name of ours, and one that is not a crewmate's (released, not adopted).
        let stray = before.fd(&user).unwrap();
        let after = Namespaces::default();
        after.adopt_stored(vec![
            (format!("netns-{user}"), kept),
            ("netns-not-a-crewmate".to_string(), stray),
        ]);
        after.ensure(&user, &addr, &res).unwrap();
        let (a, b) = (before.fd(&user).unwrap(), after.fd(&user).unwrap());
        assert!(
            sys::same_namespace(a.as_raw_fd(), b.as_raw_fd()),
            "the restarted service built another namespace"
        );
        assert!(after.fd("netns-not-a-crewmate").is_err());
        let listing = sys::in_namespace(&b, || {
            let out = std::process::Command::new("ip")
                .args(["-br", "addr"])
                .output()?;
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        })
        .unwrap();
        assert!(listing.contains("vc@"), "the veth survived: {listing}");
        before.remove(&user, Some(&addr)).unwrap();
    }

    /// Needs root (a namespace, a veth): runs in CI's root job and on a root shell.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and iproute2 on Linux (see docs/contributing.md)"]
    fn a_real_namespace_has_its_own_loopback_a_veth_and_answers_on_its_stub() {
        if atlas_core::sys::euid() != 0
            || !Path::new("/usr/sbin/ip").exists() && !Path::new("/sbin/ip").exists()
        {
            crate::crew::spawn::testing::skipped(format_args!("needs root and iproute2"));
            return;
        }
        let user = "atlas-cm-0000000000e1".to_string();
        let mut s = NetState::default();
        s.slot_for(&user).unwrap();
        let addr = s.addr_of(&user).unwrap();
        let ns = Namespaces::default();
        let res = Resolvers {
            listen: vec![],
            upstream: vec![],
        };
        ns.ensure(&user, &addr, &res).unwrap();
        // Idempotent.
        ns.ensure(&user, &addr, &res).unwrap();
        let fd = ns.fd(&user).unwrap();
        let listing = sys::in_namespace(&fd, || {
            let out = std::process::Command::new("ip")
                .args(["-br", "addr"])
                .output()?;
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        })
        .unwrap();
        assert!(
            listing.contains("lo ") && listing.contains("vc@") && listing.contains("198.18.0.2/30"),
            "{listing}"
        );
        assert!(
            !listing.contains("eth") && !listing.contains("docker"),
            "nothing of the host: {listing}"
        );
        // The host end exists and is addressed.
        let host = std::process::Command::new("ip")
            .args(["-br", "addr", "show", &addr.host_if])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&host.stdout).contains("198.18.0.1/30"));
        // Its own loopback: a server on 127.0.0.1 in it is not on the host's.
        let l = sys::in_namespace(&fd, || std::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(
            std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
            "the host's loopback is not the crewmate's"
        );
        sys::in_namespace(&fd, || {
            std::net::TcpStream::connect(("127.0.0.1", port)).map(|_| ())
        })
        .unwrap();
        ns.remove(&user, Some(&addr)).unwrap();
        assert!(
            !Path::new("/sys/class/net").join(&addr.host_if).exists(),
            "the veth goes with the crewmate"
        );
    }
}
