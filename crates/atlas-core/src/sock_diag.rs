//! Who owns a TCP connection, asked of the kernel by its exact 4-tuple (Linux `NETLINK_SOCK_DIAG`).
//!
//! `/proc/net/tcp` is the whole network namespace's table: finding one connection in it costs as many rows as there are
//! sockets, and any user of the machine can make that table as large as the descriptor limit allows (the firewall filters
//! packets, not `bind`). `SOCK_DIAG_BY_FAMILY` without `NLM_F_DUMP` looks the socket up in the kernel's hash by its
//! addresses and ports and answers for that one socket, so the cost does not depend on how many others exist.
//!
//! The query is made in the network namespace of the calling thread: whoever needs another namespace joins it first
//! (`atlas_host::crew::spawn::netns::sys::in_namespace`). Linux only; everywhere else, and on a kernel without the
//! `tcp_diag` module, [`established_tcp4`] says [`io::ErrorKind::Unsupported`] and the caller keeps its own way.

use std::io;
use std::net::SocketAddrV4;
use std::time::Duration;

/// The account of an established TCP socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpOwner {
    /// The uid the kernel records for the socket (`sock_i_uid`: what `/proc/net/tcp` prints as `uid`).
    pub uid: u32,
    /// The socket's inode: the `N` of `socket:[N]` in `/proc/<pid>/fd`. Never 0.
    pub inode: u64,
}

/// The owner of the ESTABLISHED connection whose local end is `client` and whose remote end is `server`, in the calling
/// thread's network namespace; `None` when there is none (no such socket, one in another state, one without an owner such
/// as a TIME_WAIT). `timeout` bounds the wait for the kernel's answer (it is local and immediate; a bound is for a thread
/// that cannot be allowed to wait). A socket that is not ESTABLISHED (a socket bound to an address that is not its own and
/// left in SYN_SENT, say) is not the connection.
pub fn established_tcp4(
    client: SocketAddrV4,
    server: SocketAddrV4,
    timeout: Duration,
) -> io::Result<Option<TcpOwner>> {
    imp::established_tcp4(client, server, timeout)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Duration, SocketAddrV4, TcpOwner, io};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::Mutex;
    use std::time::Instant;

    /// How long a "the kernel does not answer" is believed.
    const RETRY_AFTER: Duration = Duration::from_secs(60);
    const NETLINK_SOCK_DIAG: libc::c_int = 4;
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const NLMSG_ERROR: u16 = 2;
    const NLMSG_DONE: u16 = 3;
    const NLM_F_REQUEST: u16 = 0x1;
    const NLM_F_DUMP: u16 = 0x300;
    const TCP_ESTABLISHED: u8 = 1;
    /// `struct nlmsghdr`: len, type, flags, seq, pid.
    const NLMSG_HDRLEN: usize = 16;
    /// `struct inet_diag_req_v2`: family, protocol, ext, pad, states, then `inet_diag_sockid` (48 bytes).
    const REQ_LEN: usize = 8 + 48;
    /// `struct inet_diag_msg`: family, state, timer, retrans, `inet_diag_sockid`, expires, rqueue, wqueue, uid, inode.
    const MSG_LEN: usize = 4 + 48 + 20;

    /// A request for the established TCP socket with this local (`src`) and remote (`dst`) end, or, with `dump`, for every
    /// established TCP socket (what [`available`] asks to see whether the kernel answers at all).
    fn request(client: SocketAddrV4, server: SocketAddrV4, dump: bool) -> Vec<u8> {
        let mut m = Vec::with_capacity(NLMSG_HDRLEN + REQ_LEN);
        let flags = NLM_F_REQUEST | if dump { NLM_F_DUMP } else { 0 };
        m.extend_from_slice(&((NLMSG_HDRLEN + REQ_LEN) as u32).to_ne_bytes());
        m.extend_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        m.extend_from_slice(&flags.to_ne_bytes());
        m.extend_from_slice(&[0; 8]); // seq, pid
        m.extend_from_slice(&[libc::AF_INET as u8, libc::IPPROTO_TCP as u8, 0, 0]);
        m.extend_from_slice(&(1u32 << TCP_ESTABLISHED).to_ne_bytes());
        m.extend_from_slice(&client.port().to_be_bytes());
        m.extend_from_slice(&server.port().to_be_bytes());
        for ip in [client.ip(), server.ip()] {
            m.extend_from_slice(&ip.octets());
            m.extend_from_slice(&[0; 12]);
        }
        m.extend_from_slice(&[0; 4]); // interface: any
        m.extend_from_slice(&[0xff; 8]); // INET_DIAG_NOCOOKIE
        debug_assert_eq!(m.len(), NLMSG_HDRLEN + REQ_LEN);
        m
    }

    /// One datagram of the kernel's answer to `msg`.
    fn ask(msg: &[u8], timeout: Duration) -> io::Result<Vec<u8>> {
        // SAFETY: a plain `socket(2)`; the descriptor is owned from here on.
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                NETLINK_SOCK_DIAG,
            )
        };
        if fd < 0 {
            let e = io::Error::last_os_error();
            return Err(match e.raw_os_error() {
                // No netlink, no sock_diag protocol, or a sandbox that refuses it: not here.
                Some(libc::EPROTONOSUPPORT | libc::EAFNOSUPPORT | libc::EPERM | libc::EACCES) => {
                    io::Error::new(io::ErrorKind::Unsupported, e)
                }
                _ => e,
            });
        }
        // SAFETY: `fd` is a fresh descriptor nothing else owns.
        let sock = unsafe { OwnedFd::from_raw_fd(fd) };
        // A zero `timeval` would mean "never": at least a microsecond.
        let t = timeout.max(Duration::from_micros(1));
        let tv = libc::timeval {
            tv_sec: t.as_secs().min(i32::MAX as u64) as libc::time_t,
            tv_usec: t.subsec_micros() as libc::suseconds_t,
        };
        // SAFETY: `tv` is live and sized for SO_RCVTIMEO.
        let rc = unsafe {
            libc::setsockopt(
                sock.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&tv as *const libc::timeval).cast(),
                std::mem::size_of::<libc::timeval>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: an all-zero `sockaddr_nl` is the kernel's address (pid 0, no groups); `msg` is live for the call.
        let sent = unsafe {
            let mut to: libc::sockaddr_nl = std::mem::zeroed();
            to.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            libc::sendto(
                sock.as_raw_fd(),
                msg.as_ptr().cast(),
                msg.len(),
                0,
                (&to as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if usize::try_from(sent) != Ok(msg.len()) {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u8; 8192];
        // SAFETY: `buf` has the room it is told.
        let n = unsafe { libc::recv(sock.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
        let Ok(n) = usize::try_from(n) else {
            let e = io::Error::last_os_error();
            return Err(match e.kind() {
                io::ErrorKind::WouldBlock => {
                    io::Error::new(io::ErrorKind::TimedOut, "sock_diag did not answer in time")
                }
                _ => e,
            });
        };
        buf.truncate(n);
        Ok(buf)
    }

    fn u16_at(b: &[u8], at: usize) -> Option<u16> {
        Some(u16::from_ne_bytes(b.get(at..at + 2)?.try_into().ok()?))
    }
    fn u32_at(b: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
    }

    /// What the first message of a reply says.
    enum Answer {
        Socket(TcpOwner),
        None,
        Unsupported,
        Malformed,
    }

    fn parse(reply: &[u8], client: SocketAddrV4, server: SocketAddrV4) -> Answer {
        let (Some(len), Some(kind)) = (u32_at(reply, 0), u16_at(reply, 4)) else {
            return Answer::Malformed;
        };
        if (len as usize) < NLMSG_HDRLEN || len as usize > reply.len() {
            return Answer::Malformed;
        }
        let body = &reply[NLMSG_HDRLEN..len as usize];
        match kind {
            NLMSG_DONE => Answer::None,
            NLMSG_ERROR => match body
                .get(..4)
                .and_then(|e| e.try_into().ok())
                .map(i32::from_ne_bytes)
            {
                // The kernel's answer for a socket that is not there (and, with no handler for the protocol, for every one:
                // `available` tells these apart).
                Some(e) if e == -libc::ENOENT => Answer::None,
                Some(e) if e == -libc::EOPNOTSUPP || e == -libc::EPROTONOSUPPORT => {
                    Answer::Unsupported
                }
                _ => Answer::Malformed,
            },
            SOCK_DIAG_BY_FAMILY if body.len() >= MSG_LEN => {
                let (state, family) = (body[1], body[0]);
                // The answer must be the socket asked for: the ports and addresses it carries are the request's.
                let id = &body[4..52];
                let is_ask = id[0..2] == client.port().to_be_bytes()
                    && id[2..4] == server.port().to_be_bytes()
                    && id[4..8] == client.ip().octets()
                    && id[20..24] == server.ip().octets();
                if family != libc::AF_INET as u8 || state != TCP_ESTABLISHED || !is_ask {
                    return Answer::None;
                }
                let (Some(uid), Some(inode)) = (u32_at(body, 52 + 12), u32_at(body, 52 + 16))
                else {
                    return Answer::Malformed;
                };
                // Inode 0 is a TIME_WAIT's: it belongs to nobody.
                if inode == 0 {
                    return Answer::None;
                }
                Answer::Socket(TcpOwner {
                    uid,
                    inode: u64::from(inode),
                })
            }
            _ => Answer::Malformed,
        }
    }

    /// Whether the kernel answers `SOCK_DIAG_BY_FAMILY` for TCP at all (a dump of the established sockets: its first datagram
    /// is a socket or the end, never an error, where an exact lookup's "no such socket" and "no such handler" are the same
    /// `ENOENT`). A yes is kept for good; a no is kept for [`RETRY_AFTER`] (a module loaded since, `tcp_diag`, would otherwise
    /// never be seen), and a failure that is not the kernel's answer (descriptors, memory, the wait) is not kept at all.
    fn available(timeout: Duration) -> io::Result<bool> {
        static KNOWN: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
        let known = *KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, up)) = known
            && (up || at.elapsed() < RETRY_AFTER)
        {
            return Ok(up);
        }
        let any = SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, 0);
        let up = match ask(&request(any, any, true), timeout) {
            Ok(r) => matches!(u16_at(&r, 4), Some(SOCK_DIAG_BY_FAMILY | NLMSG_DONE)),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => false,
            Err(e) => return Err(e),
        };
        *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), up));
        Ok(up)
    }

    pub fn established_tcp4(
        client: SocketAddrV4,
        server: SocketAddrV4,
        timeout: Duration,
    ) -> io::Result<Option<TcpOwner>> {
        if !available(timeout)? {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the kernel does not answer NETLINK_SOCK_DIAG for TCP",
            ));
        }
        let reply = ask(&request(client, server, false), timeout)?;
        match parse(&reply, client, server) {
            Answer::Socket(o) => Ok(Some(o)),
            Answer::None => Ok(None),
            Answer::Unsupported => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the kernel refused the sock_diag request",
            )),
            Answer::Malformed => Err(io::Error::other("sock_diag answered something unexpected")),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::net::{Ipv4Addr, TcpListener, TcpStream};
        use std::os::fd::AsRawFd;

        /// A connected loopback pair: the client's end, the server's end, and both addresses as `(client, server)`.
        fn pair() -> (TcpStream, TcpStream, SocketAddrV4, SocketAddrV4) {
            let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
            let (s, _) = l.accept().unwrap();
            let v4 = |a: std::net::SocketAddr| match a {
                std::net::SocketAddr::V4(a) => a,
                std::net::SocketAddr::V6(_) => unreachable!(),
            };
            let (ca, sa) = (v4(c.local_addr().unwrap()), v4(c.peer_addr().unwrap()));
            (c, s, ca, sa)
        }

        fn inode_of(s: &TcpStream) -> u64 {
            let target = std::fs::read_link(format!("/proc/self/fd/{}", s.as_raw_fd())).unwrap();
            target
                .to_str()
                .unwrap()
                .strip_prefix("socket:[")
                .and_then(|t| t.strip_suffix(']'))
                .unwrap()
                .parse()
                .unwrap()
        }

        // The kernel's answer is the socket's owner and inode: what `/proc/<pid>/fd` names, not a guess.
        #[test]
        fn the_exact_tuple_gives_the_owner_and_inode_of_that_socket() {
            let (c, s, ca, sa) = pair();
            let t = Duration::from_secs(1);
            let mine = unsafe { libc::geteuid() };
            let client = established_tcp4(ca, sa, t).unwrap().unwrap();
            assert_eq!(
                client,
                TcpOwner {
                    uid: mine,
                    inode: inode_of(&c)
                }
            );
            // The other end of the same connection is its own row, with its own inode.
            let server = established_tcp4(sa, ca, t).unwrap().unwrap();
            assert_eq!(
                server,
                TcpOwner {
                    uid: mine,
                    inode: inode_of(&s)
                }
            );
            assert_ne!(client.inode, server.inode);
        }

        // Anything that is not that established connection is none: a port off by one, an address that is not its own, a
        // listener (not ESTABLISHED), and a socket that has been closed.
        #[test]
        fn a_tuple_that_is_not_an_established_connection_is_none() {
            let (c, s, ca, sa) = pair();
            let t = Duration::from_secs(1);
            let port =
                |a: SocketAddrV4, d: u16| SocketAddrV4::new(*a.ip(), a.port().wrapping_add(d));
            assert_eq!(established_tcp4(port(ca, 1), sa, t).unwrap(), None);
            assert_eq!(established_tcp4(ca, port(sa, 1), t).unwrap(), None);
            let other = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 2), ca.port());
            assert_eq!(established_tcp4(other, sa, t).unwrap(), None);
            let listening = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let l = match listening.local_addr().unwrap() {
                std::net::SocketAddr::V4(a) => a,
                std::net::SocketAddr::V6(_) => unreachable!(),
            };
            assert_eq!(
                established_tcp4(l, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0), t).unwrap(),
                None
            );
            drop((c, s));
            assert_eq!(
                established_tcp4(ca, sa, t).unwrap(),
                None,
                "closed: no owner"
            );
        }

        // An answer is taken only when it is for the socket asked about, whatever else a datagram holds.
        #[test]
        fn an_answer_for_another_socket_or_state_is_not_taken() {
            let (_c, _s, ca, sa) = pair();
            let mut m = vec![0u8; NLMSG_HDRLEN + MSG_LEN];
            m[0..4].copy_from_slice(&((NLMSG_HDRLEN + MSG_LEN) as u32).to_ne_bytes());
            m[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
            let b = &mut m[NLMSG_HDRLEN..];
            b[0] = libc::AF_INET as u8;
            b[1] = TCP_ESTABLISHED;
            b[4..6].copy_from_slice(&ca.port().to_be_bytes());
            b[6..8].copy_from_slice(&sa.port().to_be_bytes());
            b[8..12].copy_from_slice(&ca.ip().octets());
            b[24..28].copy_from_slice(&sa.ip().octets());
            b[52 + 12..52 + 16].copy_from_slice(&7u32.to_ne_bytes());
            b[52 + 16..52 + 20].copy_from_slice(&9u32.to_ne_bytes());
            let take = |m: &[u8], c, s| match parse(m, c, s) {
                Answer::Socket(o) => Some((o.uid, o.inode)),
                _ => None,
            };
            assert_eq!(
                take(&m, ca, sa),
                Some((7, 9)),
                "control: the socket asked for"
            );
            let other = SocketAddrV4::new(*sa.ip(), sa.port().wrapping_add(1));
            assert_eq!(take(&m, ca, other), None, "another remote port");
            m[NLMSG_HDRLEN + 1] = 10; // LISTEN
            assert_eq!(take(&m, ca, sa), None, "not established");
            m[NLMSG_HDRLEN + 1] = TCP_ESTABLISHED;
            m[NLMSG_HDRLEN + 52 + 16..NLMSG_HDRLEN + 52 + 20].copy_from_slice(&0u32.to_ne_bytes());
            assert_eq!(take(&m, ca, sa), None, "inode 0: nobody's");
            assert!(
                matches!(parse(&m[..10], ca, sa), Answer::Malformed),
                "short"
            );
        }

        #[test]
        fn the_kernel_answers_sock_diag_here() {
            assert!(available(Duration::from_secs(1)).unwrap());
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::{Duration, SocketAddrV4, TcpOwner, io};

    pub fn established_tcp4(
        _client: SocketAddrV4,
        _server: SocketAddrV4,
        _timeout: Duration,
    ) -> io::Result<Option<TcpOwner>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "sock_diag is Linux's",
        ))
    }
}
