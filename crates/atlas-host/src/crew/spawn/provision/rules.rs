//! The nftables text of what each crewmate may reach.

use super::*;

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    // ---- per-crewmate egress (#693) ---------------------------------------------------------------

    use super::egress::tests::FakeResolver;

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
}
