//! The nftables chains on the host side of each crewmate's veth.

use super::*;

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
    user.trim_start_matches(super::super::validate::USER_PREFIX)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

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
}
