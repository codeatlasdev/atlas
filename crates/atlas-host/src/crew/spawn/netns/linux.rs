use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;

use parking_lot::Mutex;

use std::path::Path;

use super::{DnsForwarder, NetAddr, PEER_IF, Resolvers, run_tool, slug_of, sys};

/// What `ip` runs, in order, to connect a namespace: `host` in the host's namespace, `inner` inside the crewmate's.
/// `own_pid` is the process whose namespace the host end of the veth moves to.
pub fn build_veth_commands(addr: &NetAddr, own_pid: u32) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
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
    pub(super) fd: Arc<OwnedFd>,
    forwarder: Option<DnsForwarder>,
    listening: Vec<std::net::Ipv4Addr>,
}

/// The namespaces this process holds, by crewmate user.
#[derive(Default)]
pub struct Namespaces {
    held: Mutex<HashMap<String, Held>>,
    /// Where lookups go; shared with every forwarder, so a change of resolver is seen by the next query.
    pub(super) upstream: Arc<Mutex<Vec<std::net::Ipv4Addr>>>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::spawn::netns::NetState;
    use crate::crew::spawn::netns::test_users::user;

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
