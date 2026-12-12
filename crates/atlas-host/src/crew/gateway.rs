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
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::net::{TcpListener, TcpSocket};

use crate::crew::audit::Audit;
use crate::crew::spawn::layout::HOOK_PORT;

/// How long a hostd that found its hook port taken keeps trying for it. The old hostd of a live upgrade holds the port until it
/// exits: after it has ended its headless turns (`handoff::TURNS_END_MAX`), told the successor (`handoff::HOLD_MAX` at the most)
/// and let go 300 ms after its reply.
pub(crate) const REBIND_FOR: Duration = Duration::from_secs(30);
/// How often [`retry_in_use`] tries again.
const REBIND_EVERY: Duration = Duration::from_millis(100);

/// `bind()` until it does not fail with "address in use", for at most `within`: a port the old hostd of a live upgrade still
/// holds is free a moment later. Any other error, and the last one when the time is up, is the result.
pub(crate) async fn retry_in_use<T>(
    within: Duration,
    mut bind: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    let start = tokio::time::Instant::now();
    loop {
        match bind() {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && start.elapsed() < within => {
                tokio::time::sleep(REBIND_EVERY).await;
            }
            r => return r,
        }
    }
}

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
    /// report, the others are not affected). An address and port still held (by the old hostd of a live upgrade) is waited for in
    /// the background for [`REBIND_FOR`]: the listener serves from the moment it is free, and a port that stays taken is
    /// logged and audited (`hook_port_unavailable`).
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn ensure(
        &self,
        user: &str,
        gateway: Ipv4Addr,
        audit: &Arc<Audit>,
    ) -> io::Result<()> {
        self.ensure_on(user, gateway, HOOK_PORT, REBIND_FOR, audit)
    }

    fn ensure_on(
        &self,
        user: &str,
        gateway: Ipv4Addr,
        port: u16,
        within: Duration,
        audit: &Arc<Audit>,
    ) -> io::Result<()> {
        self.addrs.lock().insert(user.to_string(), gateway);
        let mut bound = self.bound.lock();
        if bound.get(&gateway).is_some_and(|t| !t.is_finished()) {
            return Ok(());
        }
        let first = match freebind(gateway, port) {
            Err(e) if e.kind() != io::ErrorKind::AddrInUse => return Err(e),
            r => r,
        };
        let audit = audit.clone();
        let task = tokio::spawn(async move {
            let listener = match first {
                Ok(l) => l,
                Err(_) => match retry_in_use(within, || freebind(gateway, port)).await {
                    Ok(l) => l,
                    Err(e) => {
                        // i18n-ignore: log
                        eprintln!(
                            "atlas crew: gateway {gateway}:{port} stays taken ({e}): the crewmate behind it cannot report"
                        );
                        audit.record(
                            None,
                            "hook_port_unavailable",
                            serde_json::json!({
                                "listener": gateway.to_string(), "port": port, "error": e.to_string(),
                            }),
                        );
                        return;
                    }
                },
            };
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
    pub(crate) fn restore(&self, store: &crate::crew::store::CrewStore, audit: &Arc<Audit>) {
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
                && let Err(e) = self.ensure(&iso.user, gateway, audit)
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    // A socket bound to an address the host does not hold yet takes it when it appears; here the loopback range stands in
    // for a veth address (every 127.x.y.z is local, so one that is not the usual 127.0.0.1 shows the bind is by address).
    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_crewmates_gateway_is_remembered_listened_on_once_and_forgotten() {
        let g = Gateways::default();
        let audit = Arc::new(Audit::new(tempfile::tempdir().unwrap().path()));
        assert_eq!(g.addr("atlas-cm-aaaaaaaaaaaa"), None);
        // The hook port is fixed, so the address is a loopback-range one a test can own.
        let a = Ipv4Addr::new(127, 78, 0, 1);
        if freebind(a, HOOK_PORT).is_err() {
            return; // the port is taken on this machine (a real hostd): nothing to prove here
        }
        g.ensure("atlas-cm-aaaaaaaaaaaa", a, &audit).unwrap();
        g.ensure("atlas-cm-aaaaaaaaaaaa", a, &audit).unwrap();
        assert_eq!(g.addr("atlas-cm-aaaaaaaaaaaa"), Some(a));
        g.forget("atlas-cm-aaaaaaaaaaaa");
        assert_eq!(g.addr("atlas-cm-aaaaaaaaaaaa"), None);
    }

    // #1143. The old hostd of a live upgrade holds a gateway's hook port until it exits; the successor's bind used to fail once
    // and never again, so the crewmate behind the gateway could not report until the next restart.
    #[tokio::test]
    async fn a_port_that_is_held_is_bound_once_it_is_free_and_a_bound_one_at_once() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        let r = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        let started = tokio::time::Instant::now();
        let l = retry_in_use(Duration::from_secs(10), || {
            freebind(Ipv4Addr::LOCALHOST, port)
        })
        .await
        .unwrap();
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "bound while held"
        );
        assert_eq!(l.local_addr().unwrap().port(), port);
        r.join().unwrap();
        // Another error is not waited for, and a port that stays taken is the last error after the time given.
        let started = tokio::time::Instant::now();
        let e = retry_in_use(Duration::from_millis(300), || {
            freebind(Ipv4Addr::LOCALHOST, port)
        })
        .await
        .map(|_| ())
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AddrInUse);
        assert!(started.elapsed() >= Duration::from_millis(300));
        let e = retry_in_use(Duration::from_secs(10), || {
            Err::<(), _>(io::Error::from(io::ErrorKind::PermissionDenied))
        })
        .await
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }

    #[tokio::test]
    async fn a_gateway_the_old_hostd_holds_is_listened_on_when_it_lets_go() {
        let tmp = tempfile::tempdir().unwrap();
        let audit = Arc::new(Audit::new(tmp.path()));
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        let g = Gateways::default();
        // Not an error: the crewmate's task starts, and the listener serves from the moment the port is free.
        g.ensure_on(
            "atlas-cm-aaaaaaaaaaaa",
            Ipv4Addr::LOCALHOST,
            port,
            Duration::from_secs(30),
            &audit,
        )
        .unwrap();
        drop(held);
        let mut up = false;
        for _ in 0..200 {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                up = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(up, "nothing listens on the gateway once the port is free");
        g.forget("atlas-cm-aaaaaaaaaaaa");
    }
}
