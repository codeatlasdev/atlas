//! Which resolvers a crewmate is answered from.

use super::*;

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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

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
}
