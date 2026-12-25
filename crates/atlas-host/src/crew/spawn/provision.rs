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

mod client;
#[cfg(test)]
mod fake_host;
mod files;
mod plan;
mod rules;
mod service;
mod system;

pub use client::ProvClient;
#[cfg(test)]
use fake_host::{Rec, run_plan};
#[cfg(test)]
use fake_host::{USER, cfg};
pub use files::crewmate_users_in;
use files::{Kind, ensure};
pub use plan::{Host, PlanCfg, Step, Who, deprovision_plan, execute, provision_plan};
pub use rules::{Policy, egress_ruleset};
pub(crate) use rules::{deny_rules, dns_rules, port_rules};
pub use service::Service;
pub use system::{Entry, State, System};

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

// ---- egress -----------------------------------------------------------------------------------

pub use super::layout::{EGRESS_FILE, EGRESS_STATE_FILE, GUARD_PORTS, HOOK_PORT};

pub(crate) use super::egress::{NEVER, NEVER6};
