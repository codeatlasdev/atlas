//! What one crewmate may reach on the network (#693): the owner's `egress` section of the policy, as the provisioning
//! service takes it, and the addresses the host names in it stand for right now.
//!
//! Plain data and std only (the policy file's validation and the root service share [`Spec::check`], and the CLI builds
//! on every platform); the nftables text and the files are `provision`'s.
//!
//! nftables matches addresses, not names, so a denied host is a set of the addresses its name resolves to when the rules
//! are written. [`resolve`] does that, and hostd asks again every few minutes (`crew::egress`): the rule is *refreshed*,
//! never exact. A host behind a CDN (many, changing addresses shared with other sites) is denied by the addresses seen
//! last, which is why an address or a CIDR is accepted as well as a name.

use std::collections::BTreeMap;
use std::io;
use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Most entries of `deny_hosts`, and of `allow_ports`: the policy file is read for every task.
pub const MAX_HOSTS: usize = 64;
pub const MAX_PORTS: usize = 32;
/// Most addresses kept for one name: a name with more is cut here (sorted, so the same ones every time).
pub const MAX_ADDRS_PER_HOST: usize = 64;
/// How long a lookup may take before the name counts as not resolved this time.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

/// What the owner's policy says one crewmate may reach, besides what every crewmate may (TCP 80 and 443 to public
/// addresses, DNS, hostd): [`crate::crew::policy`] holds it as `egress`, `crew::egress` turns it into this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spec {
    /// Whether TCP 22 is open (git over ssh, `ssh host`). Denied, a connection to it is refused at once.
    pub ssh: bool,
    /// Hosts that are out of reach: a name (resolved here), an address or a CIDR.
    #[serde(default)]
    pub deny_hosts: Vec<String>,
    /// TCP ports open to public addresses on top of 80 and 443 (and 22 when `ssh`).
    #[serde(default)]
    pub allow_ports: Vec<u16>,
}

impl Default for Spec {
    /// What every crewmate had before there was a policy.
    fn default() -> Self {
        Self {
            ssh: true,
            deny_hosts: vec![],
            allow_ports: vec![],
        }
    }
}

/// One entry of `deny_hosts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Ip(IpAddr),
    /// An address and the length of its prefix, `203.0.113.0/24`.
    Cidr(IpAddr, u8),
    /// A lower-case DNS name without a trailing dot.
    Name(String),
}

impl Target {
    /// Read one entry: `prod.example.com`, `203.0.113.7`, `2001:db8::/32`. Anything else is refused with why, so a
    /// typo (`https://prod`, `prod:5432`, `*.example.com`) is an error the owner reads, not a rule that matches nothing.
    pub fn parse(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() {
            return Err("an empty host".into());
        }
        if let Some((addr, bits)) = t.split_once('/') {
            let ip: IpAddr = addr
                .parse()
                .map_err(|_| format!("{t:?} is not an address range (a.b.c.d/n or x::/n)"))?;
            let bits: u8 = bits
                .parse()
                .map_err(|_| format!("{t:?} has no prefix length"))?;
            let max = if ip.is_ipv4() { 32 } else { 128 };
            if bits > max {
                return Err(format!(
                    "{t:?}: a prefix of {bits} bits is longer than {max}"
                ));
            }
            return Self::Cidr(ip, bits).checked(t);
        }
        if let Ok(ip) = t.parse::<IpAddr>() {
            return Self::Ip(ip).checked(t);
        }
        let name = t.trim_end_matches('.').to_ascii_lowercase();
        if name.len() > 253 || name.is_empty() {
            return Err(format!("{t:?} is not a host name"));
        }
        let label_ok = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        if !name.split('.').all(label_ok) {
            return Err(format!(
                "{t:?} is not a host name, an address or an address range (no scheme, port or wildcard: write prod.example.com, not https://prod.example.com:443)"
            ));
        }
        Ok(Self::Name(name))
    }

    /// An address or range that cannot be denied: the machine's own (the crewmate reaches hostd there) or one that is
    /// no destination.
    fn checked(self, text: &str) -> Result<Self, String> {
        let ip = match &self {
            Self::Ip(ip) | Self::Cidr(ip, _) => *ip,
            Self::Name(_) => return Ok(self),
        };
        if undeniable(ip) {
            return Err(format!(
                "{text:?} is this machine's own address: crewmates reach hostd there, and every other loopback port is already closed to them"
            ));
        }
        Ok(self)
    }
}

/// Loopback and "this host": a rule for them would cut a crewmate off from hostd, and they are closed already.
fn undeniable(ip: IpAddr) -> bool {
    let ip = unmap(ip);
    ip.is_loopback() || ip.is_unspecified()
}

/// `::ffff:a.b.c.d` is `a.b.c.d`.
fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

impl Spec {
    /// The checks every `Spec` passes, in the policy file and again in the service that applies it (it runs as root
    /// and trusts nothing it is sent).
    pub fn check(&self) -> Result<(), String> {
        if self.deny_hosts.len() > MAX_HOSTS {
            return Err(format!("deny_hosts holds at most {MAX_HOSTS} entries"));
        }
        for h in &self.deny_hosts {
            Target::parse(h).map_err(|e| format!("deny_hosts: {e}"))?;
        }
        if self.allow_ports.len() > MAX_PORTS {
            return Err(format!("allow_ports holds at most {MAX_PORTS} ports"));
        }
        for p in &self.allow_ports {
            if *p == 0 {
                return Err("allow_ports: port 0 is not a port".into());
            }
        }
        if !self.ssh && self.allow_ports.contains(&22) {
            return Err(
                "allow_ports names 22 while ssh is denied: drop the port, or allow ssh".into(),
            );
        }
        Ok(())
    }
}

/// What a [`Spec`] came to once the names were resolved: the set the rules were written from, and what hostd records
/// in the audit (`egress_applied`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Applied {
    pub ssh: bool,
    /// Each entry of `deny_hosts` as the owner wrote it (a name lower-cased) with the addresses it stands for: a
    /// name's, or the address or range itself.
    pub hosts: BTreeMap<String, Vec<String>>,
    /// TCP ports open to public addresses, sorted: 80 and 443, the owner's, and 22 with ssh.
    pub ports: Vec<u16>,
    /// Names the lookup failed for this time. Their previous addresses (if any) stay in `hosts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<String>,
}

impl Applied {
    /// Every denied address and range, one list.
    pub fn deny(&self) -> Vec<String> {
        self.hosts.values().flatten().cloned().collect()
    }
}

/// Turns a name into addresses. The real one asks the system; a test gives names addresses and takes them away.
pub trait Resolver: Send + Sync {
    fn lookup(&self, name: &str) -> io::Result<Vec<IpAddr>>;
}

/// The system's resolver (`getaddrinfo`), given [`LOOKUP_TIMEOUT`]: a resolver that hangs holds one connection of the
/// service, not the others.
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn lookup(&self, name: &str) -> io::Result<Vec<IpAddr>> {
        use std::net::ToSocketAddrs;
        let (tx, rx) = std::sync::mpsc::channel();
        let name = name.to_string();
        std::thread::spawn(move || {
            let r = (name.as_str(), 0u16)
                .to_socket_addrs()
                .map(|it| it.map(|a| a.ip()).collect::<Vec<_>>());
            let _ = tx.send(r);
        });
        rx.recv_timeout(LOOKUP_TIMEOUT)
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the lookup took too long"))?
    }
}

/// The base of every crewmate's open ports (public addresses only: the private ranges are dropped first).
pub const BASE_PORTS: [u16; 2] = [80, 443];

/// Resolve `spec`. A name whose lookup fails, or answers with nothing, keeps what it had in `previous`: a resolver
/// that is down for a minute must not lift a rule. `Spec::check` has passed (a bad entry is skipped here, not applied).
pub fn resolve(spec: &Spec, resolver: &dyn Resolver, previous: Option<&Applied>) -> Applied {
    let mut hosts = BTreeMap::new();
    let mut unresolved = vec![];
    for entry in &spec.deny_hosts {
        let Ok(target) = Target::parse(entry) else {
            continue;
        };
        let (key, addrs) = match target {
            Target::Ip(ip) => (entry.trim().to_string(), vec![unmap(ip).to_string()]),
            Target::Cidr(ip, bits) => (entry.trim().to_string(), vec![format!("{ip}/{bits}")]),
            Target::Name(name) => {
                let found = match resolver.lookup(&name) {
                    Ok(v) => {
                        let mut v: Vec<String> = v
                            .into_iter()
                            .map(unmap)
                            .filter(|ip| !undeniable(*ip))
                            .map(|ip| ip.to_string())
                            .collect();
                        v.sort();
                        v.dedup();
                        v.truncate(MAX_ADDRS_PER_HOST);
                        v
                    }
                    Err(_) => vec![],
                };
                let addrs = if found.is_empty() {
                    unresolved.push(name.clone());
                    previous
                        .and_then(|p| p.hosts.get(&name))
                        .cloned()
                        .unwrap_or_default()
                } else {
                    found
                };
                (name, addrs)
            }
        };
        hosts.insert(key, addrs);
    }
    let mut ports: Vec<u16> = BASE_PORTS.to_vec();
    ports.extend(&spec.allow_ports);
    if spec.ssh {
        ports.push(22);
    }
    ports.sort_unstable();
    ports.dedup();
    Applied {
        ssh: spec.ssh,
        hosts,
        ports,
        unresolved,
    }
}

/// The denied addresses of `applied` as nftables sets: every address and range once, none inside another (an
/// anonymous set with overlapping elements is an error in nftables, and one bad set would keep the whole table from
/// loading), IPv4 and IPv6 apart. Loopback and "this host" never appear.
pub fn deny_sets(applied: &Applied) -> (Vec<String>, Vec<String>) {
    let mut v4: Vec<(u32, u8)> = vec![];
    let mut v6: Vec<(u128, u8)> = vec![];
    for a in applied.deny() {
        let (addr, bits) = a.split_once('/').unwrap_or((&a, ""));
        let Ok(ip) = addr.parse::<IpAddr>() else {
            continue;
        };
        let ip = unmap(ip);
        if undeniable(ip) {
            continue;
        }
        match ip {
            IpAddr::V4(ip) => v4.push((u32::from(ip), bits.parse().unwrap_or(32).min(32))),
            IpAddr::V6(ip) => v6.push((u128::from(ip), bits.parse().unwrap_or(128).min(128))),
        }
    }
    (
        merge(v4.into_iter().map(|(a, b)| (u128::from(a), b + 96)), 128)
            .into_iter()
            .map(|(a, b)| format!("{}/{}", std::net::Ipv4Addr::from(a as u32), b - 96))
            .map(trim_host(32))
            .collect(),
        merge(v6.into_iter(), 128)
            .into_iter()
            .map(|(a, b)| format!("{}/{b}", std::net::Ipv6Addr::from(a)))
            .map(trim_host(128))
            .collect(),
    )
}

/// `a/32` is `a`.
fn trim_host(full: u8) -> impl Fn(String) -> String {
    move |s| match s.rsplit_once('/') {
        Some((a, n)) if n.parse::<u8>() == Ok(full) => a.to_string(),
        _ => s,
    }
}

/// Networks `(address, prefix)` of one family of `width` bits, masked to their prefix, sorted, with every network
/// that lies inside another removed.
fn merge(nets: impl Iterator<Item = (u128, u8)>, width: u8) -> Vec<(u128, u8)> {
    let mask = |bits: u8| -> u128 {
        if bits == 0 {
            0
        } else {
            u128::MAX << (width - bits)
        }
    };
    let mut v: Vec<(u128, u8)> = nets.map(|(a, b)| (a & mask(b), b)).collect();
    // Shortest prefix first among equal starts: the wide one comes before what it covers.
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<(u128, u8)> = vec![];
    for (a, b) in v {
        if out.iter().any(|(oa, ob)| *ob <= b && a & mask(*ob) == *oa) {
            continue;
        }
        out.push((a, b));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Names and the addresses they have, changed by the test between two applies.
    #[derive(Default)]
    pub(crate) struct FakeResolver(pub Mutex<HashMap<String, Vec<IpAddr>>>);

    impl FakeResolver {
        pub(crate) fn with(entries: &[(&str, &[&str])]) -> Self {
            let f = Self::default();
            for (n, a) in entries {
                f.set(n, a);
            }
            f
        }
        pub(crate) fn set(&self, name: &str, addrs: &[&str]) {
            self.0.lock().unwrap().insert(
                name.to_string(),
                addrs.iter().map(|a| a.parse().unwrap()).collect(),
            );
        }
        pub(crate) fn forget(&self, name: &str) {
            self.0.lock().unwrap().remove(name);
        }
    }

    impl Resolver for FakeResolver {
        fn lookup(&self, name: &str) -> io::Result<Vec<IpAddr>> {
            self.0
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .ok_or_else(|| io::Error::other("no such host"))
        }
    }

    fn spec(ssh: bool, hosts: &[&str], ports: &[u16]) -> Spec {
        Spec {
            ssh,
            deny_hosts: hosts.iter().map(|s| s.to_string()).collect(),
            allow_ports: ports.to_vec(),
        }
    }

    #[test]
    fn an_entry_is_a_name_an_address_or_a_range_and_nothing_a_rule_would_silently_miss() {
        assert_eq!(
            Target::parse(" Prod.Example.com. ").unwrap(),
            Target::Name("prod.example.com".into())
        );
        assert_eq!(
            Target::parse("203.0.113.7").unwrap(),
            Target::Ip("203.0.113.7".parse().unwrap())
        );
        assert_eq!(
            Target::parse("2001:db8::/32").unwrap(),
            Target::Cidr("2001:db8::".parse().unwrap(), 32)
        );
        for bad in [
            "",
            "https://prod.example.com",
            "prod.example.com:5432",
            "*.example.com",
            "-x.example.com",
            "a b",
            "203.0.113.0/33",
            "203.0.113.0/x",
            "not an ip/8",
        ] {
            assert!(Target::parse(bad).is_err(), "{bad:?} must be refused");
        }
        // What would cut the crewmate off from hostd cannot be denied.
        for own in [
            "127.0.0.1",
            "127.0.0.0/8",
            "::1",
            "0.0.0.0",
            "::ffff:127.0.0.1",
        ] {
            let e = Target::parse(own).unwrap_err();
            assert!(e.contains("own address"), "{own}: {e}");
        }
    }

    #[test]
    fn a_spec_is_checked_for_size_ports_and_a_port_22_that_ssh_denies() {
        assert!(
            spec(true, &["prod.example.com"], &[8080, 22])
                .check()
                .is_ok()
        );
        assert!(spec(false, &[], &[8080]).check().is_ok());
        let e = spec(false, &[], &[8080, 22]).check().unwrap_err();
        assert!(e.contains("22") && e.contains("ssh"), "{e}");
        assert!(spec(true, &[], &[0]).check().is_err());
        let many: Vec<String> = (0..=MAX_HOSTS)
            .map(|i| format!("h{i}.example.com"))
            .collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(
            spec(true, &refs, &[])
                .check()
                .unwrap_err()
                .contains("at most")
        );
        let ports: Vec<u16> = (1..=(MAX_PORTS as u16 + 1)).collect();
        assert!(
            spec(true, &[], &ports)
                .check()
                .unwrap_err()
                .contains("at most")
        );
    }

    #[test]
    fn names_resolve_to_their_addresses_and_a_literal_stands_for_itself() {
        let r = FakeResolver::with(&[(
            "prod.example.com",
            &[
                "203.0.113.9",
                "203.0.113.7",
                "2001:db8::7",
                "::ffff:198.51.100.4",
            ],
        )]);
        let a = resolve(
            &spec(
                false,
                &["Prod.Example.com", "192.0.2.1", "198.18.0.0/15"],
                &[8080],
            ),
            &r,
            None,
        );
        assert_eq!(
            a.hosts["prod.example.com"],
            ["198.51.100.4", "2001:db8::7", "203.0.113.7", "203.0.113.9"],
            "sorted, deduplicated, the mapped IPv4 address as IPv4"
        );
        assert_eq!(a.hosts["192.0.2.1"], ["192.0.2.1"]);
        assert_eq!(a.hosts["198.18.0.0/15"], ["198.18.0.0/15"]);
        assert!(a.unresolved.is_empty());
        assert!(!a.ssh);
        assert_eq!(a.ports, [80, 443, 8080], "22 only when ssh is allowed");
        let open = resolve(&spec(true, &[], &[8080, 443]), &r, None);
        assert_eq!(open.ports, [22, 80, 443, 8080]);
    }

    // A resolver that is down for a minute must not lift a rule: the addresses seen last stay.
    #[test]
    fn a_name_that_does_not_resolve_keeps_the_addresses_it_had() {
        let r = FakeResolver::with(&[("prod.example.com", &["203.0.113.7"])]);
        let s = spec(true, &["prod.example.com", "gone.example.com"], &[]);
        let first = resolve(&s, &r, None);
        assert_eq!(first.unresolved, ["gone.example.com"]);
        assert!(first.hosts["gone.example.com"].is_empty());
        r.forget("prod.example.com");
        let second = resolve(&s, &r, Some(&first));
        assert_eq!(second.hosts["prod.example.com"], ["203.0.113.7"]);
        assert_eq!(
            second.unresolved,
            ["prod.example.com", "gone.example.com"],
            "in the order the owner wrote them"
        );
        // It answers again, with new addresses: those replace the old ones.
        r.set("prod.example.com", &["203.0.113.8"]);
        let third = resolve(&s, &r, Some(&second));
        assert_eq!(third.hosts["prod.example.com"], ["203.0.113.8"]);
    }

    #[test]
    fn a_name_that_resolves_to_this_machine_denies_nothing_of_it() {
        let r = FakeResolver::with(&[("localhost", &["127.0.0.1", "::1"])]);
        let a = resolve(&spec(true, &["localhost"], &[]), &r, None);
        assert!(a.hosts["localhost"].is_empty(), "{a:?}");
        assert_eq!(a.unresolved, ["localhost"]);
    }

    // nftables refuses an anonymous set whose elements overlap, and one refused set keeps the whole table from loading.
    #[test]
    fn the_deny_sets_have_no_address_twice_and_none_inside_a_range() {
        let a = Applied {
            hosts: BTreeMap::from([
                (
                    "a.example.com".to_string(),
                    vec![
                        "203.0.113.5".into(),
                        "203.0.113.5".into(),
                        "2001:db8::1".into(),
                    ],
                ),
                ("203.0.113.0/24".to_string(), vec!["203.0.113.0/24".into()]),
                ("198.51.100.9".to_string(), vec!["198.51.100.9".into()]),
                ("2001:db8::/32".to_string(), vec!["2001:db8::/32".into()]),
                ("127.0.0.1x".to_string(), vec!["127.0.0.1".into()]),
            ]),
            ..Default::default()
        };
        let (v4, v6) = deny_sets(&a);
        assert_eq!(v4, ["198.51.100.9", "203.0.113.0/24"]);
        assert_eq!(v6, ["2001:db8::/32"]);
    }

    #[test]
    fn a_single_address_is_written_without_a_prefix_and_a_wider_range_wins() {
        let a = Applied {
            hosts: BTreeMap::from([(
                "x".to_string(),
                vec![
                    "10.1.2.3".into(),
                    "10.1.0.0/16".into(),
                    "10.0.0.0/8".into(),
                    "192.0.2.77".into(),
                ],
            )]),
            ..Default::default()
        };
        assert_eq!(deny_sets(&a).0, ["10.0.0.0/8", "192.0.2.77"]);
    }
}
