//! hostd's end of a crewmate's network namespace (#968): the address hostd listens on **for that crewmate**.
//!
//! A crewmate in its own namespace cannot reach hostd's `127.0.0.1` (that is its own, empty loopback). Its veth has a
//! host end with an address (the *gateway*), and the crewmate's chain lets exactly two things through to it: the hook port
//! and the capture proxy's ports (`spawn::netns::netns_ruleset`). hostd therefore listens on `<gateway>:HOOK_PORT` with the
//! same hook server as on loopback, and a capture's proxy on `<gateway>:<GUARD_PORT>`.
//!
//! The address may not exist yet when hostd binds (the veth is made when the crewmate's first process starts, by the
//! provisioning service), so the sockets are bound with `IP_FREEBIND`, which lets a socket take an address the host does not
//! hold yet and receive on it once it does.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};

use parking_lot::Mutex;
use tokio::net::{TcpListener, TcpSocket};

use crate::crew::spawn::layout::HOOK_PORT;

/// A listener on `addr:port` that exists before the address does (Linux `IP_FREEBIND`).
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn freebind(addr: Ipv4Addr, port: u16) -> io::Result<TcpListener> {
    let sock = TcpSocket::new_v4()?;
    sock.set_reuseaddr(true)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let on: libc::c_int = 1;
        // SAFETY: setsockopt on a socket we own with a pointer to a live c_int of the size we pass.
        let rc = unsafe {
            libc::setsockopt(
                sock.as_raw_fd(),
                libc::SOL_IP,
                libc::IP_FREEBIND,
                (&raw const on).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    sock.bind(SocketAddr::from((addr, port)))?;
    sock.listen(1024)
}

/// The gateway of every crewmate that runs in a namespace, and the hook listener on each.
#[derive(Default)]
pub(crate) struct Gateways {
    /// Crewmate user → its gateway address.
    addrs: Mutex<HashMap<String, Ipv4Addr>>,
    /// Gateway → the task that accepts on it.
    bound: Mutex<HashMap<Ipv4Addr, tokio::task::JoinHandle<()>>>,
}

impl Gateways {
    /// The gateway of `user`, when it runs in a namespace.
    pub(crate) fn addr(&self, user: &str) -> Option<Ipv4Addr> {
        self.addrs.lock().get(user).copied()
    }

    /// Remember `user`'s gateway and listen on it for hooks. Idempotent; a failure to bind is returned (that crewmate cannot
    /// report, the others are not affected).
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn ensure(&self, user: &str, gateway: Ipv4Addr) -> io::Result<()> {
        self.addrs.lock().insert(user.to_string(), gateway);
        let mut bound = self.bound.lock();
        if bound.get(&gateway).is_some_and(|t| !t.is_finished()) {
            return Ok(());
        }
        let listener = freebind(gateway, HOOK_PORT)?;
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                crate::agents::hook_server::accept_extra(stream);
            }
        });
        bound.insert(gateway, task);
        Ok(())
    }

    /// Listen for every crewmate that runs in a namespace, as hostd starts: an agent that outlived the restart (or a capture)
    /// reports to a hostd that is listening again, not only after its crewmate's next task. A crewmate the provisioning
    /// service does not place in a namespace (or an older service that does not know the question) is skipped.
    #[cfg(all(unix, not(test)))]
    pub(crate) fn restore(&self, store: &crate::crew::store::CrewStore) {
        let Some(setup) = store.isolation() else {
            return;
        };
        let prov = crate::crew::spawn::provision::ProvClient::at(&setup.provision_socket);
        for c in store.list_crewmates() {
            let Some(iso) = store.isolated(&c.id) else {
                continue;
            };
            if let Ok(info) = prov.net_info(&iso.user)
                && let (true, Some(gateway)) = (info.enabled, info.gateway)
                && let Err(e) = self.ensure(&iso.user, gateway)
            {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: cannot listen for {} on {gateway}: {e}",
                    iso.user
                );
            }
        }
    }

    /// `user` is gone: stop listening for it.
    pub(crate) fn forget(&self, user: &str) {
        if let Some(addr) = self.addrs.lock().remove(user)
            && let Some(t) = self.bound.lock().remove(&addr)
        {
            t.abort();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    // A socket bound to an address the host does not hold yet takes it when it appears; here the loopback range stands in
    // for a veth address (every 127.x.y.z is local, so one that is not the usual 127.0.0.1 shows the bind is by address).
    #[tokio::test]
    async fn a_listener_binds_an_address_and_accepts_on_it_alone() {
        let l = freebind(Ipv4Addr::new(127, 77, 0, 1), 0).unwrap();
        let port = l.local_addr().unwrap().port();
        let accept = tokio::spawn(async move { l.accept().await.map(|_| ()) });
        // Not on the usual loopback address.
        assert!(
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_err()
        );
        tokio::net::TcpStream::connect(("127.77.0.1", port))
            .await
            .unwrap();
        accept.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_crewmates_gateway_is_remembered_listened_on_once_and_forgotten() {
        let g = Gateways::default();
        assert_eq!(g.addr("atlas-cm-aaaaaaaaaaaa"), None);
        // The hook port is fixed, so the address is a loopback-range one a test can own.
        let a = Ipv4Addr::new(127, 78, 0, 1);
        if freebind(a, HOOK_PORT).is_err() {
            return; // the port is taken on this machine (a real hostd): nothing to prove here
        }
        g.ensure("atlas-cm-aaaaaaaaaaaa", a).unwrap();
        g.ensure("atlas-cm-aaaaaaaaaaaa", a).unwrap();
        assert_eq!(g.addr("atlas-cm-aaaaaaaaaaaa"), Some(a));
        g.forget("atlas-cm-aaaaaaaaaaaa");
        assert_eq!(g.addr("atlas-cm-aaaaaaaaaaaa"), None);
    }
}
