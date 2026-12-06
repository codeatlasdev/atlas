//! What the local proxy (#874) routes, in files every process can read: `~/.atlas/proxy/routes.json`, written by the
//! runners (one owner per `atlas dev`), and `~/.atlas/proxy/state.json`, written by the proxy itself. Atlas owns the
//! routes, so there is no second registry to keep in sync: a runner publishes the hostnames of its services when it
//! starts or reloads, takes them back when it stops, and the routes of a runner that died go stale with its pid.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One hostname the proxy forwards to a local port.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Route {
    /// `api.shop--coral.localhost`.
    pub hostname: String,
    pub port: u16,
    /// The checkout (`atlas.yaml`'s folder) and the service, for the dashboard and conflict messages.
    pub root: PathBuf,
    pub service: String,
    /// The `atlas dev` that published it; its routes are dropped once it is gone.
    pub owner: u32,
    /// `autostart: on_request`: a request to a service the run has not started starts it (#877).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_request: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Table {
    routes: Vec<Route>,
}

/// Hostnames another live runner already serves, refused by [`Routes::publish`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub hostname: String,
    pub held_by: Route,
}

/// The route table in one directory: [`Routes::machine`] for the real one, [`Routes::at`] for tests.
pub struct Routes {
    dir: PathBuf,
    alive: fn(u32) -> bool,
}

impl Routes {
    /// `~/.atlas/proxy`.
    pub fn machine() -> Self {
        Self::at(dir(), crate::sys::pid_alive)
    }

    /// A table in `dir`; `alive` says whether an owner pid still runs (tests pass their own).
    pub fn at(dir: PathBuf, alive: fn(u32) -> bool) -> Self {
        Routes { dir, alive }
    }

    /// Make `routes` (all of one `owner`) the owner's whole set: what it published before and no longer lists is
    /// removed. A hostname a different live owner serves stays with it and comes back as a [`Conflict`]; the rest is
    /// published anyway, so one clash never takes a whole project offline.
    pub fn publish(&self, owner: u32, routes: Vec<Route>) -> io::Result<Vec<Conflict>> {
        let alive = self.alive;
        crate::fs::with_locked_json(&self.dir, "routes", |t: &mut Table| {
            t.routes.retain(|r| r.owner != owner && alive(r.owner));
            let mut conflicts = Vec::new();
            for mut r in routes {
                r.owner = owner;
                if let Some(held) = t.routes.iter().find(|h| h.hostname == r.hostname) {
                    conflicts.push(Conflict {
                        hostname: r.hostname.clone(),
                        held_by: held.clone(),
                    });
                } else {
                    t.routes.push(r);
                }
            }
            Ok((conflicts, true))
        })
    }

    /// Take back everything `owner` published (its runner is stopping).
    pub fn withdraw(&self, owner: u32) -> io::Result<()> {
        crate::fs::with_locked_json(&self.dir, "routes", |t: &mut Table| {
            let before = t.routes.len();
            t.routes.retain(|r| r.owner != owner);
            Ok(((), t.routes.len() != before))
        })
    }

    /// The routes whose owner still runs, sorted by hostname. Read-only: stale routes are dropped by the next write.
    pub fn live(&self) -> io::Result<Vec<Route>> {
        let file = self.dir.join("routes.json");
        let table: Table = match crate::fs::read_replaced(&file) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {e}", file.display()),
                )
            })?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Table::default(),
            Err(e) => return Err(e),
        };
        let mut routes: Vec<Route> = table
            .routes
            .into_iter()
            .filter(|r| (self.alive)(r.owner))
            .collect();
        routes.sort_by(|a, b| a.hostname.cmp(&b.hostname));
        Ok(routes)
    }
}

/// `~/.atlas/proxy`: routes, the proxy's state, its lock and log.
pub fn dir() -> PathBuf {
    crate::paths::atlas_home().join("proxy")
}

/// What a running proxy publishes about itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct State {
    pub pid: u32,
    /// The port it listens on (80 when the OS allowed it).
    pub port: u16,
}

impl State {
    /// The base of every proxied URL: `http://<host>` on port 80, else `http://<host>:<port>`.
    pub fn url(&self, hostname: &str) -> String {
        match self.port {
            80 => format!("http://{hostname}"),
            p => format!("http://{hostname}:{p}"),
        }
    }
}

/// The proxy that runs now, if any: its state file names a pid that is still alive.
pub fn running(dir: &Path) -> Option<State> {
    let b = std::fs::read(dir.join("state.json")).ok()?;
    let s: State = serde_json::from_slice(&b).ok()?;
    crate::sys::pid_alive(s.pid).then_some(s)
}

/// Publish this process as the running proxy.
pub fn write_state(dir: &Path, state: &State) -> io::Result<()> {
    let data = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
    crate::fs::write_atomic(&dir.join("state.json"), &data, crate::fs::Mode::Default)
}

/// How long a starting proxy has to publish its state.
const START_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The running proxy, starting one first when there is none: `exe proxy run`, detached, its output appended to
/// `<dir>/proxy.log`. `exe` must be the `atlas` binary. Several callers at once are fine: the proxy holds a lock and a
/// second one exits, and every caller then reads the same state.
pub fn ensure_running(exe: &Path, dir: &Path) -> io::Result<State> {
    if let Some(s) = running(dir) {
        return Ok(s);
    }
    std::fs::create_dir_all(dir)?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("proxy.log"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["proxy", "run"])
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    crate::sys::CommandExt::no_window(&mut cmd);
    crate::sys::spawn_detached(&mut cmd)?;
    let deadline = std::time::Instant::now() + START_WAIT;
    loop {
        if let Some(s) = running(dir) {
            return Ok(s);
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the proxy did not start; see {}",
                    dir.join("proxy.log").display()
                ),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Stop the running proxy (by the exact pid it published) and wait for it to exit. `Ok(None)`: none was running.
pub fn stop(dir: &Path) -> io::Result<Option<State>> {
    let Some(s) = running(dir) else {
        return Ok(None);
    };
    crate::sys::terminate(s.pid);
    let deadline = std::time::Instant::now() + START_WAIT;
    while crate::sys::pid_alive(s.pid) {
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("the proxy (pid {}) did not exit", s.pid),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(dir.join("state.json"));
    Ok(Some(s))
}

/// The log name of a service's requests through the proxy (#877): `atlas_logs service=proxy:api`.
pub const ACCESS_LOG_PREFIX: &str = "proxy:";

/// Where the proxy writes the requests to `service` of the checkout at `root`, one line each
/// (`HH:MM:SS [proxy] GET /path 200 12ms`): next to the service's own log, so a merged `atlas_logs` shows traffic and
/// output together. Written by the proxy, read by `atlas_logs` as `proxy:<service>`.
pub fn access_log(root: &Path, service: &str) -> PathBuf {
    root.join(".logs").join(format!("proxy-{service}.log"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: u32 = 100;
    const OTHER: u32 = 200;
    const DEAD: u32 = 300;
    fn alive(pid: u32) -> bool {
        pid != DEAD
    }

    fn route(host: &str, port: u16) -> Route {
        Route {
            hostname: host.into(),
            port,
            root: "/shop".into(),
            service: "api".into(),
            owner: 0,
            on_request: false,
        }
    }

    #[test]
    fn publish_replaces_the_owners_whole_set_and_withdraw_takes_it_back() {
        let tmp = tempfile::tempdir().unwrap();
        let r = Routes::at(tmp.path().to_path_buf(), alive);
        r.publish(
            LIVE,
            vec![
                route("api.shop.localhost", 20001),
                route("web.shop.localhost", 20002),
            ],
        )
        .unwrap();
        r.publish(LIVE, vec![route("api.shop.localhost", 20009)])
            .unwrap();
        let live = r.live().unwrap();
        assert_eq!(live.len(), 1, "{live:?}");
        assert_eq!((live[0].port, live[0].owner), (20009, LIVE));
        r.withdraw(LIVE).unwrap();
        assert!(r.live().unwrap().is_empty());
    }

    #[test]
    fn a_hostname_another_live_runner_serves_is_refused_and_named_the_rest_is_published() {
        let tmp = tempfile::tempdir().unwrap();
        let r = Routes::at(tmp.path().to_path_buf(), alive);
        r.publish(OTHER, vec![route("api.shop.localhost", 20001)])
            .unwrap();
        let conflicts = r
            .publish(
                LIVE,
                vec![
                    route("api.shop.localhost", 20005),
                    route("web.shop.localhost", 20006),
                ],
            )
            .unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].held_by.owner, OTHER);
        let hosts: Vec<(String, u32)> = r
            .live()
            .unwrap()
            .into_iter()
            .map(|x| (x.hostname, x.owner))
            .collect();
        assert_eq!(
            hosts,
            [
                ("api.shop.localhost".into(), OTHER),
                ("web.shop.localhost".into(), LIVE)
            ]
        );
    }

    // A runner killed with SIGKILL never withdraws: its routes must stop answering and free the hostname.
    #[test]
    fn a_dead_runners_routes_are_not_served_and_its_hostnames_can_be_taken() {
        let tmp = tempfile::tempdir().unwrap();
        let r = Routes::at(tmp.path().to_path_buf(), alive);
        r.publish(DEAD, vec![route("api.shop.localhost", 20001)])
            .unwrap();
        assert!(r.live().unwrap().is_empty());
        let conflicts = r
            .publish(LIVE, vec![route("api.shop.localhost", 20002)])
            .unwrap();
        assert!(conflicts.is_empty());
        assert_eq!(r.live().unwrap()[0].port, 20002);
    }

    #[test]
    fn a_proxy_on_port_80_leaves_the_port_out_of_its_urls() {
        assert_eq!(
            State { pid: 1, port: 80 }.url("shop.localhost"),
            "http://shop.localhost"
        );
        assert_eq!(
            State { pid: 1, port: 7980 }.url("shop.localhost"),
            "http://shop.localhost:7980"
        );
    }

    #[test]
    fn only_a_state_file_with_a_live_pid_is_a_running_proxy() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(running(tmp.path()), None);
        let me = State {
            pid: std::process::id(),
            port: 7980,
        };
        write_state(tmp.path(), &me).unwrap();
        assert_eq!(running(tmp.path()), Some(me));
        write_state(
            tmp.path(),
            &State {
                pid: u32::MAX - 1,
                port: 7980,
            },
        )
        .unwrap();
        assert_eq!(running(tmp.path()), None);
    }
}
