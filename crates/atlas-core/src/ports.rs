//! Ports for `port: auto` (#871): one machine-wide table, `~/.atlas/ports/leases.json`, gives each (checkout,
//! service) its own port and keeps giving it the same one.
//!
//! A first lease starts at a hash of the checkout's path and the service name inside [`RANGE`] and probes upward,
//! skipping ports leased to another checkout and ports something is listening on right now. Once leased, the port
//! never moves while the checkout exists: a reload while the service runs (its own process holds the port) or a
//! restart gets the same answer, so browser tabs and HMR sockets survive. A checkout whose directory is gone gives its
//! ports back on the next write. Nothing here ever kills or signals a process.

use std::collections::BTreeSet;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Where automatic ports come from: under the ephemeral ranges of macOS (49152+) and Linux (32768+), above the
/// defaults dev servers fight over (3000, 5173, 8080), and free of the ports browsers refuse.
pub const RANGE: (u16, u16) = (20000, 29999);
const LOCK_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Lease {
    port: u16,
    root: PathBuf,
    service: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Table {
    leases: Vec<Lease>,
}

/// The lease table in one directory: [`Leases::machine`] for the real one, [`Leases::at`] for tests.
pub struct Leases {
    dir: PathBuf,
    range: (u16, u16),
}

impl Leases {
    /// `~/.atlas/ports`.
    pub fn machine() -> Self {
        Self::at(crate::paths::atlas_home().join("ports"), RANGE)
    }

    pub fn at(dir: PathBuf, range: (u16, u16)) -> Self {
        assert!(range.0 <= range.1, "empty port range");
        Leases { dir, range }
    }

    /// The port of `service` in the checkout at `root`, leasing one on the first call. `in_use` says whether
    /// something listens on a port now ([`listening`] in production); it is only asked about ports not leased yet.
    pub fn port(
        &self,
        root: &Path,
        service: &str,
        in_use: impl Fn(u16) -> bool,
    ) -> io::Result<u16> {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        self.locked(|table| {
            if let Some(l) = table.leases.iter().find(|l| l.root == root && l.service == service) {
                return Ok((l.port, false));
            }
            table.leases.retain(|l| l.root.exists());
            let taken: BTreeSet<u16> = table.leases.iter().map(|l| l.port).collect();
            let (lo, hi) = self.range;
            let span = u32::from(hi - lo) + 1;
            let start = fnv1a(&[root.to_string_lossy().as_bytes(), b"\0", service.as_bytes()].concat()) % span;
            let port = (0..span)
                .map(|i| lo + ((start + i) % span) as u16)
                .find(|p| !taken.contains(p) && !in_use(*p))
                .ok_or_else(|| {
                    io::Error::other(format!(
                        "no free port left in {lo}-{hi} for {service} (every one is leased or in use)"
                    ))
                })?;
            table.leases.push(Lease { port, root: root.clone(), service: service.to_string() });
            Ok((port, true))
        })
    }

    /// Run `f` on the table under the directory's lock; the table is saved only when `f` says it changed.
    fn locked<T>(&self, f: impl FnOnce(&mut Table) -> io::Result<(T, bool)>) -> io::Result<T> {
        std::fs::create_dir_all(&self.dir)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("leases.lock"))?;
        let deadline = Instant::now() + LOCK_WAIT;
        while !crate::sys::try_lock(&lock)? {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "{} is locked by another atlas",
                        self.dir.join("leases.lock").display()
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let file = self.dir.join("leases.json");
        let mut table: Table = match crate::fs::read_replaced(&file) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {e}", file.display()),
                )
            })?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Table::default(),
            Err(e) => return Err(e),
        };
        let (out, changed) = f(&mut table)?;
        if changed {
            let data = serde_json::to_vec_pretty(&table).map_err(io::Error::other)?;
            crate::fs::write_atomic(&file, &data, crate::fs::Mode::Default)?;
        }
        Ok(out)
    }
}

/// Whether something listens on `port` on either loopback or the wildcard addresses: a server bound to any of them
/// would take connections meant for the new lease. Binding is the check (a closed port is not proof: a server
/// starting right now may not accept yet), and the probe socket is closed at once.
pub fn listening(port: u16) -> bool {
    [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)),
    ]
    .iter()
    .any(|a| match TcpListener::bind(a) {
        Ok(_) => false,
        // A machine without IPv6 cannot bind `::1`; that says nothing about the port.
        Err(e) => {
            e.kind() == io::ErrorKind::AddrInUse || e.kind() == io::ErrorKind::PermissionDenied
        }
    })
}

fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout(base: &Path, name: &str) -> PathBuf {
        let p = base.join(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn a_service_keeps_its_port_across_calls_even_while_its_own_process_holds_it() {
        let tmp = tempfile::tempdir().unwrap();
        let leases = Leases::at(tmp.path().join("ports"), RANGE);
        let shop = checkout(tmp.path(), "shop");
        let first = leases.port(&shop, "api", |_| false).unwrap();
        assert!((RANGE.0..=RANGE.1).contains(&first));
        // The running service now listens there: a reload must not move it.
        let again = leases.port(&shop, "api", |p| p == first).unwrap();
        assert_eq!(first, again);
        // Another process reading the same table agrees.
        let other = Leases::at(tmp.path().join("ports"), RANGE);
        assert_eq!(other.port(&shop, "api", |_| true).unwrap(), first);
    }

    #[test]
    fn a_port_something_listens_on_is_skipped_and_never_leased() {
        let tmp = tempfile::tempdir().unwrap();
        let shop = checkout(tmp.path(), "shop");
        let wanted = Leases::at(tmp.path().join("a"), RANGE)
            .port(&shop, "api", |_| false)
            .unwrap();
        let got = Leases::at(tmp.path().join("b"), RANGE)
            .port(&shop, "api", |p| p == wanted)
            .unwrap();
        assert_ne!(got, wanted);
    }

    #[test]
    fn the_real_probe_sees_a_bound_port() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let p = l.local_addr().unwrap().port();
        assert!(listening(p));
        drop(l);
    }

    // Two worktrees of one repo run `api` at the same time: a range of one port forces the hash to land on the same
    // port for both, so only the lease table keeps them apart.
    #[test]
    fn two_checkouts_never_share_a_port_even_when_the_hash_collides() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ports");
        let roots: Vec<PathBuf> = (0..8)
            .map(|i| checkout(tmp.path(), &format!("wt{i}")))
            .collect();
        let ports: Vec<u16> = std::thread::scope(|s| {
            let handles: Vec<_> = roots
                .iter()
                .map(|r| {
                    let dir = dir.clone();
                    s.spawn(move || {
                        Leases::at(dir, (20000, 20007))
                            .port(r, "api", |_| false)
                            .unwrap()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let unique: BTreeSet<u16> = ports.iter().copied().collect();
        assert_eq!(unique.len(), ports.len(), "{ports:?}");
        let err = Leases::at(dir, (20000, 20007))
            .port(&checkout(tmp.path(), "wt9"), "api", |_| false)
            .unwrap_err();
        assert!(
            err.to_string().contains("no free port left in 20000-20007"),
            "{err}"
        );
    }

    #[test]
    fn a_deleted_checkout_gives_its_port_back() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ports");
        let gone = checkout(tmp.path(), "gone");
        let p = Leases::at(dir.clone(), (20000, 20000))
            .port(&gone, "api", |_| false)
            .unwrap();
        std::fs::remove_dir_all(&gone).unwrap();
        let next = checkout(tmp.path(), "next");
        assert_eq!(
            Leases::at(dir, (20000, 20000))
                .port(&next, "api", |_| false)
                .unwrap(),
            p
        );
    }

    #[test]
    fn a_corrupt_table_is_an_error_naming_the_file_not_a_silent_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ports");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("leases.json"), "not json").unwrap();
        let err = Leases::at(dir, RANGE)
            .port(&checkout(tmp.path(), "shop"), "api", |_| false)
            .unwrap_err();
        assert!(err.to_string().contains("leases.json"), "{err}");
    }
}
