// ---- the DNS forwarder ------------------------------------------------------------------------

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

/// Queries in flight at once per forwarder: the crewmate that asks is not trusted, and each query takes a thread of a
/// root service.
const MAX_INFLIGHT: usize = 32;
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(500);

/// How a query reaches the real resolver. The production one sends from a socket **inside the crewmate's namespace**, so
/// the query is the crewmate's packet and its chain judges it; a test sends from here.
pub trait Upstream: Send + Sync + 'static {
    /// Send one UDP query to each server in turn until one answers.
    fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>>;
    /// A TCP connection to the first server that accepts one.
    fn tcp(&self) -> io::Result<TcpStream>;
}

/// What answers on the addresses a crewmate's `resolv.conf` names. Stops when dropped.
pub struct DnsForwarder {
    stop: Arc<AtomicBool>,
}

impl Drop for DnsForwarder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl DnsForwarder {
    /// Serve on `udp` and `tcp` (already bound, in whatever namespace the caller put them in).
    pub fn serve(
        udp: Vec<UdpSocket>,
        tcp: Vec<TcpListener>,
        upstream: Arc<dyn Upstream>,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let inflight = Arc::new(AtomicUsize::new(0));
        for sock in udp {
            sock.set_read_timeout(Some(POLL))?;
            let (stop, up, inflight) = (stop.clone(), upstream.clone(), inflight.clone());
            std::thread::Builder::new()
                .name("crew-dns-udp".into())
                .spawn(move || {
                    let mut buf = [0u8; 4096];
                    while !stop.load(Ordering::SeqCst) {
                        let Ok((n, from)) = sock.recv_from(&mut buf) else {
                            continue;
                        };
                        if inflight.fetch_add(1, Ordering::SeqCst) >= MAX_INFLIGHT {
                            inflight.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        }
                        let (q, up, inflight) = (buf[..n].to_vec(), up.clone(), inflight.clone());
                        let Ok(reply_sock) = sock.try_clone() else {
                            inflight.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        };
                        std::thread::spawn(move || {
                            if let Ok(answer) = up.udp(&q) {
                                let _ = reply_sock.send_to(&answer, from);
                            }
                            inflight.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                })?;
        }
        for listener in tcp {
            listener.set_nonblocking(true)?;
            let (stop, up, inflight) = (stop.clone(), upstream.clone(), inflight.clone());
            std::thread::Builder::new()
                .name("crew-dns-tcp".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let Ok((conn, _)) = listener.accept() else {
                            std::thread::sleep(Duration::from_millis(100));
                            continue;
                        };
                        if inflight.fetch_add(1, Ordering::SeqCst) >= MAX_INFLIGHT {
                            inflight.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        }
                        let (up, inflight) = (up.clone(), inflight.clone());
                        std::thread::spawn(move || {
                            let _ = pipe(conn, &*up);
                            inflight.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                })?;
        }
        Ok(Self { stop })
    }
}

/// Copy both ways between a client and the upstream until either ends or an idle window passes.
fn pipe(client: TcpStream, up: &dyn Upstream) -> io::Result<()> {
    client.set_nonblocking(false)?;
    let server = up.tcp()?;
    for s in [&client, &server] {
        s.set_read_timeout(Some(QUERY_TIMEOUT))?;
        s.set_write_timeout(Some(QUERY_TIMEOUT))?;
    }
    let (mut c2, mut s2) = (client.try_clone()?, server.try_clone()?);
    let t = std::thread::spawn(move || {
        let _ = io::copy(&mut c2, &mut s2);
        let _ = s2.shutdown(std::net::Shutdown::Write);
    });
    let (mut c, mut s) = (client, server);
    let _ = io::copy(&mut s, &mut c);
    let _ = c.flush();
    let _ = t.join();
    Ok(())
}

/// An [`Upstream`] over plain sockets of this process (tests, and a server with no namespaces).
pub struct Direct {
    pub servers: Arc<Mutex<Vec<Ipv4Addr>>>,
    pub port: u16,
}

impl Upstream for Direct {
    fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        exchange(&self.servers.lock().clone(), self.port, query, || {
            UdpSocket::bind("0.0.0.0:0")
        })
    }
    fn tcp(&self) -> io::Result<TcpStream> {
        let servers = self.servers.lock().clone();
        first_tcp(&servers, self.port)
    }
}

/// One query to each of `servers` in turn from a socket `make` opens, until one answers.
pub fn exchange(
    servers: &[Ipv4Addr],
    port: u16,
    query: &[u8],
    make: impl Fn() -> io::Result<UdpSocket>,
) -> io::Result<Vec<u8>> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no upstream resolver");
    for s in servers {
        let sock = make()?;
        sock.set_read_timeout(Some(QUERY_TIMEOUT))?;
        sock.connect(SocketAddr::from((*s, port)))?;
        if let Err(e) = sock.send(query) {
            last = e;
            continue;
        }
        let mut buf = vec![0u8; 4096];
        match sock.recv(&mut buf) {
            Ok(n) => {
                buf.truncate(n);
                return Ok(buf);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

pub fn first_tcp(servers: &[Ipv4Addr], port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no upstream resolver");
    for s in servers {
        match TcpStream::connect_timeout(&SocketAddr::from((*s, port)), QUERY_TIMEOUT) {
            Ok(c) => return Ok(c),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[allow(dead_code)]
fn _assert_read(_: &mut dyn Read) {}

#[cfg(target_os = "linux")]
impl DnsForwarder {
    /// Listen on `listen` (port 53, UDP and TCP) **inside** the namespace `fd`, and forward from sockets that are inside it
    /// too, bound to the crewmate's own address `peer`: what leaves is the crewmate's traffic, so its chain decides.
    pub fn start_in(
        fd: std::sync::Arc<std::os::fd::OwnedFd>,
        peer: Ipv4Addr,
        listen: &[Ipv4Addr],
        upstream: std::sync::Arc<parking_lot::Mutex<Vec<Ipv4Addr>>>,
    ) -> io::Result<Self> {
        use std::net::{TcpListener, UdpSocket};
        let (udp, tcp) = sys::in_namespace(&*fd, || {
            let mut udp = vec![];
            let mut tcp = vec![];
            for a in listen {
                udp.push(UdpSocket::bind((*a, 53))?);
                tcp.push(TcpListener::bind((*a, 53))?);
            }
            Ok((udp, tcp))
        })?;
        struct InNs {
            fd: std::sync::Arc<std::os::fd::OwnedFd>,
            peer: Ipv4Addr,
            servers: std::sync::Arc<parking_lot::Mutex<Vec<Ipv4Addr>>>,
        }
        impl Upstream for InNs {
            fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
                let servers = self.servers.lock().clone();
                sys::in_namespace(&*self.fd, || {
                    exchange(&servers, 53, query, || UdpSocket::bind((self.peer, 0)))
                })
            }
            fn tcp(&self) -> io::Result<std::net::TcpStream> {
                let servers = self.servers.lock().clone();
                sys::in_namespace(&*self.fd, || dns::first_tcp(&servers, 53))
            }
        }
        Self::serve(
            udp,
            tcp,
            std::sync::Arc::new(InNs {
                fd,
                peer,
                servers: upstream,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

    #[test]
    fn the_forwarder_answers_over_udp_and_tcp_through_its_upstream() {
        use std::net::{TcpListener, UdpSocket};
        use std::sync::Arc;
        // A resolver of its own that echoes the query back upper-cased, over both transports.
        let up_udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = up_udp.local_addr().unwrap().port();
        let up_tcp = TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            while let Ok((n, from)) = up_udp.recv_from(&mut buf) {
                let _ = up_udp.send_to(&buf[..n].to_ascii_uppercase(), from);
            }
        });
        std::thread::spawn(move || {
            while let Ok((mut c, _)) = up_tcp.accept() {
                use std::io::{Read, Write};
                let mut b = [0u8; 64];
                if let Ok(n) = c.read(&mut b) {
                    let _ = c.write_all(&b[..n].to_ascii_uppercase());
                }
            }
        });
        let servers = Arc::new(parking_lot::Mutex::new(vec![Ipv4Addr::LOCALHOST]));
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let (uaddr, taddr) = (udp.local_addr().unwrap(), tcp.local_addr().unwrap());
        let _fw =
            DnsForwarder::serve(vec![udp], vec![tcp], Arc::new(Direct { servers, port })).unwrap();

        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        c.send_to(b"who is example.com", uaddr).unwrap();
        let mut buf = [0u8; 64];
        let n = c.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"WHO IS EXAMPLE.COM");

        use std::io::{Read, Write};
        let mut t = std::net::TcpStream::connect(taddr).unwrap();
        t.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        t.write_all(b"tcp query").unwrap();
        let mut out = vec![0u8; 9];
        t.read_exact(&mut out).unwrap();
        assert_eq!(out, b"TCP QUERY");
    }

    #[test]
    fn a_dead_upstream_gives_no_answer_instead_of_hanging_the_forwarder() {
        use std::net::UdpSocket;
        let servers = std::sync::Arc::new(parking_lot::Mutex::new(vec![]));
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let _fw = DnsForwarder::serve(
            vec![udp],
            vec![],
            std::sync::Arc::new(Direct { servers, port: 53 }),
        )
        .unwrap();
        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_millis(600)))
            .unwrap();
        c.send_to(b"x", addr).unwrap();
        assert!(c.recv(&mut [0u8; 8]).is_err());
    }
}
