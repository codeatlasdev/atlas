//! Turning namespace mode on at install: the route check, forwarding and the self test.

use super::*;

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

// ---- namespaces (Linux) -----------------------------------------------------------------------

/// Run `argv` (looked up in the usual sbin directories) and fail with its stderr.
#[cfg(target_os = "linux")]
pub(super) fn run_tool(argv: &[&str]) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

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
}
