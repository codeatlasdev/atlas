//! What the page of an isolated crewmate's capture may reach (security review 4, C1).
//!
//! The runner (`node runner.mjs`) runs as the crew user, outside every crewmate's firewall chain, and loads whatever
//! URL the crewmate gives it, so a crewmate could screenshot another crewmate's dev server on `127.0.0.1`, the cloud
//! metadata service, or any private address of the server's network, and read the picture. Two things stop that, both
//! deciding with [`decide`]:
//!
//! - [`Reach::check_url`] refuses the URL itself before any browser starts (the clear answer an agent reads);
//! - [`Guard`] is a forward proxy the browser is started with, so **every** connection the page makes (its
//!   subresources, scripts, WebSockets and each hop of a redirect, which Playwright's `route` never sees) is decided
//!   again, and connects to the address that was checked: a name that resolves to a private address one moment and a
//!   public one the next (DNS rebinding) connects to the first or to nothing.
//!
//! The rule: an unspecified address (`0.0.0.0`, `::`: a connect to it reaches this machine's loopback) and an address of
//! [`NEVER`]/[`NEVER6`] (private, link-local with the metadata service, CGNAT) are refused;
//! this machine's own addresses (loopback, and any interface's) are reachable only on a port whose listening socket
//! belongs to the asking crewmate's uid (`/proc/net/tcp{,6}`); everything else (the public internet) is allowed.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::spec::Reach;
use crate::crew::spawn::egress::{self, Applied};
use crate::crew::spawn::layout::GUARD_PORTS;
use crate::crew::spawn::provision::{NEVER, NEVER6};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest request head the proxy reads (a browser's are a few KB).
const MAX_HEAD: usize = 32 * 1024;

/// What the proxy judges a public destination by, asked **for every request**: hostd re-writes the crewmate's applied set
/// when its policy or its tasks change, and a capture that outlives that change must follow it.
pub(crate) type Rules = Arc<dyn Fn() -> Applied + Send + Sync>;

/// [`Rules`] that never change.
pub(crate) fn fixed(a: Arc<Applied>) -> Rules {
    Arc::new(move || (*a).clone())
}

/// Connections one proxy serves at once: a browser holds a few dozen at the most, and any other user of the port is held to
/// this, so it cannot spend hostd's descriptors.
const MAX_CONNECTIONS: usize = 64;
/// How long a client may take to send its request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest a tunnel lives: a capture is over by then (`capture::TIMEOUT`), and a tunnel opened under rules that have since
/// changed must not outlive them for ever.
const TUNNEL_MAX: Duration = Duration::from_secs(300);

/// The listening sockets of this machine, as `/proc/net/tcp` and `/proc/net/tcp6` print them (concatenated).
type Tables = Arc<dyn Fn() -> String + Send + Sync>;

/// Test seam (set under `capture::TEST_LOCK`): the listening sockets a real browser run is judged by, in place of this
/// machine's, so one process can play two crewmates' servers.
#[cfg(test)]
pub(crate) static TEST_TABLES: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);

fn proc_tables() -> String {
    #[cfg(test)]
    if let Some(t) = TEST_TABLES.lock().clone() {
        return t;
    }
    let mut all = String::new();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        // tree-access: the kernel's /proc tables, and an lstat (no link followed) of the crewmate's home for its uid
        all.push_str(&std::fs::read_to_string(f).unwrap_or_default());
        all.push('\n');
    }
    all
}

impl Reach {
    /// The reach of crewmate `id`: `Ok(None)` when it is not an isolated crewmate (a server without the helper:
    /// nothing separates it from the crew user, so there is nothing to protect it from), an error when it is one and
    /// its user cannot be told (never an unlimited capture for it). The uid is the owner of the crewmate's home:
    /// provisioning gives it to the crewmate, which cannot give it to anyone else.
    pub fn of(store: &crate::crew::store::CrewStore, id: &str) -> Result<Option<Self>, String> {
        // tree-access: the kernel's /proc tables, and an lstat (no link followed) of the crewmate's home for its uid
        use std::os::unix::fs::MetadataExt;
        let Some(iso) = store.isolated(id) else {
            return Ok(None);
        };
        let home = iso.home();
        let runner = store
            .isolation()
            .map(|setup| super::runas::AsCrewmate::of(setup, &iso));
        // What the crewmate's firewall chain holds, as hostd last applied it (`crew::egress`): the proxy judges a page's
        // connections by the same rules, because it connects from hostd's uid, which no chain binds. None applied yet: no
        // capture (it would be the one way out of the rules).
        let egress = crate::crew::egress::read_applied(store, id).ok_or_else(|| {
            format!(
                "capture: crewmate {id}'s network rules have not been applied yet, so nothing is loaded for it (they are applied when its next task starts)"
            )
        })?;
        let sandbox_required = crate::crew::egress::capture_sandbox_required(store, id);
        let dir = store.crewmate_dir(id);
        let live: Rules =
            Arc::new(move || crate::crew::egress::read_applied_in(&dir).unwrap_or_default());
        // tree-access: the kernel's /proc tables, and an lstat (no link followed) of the crewmate's home for its uid
        std::fs::symlink_metadata(&home)
            .map(|m| {
                Some(Self {
                    uid: m.uid(),
                    crewmate: id.to_string(),
                    egress: Arc::new(egress),
                    live: Some(live),
                    sandbox_required,
                    audit: None,
                    runner,
                })
            })
            .map_err(|e| {
                format!(
                    "capture: cannot tell which user crewmate {id} runs as ({}: {e})",
                    home.display()
                )
            })
    }

    /// What the proxy judges by: the applied set as it is on disk at each request, or the one this reach holds.
    pub(crate) fn rules(&self) -> Rules {
        self.live
            .clone()
            .unwrap_or_else(|| fixed(self.egress.clone()))
    }

    /// The same, recording what a capture learns about its browser (`capture_sandbox`) in `audit`.
    pub(crate) fn audited(mut self, audit: Option<Arc<crate::crew::audit::Audit>>) -> Self {
        self.audit = audit;
        self
    }

    /// Refuse `url` when its host is out of reach: a refusal reads as the reason, an `Ok` as "the browser may try".
    pub async fn check_url(&self, url: &str) -> Result<(), String> {
        let (host, port) = authority(url).ok_or_else(|| format!("capture: '{url}' has no host"))?;
        decide(
            &host,
            port,
            self.uid,
            &(Arc::new(proc_tables) as Tables),
            &self.egress,
        )
        .await
        .map(|_| ())
    }
}

/// `(host, port)` of an http(s) URL: userinfo dropped, brackets of an IPv6 literal removed, the scheme's port when
/// there is none.
fn authority(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let default = match scheme.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    split_host_port(auth, default)
}

fn split_host_port(auth: &str, default: u16) -> Option<(String, u16)> {
    if let Some(v6) = auth.strip_prefix('[') {
        let (host, rest) = v6.split_once(']')?;
        let port = match rest.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if rest.is_empty() => default,
            None => return None,
        };
        return Some((host.to_string(), port));
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (auth, default),
    };
    (!host.is_empty()).then(|| (host.to_string(), port))
}

/// Resolve `host` and judge every address it has: the first one is what a connection must use (pinned), and a name
/// with any forbidden address is refused as a whole (a browser would try the others).
async fn decide(
    host: &str,
    port: u16,
    uid: u32,
    tables: &Tables,
    egress: &Applied,
) -> Result<SocketAddr, String> {
    let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) if denied_by_name(host, egress) => {
            return Err(format!(
                "capture: {host} is denied by this crewmate's egress rules (deny_hosts of its policy): nothing of it loads through a capture either"
            ));
        }
        Err(_) => tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| format!("capture: resolving {host} took more than {RESOLVE_TIMEOUT:?}"))?
            .map_err(|e| format!("capture: cannot resolve {host}: {e}"))?
            .collect(),
    };
    let first = *addrs
        .first()
        .ok_or_else(|| format!("capture: {host} has no address"))?;
    let table = tables();
    for a in &addrs {
        judge(
            host,
            a.ip(),
            a.port(),
            uid,
            &table,
            is_local(a.ip()),
            egress,
        )?;
    }
    Ok(first)
}

/// A name of `deny_hosts` is refused as the name, before it is resolved: one the lookup failed for (no address recorded)
/// or that now resolves elsewhere is still the host the owner denied.
fn denied_by_name(host: &str, egress: &Applied) -> bool {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    egress.hosts.contains_key(&name)
}

/// Whether `ip` is an address of this machine (assigned to an interface): bind succeeds only for those.
fn is_local(ip: IpAddr) -> bool {
    ip.is_loopback() || std::net::UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok()
}

/// The decision for one address: see the module's rule. `local` is whether `ip` is an address of this machine.
fn judge(
    host: &str,
    ip: IpAddr,
    port: u16,
    uid: u32,
    tables: &str,
    local: bool,
    egress: &Applied,
) -> Result<(), String> {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    };
    let shown = if host == ip.to_string() {
        host.to_string()
    } else {
        format!("{host} ({ip})")
    };
    let private = NEVER.iter().chain(&NEVER6).any(|c| in_cidr(ip, c))
        || ip.is_unspecified()
        || matches!(ip, IpAddr::V4(v4) if v4.octets()[0] == 0 || v4.is_broadcast() || v4.is_multicast())
        || matches!(ip, IpAddr::V6(v6) if v6.is_multicast());
    if private {
        return Err(format!(
            "capture: {shown} is a private, link-local or metadata address: a crewmate's capture does not load other machines of the server's network"
        ));
    }
    if !(local || ip.is_loopback()) {
        return judge_public(&shown, ip, port, egress);
    }
    let here: Vec<u32> = listeners(tables)
        .into_iter()
        .filter(|l| l.port == port && l.covers(ip))
        .map(|l| l.uid)
        .collect();
    if !here.is_empty() && here.iter().all(|u| *u == uid) {
        return Ok(());
    }
    Err(format!(
        "capture: {shown}, port {port} is this server's, and no server of yours listens on it: a crewmate's capture loads only a server its own user started (another crewmate's server is refused)"
    ))
}

/// A public address, judged by the rules of the crewmate's own chain: the proxy connects from hostd's uid, which no chain
/// binds, so without this a capture (or `curl -x` through the proxy during one) would reach what the crewmate's chain
/// refuses: a denied host, port 22 with ssh denied, any port the policy did not open.
fn judge_public(shown: &str, ip: IpAddr, port: u16, egress: &Applied) -> Result<(), String> {
    let (v4, v6) = egress::deny_sets(egress);
    let denied = v4.iter().chain(&v6).any(|entry| match entry.contains('/') {
        true => in_cidr(ip, entry),
        false => entry.parse::<IpAddr>().is_ok_and(|e| e == ip),
    });
    if denied {
        return Err(format!(
            "capture: {shown} is denied by this crewmate's egress rules (deny_hosts of its policy): nothing of it loads through a capture either"
        ));
    }
    if !egress.ports.contains(&port) {
        let why = if port == 22 && !egress.ssh {
            " (ssh is denied for this crewmate)".to_string()
        } else {
            String::new()
        };
        return Err(format!(
            "capture: port {port} of {shown} is not open to this crewmate{why}: its network allows TCP {}",
            egress
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// `ip` inside `cidr` (`a.b.c.d/n` or `x::/n`); a malformed range matches nothing.
fn in_cidr(ip: IpAddr, cidr: &str) -> bool {
    let Some((net, bits)) = cidr.split_once('/') else {
        return false;
    };
    let (Ok(net), Ok(bits)) = (net.parse::<IpAddr>(), bits.parse::<u32>()) else {
        return false;
    };
    let (a, b, width) = match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => (u128::from(u32::from(a)), u128::from(u32::from(b)), 32),
        (IpAddr::V6(a), IpAddr::V6(b)) => (u128::from(a), u128::from(b), 128),
        _ => return false,
    };
    if bits > width {
        return false;
    }
    let shift = width - bits;
    shift == width || a >> shift == b >> shift
}

/// One listening TCP socket of `/proc/net/tcp{,6}`.
#[derive(Debug, PartialEq, Eq)]
struct Listener {
    ip: IpAddr,
    port: u16,
    uid: u32,
}

impl Listener {
    /// Whether a connection to `ip` on this socket's port reaches it: bound to that address, or to every address of
    /// its family (an IPv6 wildcard also takes IPv4, never the reverse: an IPv4 socket cannot answer `::1`). `ip` is
    /// never unspecified here (`judge` refuses those: a connect to `::` goes to `::1`).
    fn covers(&self, ip: IpAddr) -> bool {
        self.ip == ip || (self.ip.is_unspecified() && (self.ip.is_ipv6() || ip.is_ipv4()))
    }
}

/// The sockets in state LISTEN (`0A`) of a `/proc/net/tcp` or `tcp6` text; lines that do not parse are skipped.
fn listeners(text: &str) -> Vec<Listener> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 8 || f[3] != "0A" {
                return None;
            }
            let (addr, port) = f[1].split_once(':')?;
            Some(Listener {
                ip: parse_hex_ip(addr)?,
                port: u16::from_str_radix(port, 16).ok()?,
                uid: f[7].parse().ok()?,
            })
        })
        .collect()
}

/// The uid of the socket that made the connection `peer` -> `local`: the established (`01`) socket of
/// `/proc/net/tcp{,6}` whose own address is `peer` and whose remote address is `local`. The kernel reports the owner,
/// so nothing the other end sends can change it. `None` when there is no such socket (the table has no line for it).
fn client_uid(tables: &str, peer: SocketAddr, local: SocketAddr) -> Option<u32> {
    let want = |text: &str, a: SocketAddr| -> bool {
        text.split_once(':').is_some_and(|(ip, port)| {
            parse_hex_ip(ip) == Some(a.ip()) && u16::from_str_radix(port, 16) == Ok(a.port())
        })
    };
    tables.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() >= 8 && f[3] == "01" && want(f[1], peer) && want(f[2], local))
            .then(|| f[7].parse().ok())
            .flatten()
    })
}

/// An address as the kernel prints it: IPv4 as one little-endian word, IPv6 as four of them. An IPv4-mapped IPv6
/// address (a dual-stack socket's) is the IPv4 one.
fn parse_hex_ip(s: &str) -> Option<IpAddr> {
    let word = |h: &str| u32::from_str_radix(h, 16).ok().map(u32::swap_bytes);
    match s.len() {
        8 => Some(IpAddr::V4(Ipv4Addr::from(word(s)?))),
        32 => {
            let mut bits = 0u128;
            for i in 0..4 {
                bits = bits << 32 | u128::from(word(&s[i * 8..i * 8 + 8])?);
            }
            let v6 = Ipv6Addr::from(bits);
            Some(v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4))
        }
        _ => None,
    }
}

// ── the proxy ───────────────────────────────────────────────────────────────────────────────────────────

/// A forward proxy on this machine's loopback that connects only where [`decide`] allows, for as long as it lives.
pub struct Guard {
    port: u16,
    task: tokio::task::JoinHandle<()>,
    /// The reserved port this proxy listens on, given back to the pool when it ends.
    _lease: Option<Lease>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// ── the ports ───────────────────────────────────────────────────────────────────────────────────────────

/// The loopback ports every crewmate's chain lets a connection through to (`GUARD_PORTS`), bound and **held by hostd for as
/// long as it runs**, so no crewmate can bind one: it could otherwise use them as a channel to another crewmate through the
/// chains' exception, or take them all and stop every capture. A capture borrows one (a clone of the listening socket) and
/// gives it back; the original stays bound and listening in between.
pub struct PortPool {
    slots: parking_lot::Mutex<Vec<(u16, std::net::TcpListener, bool)>>,
    /// Ports of the range that a user who is not a crewmate holds (`(port, uid)`), found when hostd started: a capture is
    /// refused while there are any (see [`PortPool::bind`]).
    taken: Vec<(u16, u32)>,
}

/// What [`PortPool::bind`] needs to know about the machine when a port of the range is already held (hostd restarted
/// and a crewmate's process kept it, or someone else took it). The real one reads `/proc/net/tcp`, the user database and
/// the spawn helper; a test gives its own.
pub trait PortHolders: Send + Sync {
    /// `/proc/net/tcp` and `tcp6` as text.
    fn tables(&self) -> String;
    /// The name of user `uid`, if there is one.
    fn user_name(&self, uid: u32) -> Option<String>;
    /// End every process of crewmate `user` (the spawn helper's `Reap`: by the user's identity, never by a pid).
    fn reap(&self, user: &str) -> std::io::Result<()>;
}

/// The machine's: `/proc/net/tcp` for the owner uid, `getpwuid_r` for its name, the helper's `Reap` for a crewmate.
pub struct SystemHolders(pub Option<crate::crew::spawn::client::Client>);

impl PortHolders for SystemHolders {
    fn tables(&self) -> String {
        proc_tables()
    }

    fn user_name(&self, uid: u32) -> Option<String> {
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: buffers live for the call; `out` points into `pw` on success.
        let rc = unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
        if rc != 0 || out.is_null() || pw.pw_name.is_null() {
            return None;
        }
        // SAFETY: `pw_name` is a NUL-terminated string inside `buf`.
        Some(
            unsafe { std::ffi::CStr::from_ptr(pw.pw_name) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    fn reap(&self, user: &str) -> std::io::Result<()> {
        match &self.0 {
            Some(client) => client.reap(user),
            None => Err(std::io::Error::other("no spawn helper")),
        }
    }
}

/// A port of the pool in use; free again when dropped.
pub struct Lease {
    pool: Arc<PortPool>,
    port: u16,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(slot) = self.pool.slots.lock().iter_mut().find(|s| s.0 == self.port) {
            slot.2 = false;
        }
    }
}

impl PortPool {
    /// Bind `ports` on loopback. A port that is already held (hostd restarted and the one before it left a process of a
    /// crewmate on it, or another user took it) is looked at once: the owner's uid is read from `/proc/net/tcp` (**only
    /// read: no pid of that table is ever signalled**), and
    /// - a crewmate's user (`atlas-cm-<12 hex>`) has its processes ended the way stopping that crewmate does, through the
    ///   helper's `Reap`, and the port is bound again;
    /// - anyone else (root, hostd's own user, an unknown uid) is left alone: the port is recorded as taken, `capture_port_taken
    ///   {port, uid}` goes to the audit, and every capture is refused (a held port of the range is a channel between
    ///   crewmates' chains) until hostd is restarted with the port free.
    pub(crate) fn bind(
        ports: impl IntoIterator<Item = u16>,
        holders: &dyn PortHolders,
        audit: Option<&crate::crew::audit::Audit>,
    ) -> Arc<Self> {
        let (mut slots, mut taken) = (Vec::new(), Vec::new());
        for p in ports {
            let mut result = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, p));
            if result.is_err() {
                let owners: Vec<u32> = listeners(&holders.tables())
                    .into_iter()
                    .filter(|l| l.port == p && l.covers(IpAddr::V4(Ipv4Addr::LOCALHOST)))
                    .map(|l| l.uid)
                    .collect();
                let crewmates: Vec<Option<String>> = owners
                    .iter()
                    .map(|uid| {
                        holders
                            .user_name(*uid)
                            .filter(|n| crate::crew::spawn::validate::slug_of(n).is_ok())
                    })
                    .collect();
                if !owners.is_empty() && crewmates.iter().all(Option::is_some) {
                    for user in crewmates.iter().flatten() {
                        if let Err(e) = holders.reap(user) {
                            // i18n-ignore: log
                            eprintln!(
                                "atlas crew: cannot end the processes of {user} holding capture proxy port {p}: {e}"
                            );
                        }
                    }
                    // The processes die asynchronously: the port is free a moment after the helper answers.
                    for _ in 0..50 {
                        result = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, p));
                        if result.is_ok() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                } else {
                    // Held by anyone else: nothing is touched. The first owner is named (the audit line is one per port).
                    let uid = owners.first().copied().unwrap_or(u32::MAX);
                    if let Some(audit) = audit {
                        audit.record(
                            None,
                            "capture_port_taken",
                            serde_json::json!({ "port": p, "uid": uid }),
                        );
                    }
                    taken.push((p, uid));
                    // i18n-ignore: log
                    eprintln!(
                        "atlas crew: capture proxy port {p} is held by uid {uid}, which is not a crewmate: captures are refused until it is free"
                    );
                    continue;
                }
            }
            match result {
                Ok(l) => slots.push((p, l, false)),
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!("atlas crew: capture proxy port {p} is not available: {e}");
                }
            }
        }
        Arc::new(Self {
            slots: parking_lot::Mutex::new(slots),
            taken,
        })
    }

    /// Ports of the range held by someone who is not a crewmate, with the uid.
    pub fn taken(&self) -> &[(u16, u32)] {
        &self.taken
    }

    /// A free port of the pool: a clone of its socket, and the lease that frees it.
    fn lease(self: &Arc<Self>) -> std::io::Result<(std::net::TcpListener, Lease)> {
        if let Some((port, uid)) = self.taken.first() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                format!(
                    "capture: port {port} of the capture proxy's range is held by uid {uid}, which is not a crewmate, so no capture runs (stop that process and restart hostd; audit: capture_port_taken)"
                ),
            ));
        }
        let mut slots = self.slots.lock();
        let Some(slot) = slots.iter_mut().find(|s| !s.2) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "every capture proxy port is in use: too many captures are running at once",
            ));
        };
        let listener = slot.1.try_clone()?;
        slot.2 = true;
        Ok((
            listener,
            Lease {
                pool: self.clone(),
                port: slot.0,
            },
        ))
    }
}

static POOL: std::sync::OnceLock<Arc<PortPool>> = std::sync::OnceLock::new();

/// Bind and hold [`GUARD_PORTS`] for the life of this process (hostd of a server with isolation, at its start). Once.
#[cfg(not(test))]
pub(crate) fn reserve_ports(holders: &dyn PortHolders, audit: Option<&crate::crew::audit::Audit>) {
    POOL.get_or_init(|| PortPool::bind(GUARD_PORTS, holders, audit));
}

impl Guard {
    /// A proxy for `reach`. When the runner runs as the crewmate (`reach.runner`) the browser is inside the crewmate's
    /// firewall chain, which lets it reach the proxy only on one of [`GUARD_PORTS`]; the proxy then serves only a
    /// connection that a socket of that crewmate's uid made, and judges every destination by the crewmate's own egress rules.
    /// Otherwise it listens on any free port and serves the runner that started it.
    pub async fn start(reach: &Reach) -> std::io::Result<Self> {
        let rules = reach.rules();
        if reach.runner.is_none() {
            return Self::start_with(reach.uid, Arc::new(proc_tables), rules).await;
        }
        match POOL.get() {
            Some(pool) => {
                let (l, lease) = pool.lease()?;
                l.set_nonblocking(true)?;
                Ok(Self::serving(
                    TcpListener::from_std(l)?,
                    reach.uid,
                    Arc::new(proc_tables),
                    rules,
                    true,
                    Some(lease),
                ))
            }
            // No pool (a developer's machine, a test): the first free port of the range, held only while this lives.
            None => Self::bind(reach.uid, Arc::new(proc_tables), rules, true).await,
        }
    }

    async fn start_with(uid: u32, tables: Tables, rules: Rules) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        Ok(Self::serving(listener, uid, tables, rules, false, None))
    }

    /// [`Guard::start`] for the runner that runs as the crewmate, on a port of `GUARD_PORTS` nothing holds.
    async fn bind(
        uid: u32,
        tables: Tables,
        rules: Rules,
        own_connections_only: bool,
    ) -> std::io::Result<Self> {
        let mut listener = None;
        for port in GUARD_PORTS {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                Ok(l) => {
                    listener = Some(l);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {}
                Err(e) => return Err(e),
            }
        }
        let listener = listener.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "every capture proxy port is in use: too many captures are running at once",
            )
        })?;
        Ok(Self::serving(
            listener,
            uid,
            tables,
            rules,
            own_connections_only,
            None,
        ))
    }

    fn serving(
        listener: TcpListener,
        uid: u32,
        tables: Tables,
        rules: Rules,
        own_connections_only: bool,
        lease: Option<Lease>,
    ) -> Self {
        let port = listener.local_addr().map_or(0, |a| a.port());
        // The connections live in this task's set: when the guard ends and the task is aborted, they are aborted with it
        // (a tunnel outliving the capture would hold the browser's page open and a descriptor of hostd's).
        let task = tokio::spawn(async move {
            let mut conns = tokio::task::JoinSet::new();
            loop {
                let conn = tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((conn, _)) => conn,
                        Err(_) => return,
                    },
                    Some(_) = conns.join_next(), if !conns.is_empty() => continue,
                };
                if conns.len() >= MAX_CONNECTIONS {
                    continue; // dropped: closed at once
                }
                let (tables, rules) = (tables.clone(), rules.clone());
                conns.spawn(async move {
                    let _ = serve(conn, uid, tables, rules, own_connections_only).await;
                });
            }
        });
        Self {
            port,
            task,
            _lease: lease,
        }
    }

    /// What the browser is started with (`proxy.server`).
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

/// One proxied connection. HTTPS and WebSockets arrive as `CONNECT host:port` and are tunnelled; plain HTTP arrives in
/// absolute form and is sent on as one request per connection (`Connection: close`), so each request, and each hop of
/// a redirect, is decided on its own.
async fn serve(
    mut c: TcpStream,
    uid: u32,
    tables: Tables,
    rules: Rules,
    own_connections_only: bool,
) -> std::io::Result<()> {
    // Whose connection it is, before a byte of it is read: another user's connection to this port gets the refusal and no
    // wait on its request (a silent one would otherwise hold a slot for the whole head timeout).
    if own_connections_only {
        let (peer, local) = (c.peer_addr()?, c.local_addr()?);
        if client_uid(&tables(), peer, local) != Some(uid) {
            refuse(
                &mut c,
                "403 Forbidden",
                "this proxy serves the crewmate whose capture started it, and the connection is not that crewmate's",
            )
            .await?;
            // Read what the client already sent, so closing does not reset the connection under the answer.
            let mut sink = [0u8; 4096];
            let _ = tokio::time::timeout(Duration::from_millis(500), c.read(&mut sink)).await;
            return Ok(());
        }
    }
    let mut buf = Vec::with_capacity(4096);
    let read_head = async {
        loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok(Some(i + 4));
            }
            if buf.len() > MAX_HEAD {
                return Ok(None);
            }
            let mut chunk = [0u8; 4096];
            let n = c.read(&mut chunk).await?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    };
    let end = match tokio::time::timeout(HEAD_TIMEOUT, read_head).await {
        Ok(Ok(Some(end))) => end,
        Ok(Ok(None)) => {
            return refuse(&mut c, "400 Bad Request", "request head too large").await;
        }
        Ok(Err(e)) => return Err(e),
        Err(_) => {
            return refuse(&mut c, "408 Request Timeout", "no request head in time").await;
        }
    };
    let egress = rules();
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split(' ');
    let (method, target) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let version = parts.next().unwrap_or("HTTP/1.1");

    let tunnel = method.eq_ignore_ascii_case("CONNECT");
    let (host, port) = if tunnel {
        split_host_port(target, 443)
    } else {
        authority(target)
    }
    .unwrap_or_default();
    if host.is_empty() {
        return refuse(
            &mut c,
            "400 Bad Request",
            "this proxy takes CONNECT and absolute http:// requests",
        )
        .await;
    }
    let addr = match decide(&host, port, uid, &tables, &egress).await {
        Ok(a) => a,
        Err(why) => return refuse(&mut c, "403 Forbidden", &why).await,
    };
    let mut up = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
        Ok(Ok(s)) => s,
        _ => {
            return refuse(
                &mut c,
                "502 Bad Gateway",
                &format!("cannot connect to {host}:{port}"),
            )
            .await;
        }
    };
    if tunnel {
        c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
    } else {
        // Origin form, no hop-by-hop headers, one request per connection.
        let path = target
            .split_once("://")
            .and_then(|(_, r)| r.find(['/', '?']).map(|i| &r[i..]))
            .map(|p| {
                if p.starts_with('/') {
                    p.to_string()
                } else {
                    format!("/{p}")
                }
            })
            .unwrap_or_else(|| "/".into());
        let mut out = format!("{method} {path} {version}\r\n");
        for l in lines.filter(|l| !l.is_empty()) {
            let name = l.split(':').next().unwrap_or_default().to_ascii_lowercase();
            if !matches!(
                name.as_str(),
                "proxy-connection" | "proxy-authorization" | "connection" | "keep-alive"
            ) {
                out.push_str(l);
                out.push_str("\r\n");
            }
        }
        out.push_str("Connection: close\r\n\r\n");
        up.write_all(out.as_bytes()).await?;
    }
    // What came after the head belongs to the upstream (a request body, a tunnel's first bytes).
    up.write_all(&buf[end..]).await?;
    // A tunnel does not outlive the capture that opened it, nor the rules it was judged by.
    let _ = tokio::time::timeout(TUNNEL_MAX, tokio::io::copy_bidirectional(&mut c, &mut up)).await;
    Ok(())
}

async fn refuse(c: &mut TcpStream, status: &str, why: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}",
        why.len()
    );
    c.write_all(resp.as_bytes()).await?;
    c.shutdown().await
}

#[cfg(test)]
pub(crate) mod tests;
