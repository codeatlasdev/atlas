//! The address plan: which pair of addresses each crewmate gets.

use super::*;

/// A block of addresses the crewmates' `/30`s are cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefix {
    pub(super) base: u32,
    pub(super) len: u8,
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

pub(super) fn mask(len: u8) -> u32 {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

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
}
