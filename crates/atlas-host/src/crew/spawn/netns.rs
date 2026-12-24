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

mod accounts;
mod address;
mod resolvers;
mod ruleset;
mod setup;
mod state;
#[cfg(test)]
mod test_users;

use address::mask;
use fdstore::{NAME_PREFIX, recovered, remove, store};
use setup::run_tool;
use sys::{in_namespace, new_namespace, same_namespace};
#[cfg(test)]
use test_users::pol;
use test_users::user;
mod dns;
#[cfg(target_os = "linux")]
pub mod fdstore;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod stub;
#[cfg(target_os = "linux")]
pub mod sys;
pub use accounts::{
    account_ids, has_subid_range, idmap_ranges, read_smb, read_sssd, remote_accounts,
    subid_ranges_of, unlisted_accounts,
};
pub use address::{NetAddr, Prefix, host_if};
pub use resolvers::{Resolvers, resolvers_of};
pub use ruleset::netns_ruleset;
#[cfg(target_os = "linux")]
pub use setup::setup;
#[cfg(not(target_os = "linux"))]
pub use setup::setup;
pub use setup::{SetupOpts, route_overlap};
pub use state::{NetLock, NetState, drop_legacy_containers, enabled_in, legacy_subid_lines};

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

// ---- the rules --------------------------------------------------------------------------------

/// `(user, what it may reach, where it sits)`.
pub type NetUser = (String, Policy, NetAddr);

#[cfg(target_os = "linux")]
pub use linux::{Namespaces, build_veth_commands};

#[cfg(not(target_os = "linux"))]
pub use stub::Namespaces;

pub use dns::{Direct, DnsForwarder, Upstream, exchange};
