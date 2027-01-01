//! Loopback HTTP endpoint for agent lifecycle events.
//!
//! `POST /hook/<agent>`, header `X-Atlas-Hook-Token`, body ≤ 1 MiB, reply `204`.
//! The port and token (new per daemon run) go to `<dir>/desktop/hook-endpoint.env`
//! (0600; `~/.atlas/desktop/…` by default), which the omp extension and
//! `atlas hook` re-read on every event, so they survive daemon restarts.
//!
//! `POST /github/webhook` is the one route with no hook token: GitHub's deliveries to the crew server's App, which
//! the operator's reverse proxy or tunnel forwards here (Atlas never exposes this server itself). It is authorised
//! by `X-Hub-Signature-256` over the raw body alone (`crew::triggers::github_hook`), never by the token and never
//! through the token-in-path webhook route.
//!
//! `POST /hook/<agent>/decision` (a permission prompt) replies `{"decision": "allow"|"deny"|null}`
//! once a mobile client answers, or `null` at once when none is connected.

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use super::AgentHub;
use super::hook_auth::{Caller, Verdict, authorize, scrub, speaks_as_a_crewmate, via_gateway_ok};
use crate::paths;

const MAX_BODY: usize = 1024 * 1024;
/// A GitHub delivery is read whole before its signature can be checked, so the bound is lower than GitHub's own 25 MB
/// (an issue or comment body is at most 65 536 characters; a payload is some hundreds of KiB at the most).
const GITHUB_MAX_BODY: usize = 2 * 1024 * 1024;
/// How long a client may take to send its request line and headers, and then its body. A hook call or a delivery from the
/// loopback or a gateway address arrives at once; one that does not is not served (#1046).
const READ_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a connection answered before its body was read (a refusal) is kept to take in the rest of that body. Closed with
/// bytes unread, it is a reset on the client, which then loses the answer it was sent.
const LINGER: std::time::Duration = std::time::Duration::from_secs(2);
/// The most bytes of a request line and headers read; more is refused (the line of a client that never ends it is not buffered).
const MAX_HEAD: u64 = 16 * 1024;
/// The most connections of one owner (see [`Guard`]) on one address that have not finished sending their request at once. A
/// client past it displaces the oldest of them (see [`Reading`]), so idle connections made to exhaust hostd's descriptors only
/// displace each other.
const MAX_READING: usize = 1024;
/// The most of them on one address, all owners together: 4 owners' worth, about 70 MiB and 4096 of the 65 536 descriptors
/// (`LimitNOFILE`) measured with idle connections (about 17 KiB each). Past it the owner with the most connections gives up
/// its oldest, so what many users hold together is bounded as the pool of one always was.
const MAX_READING_TOTAL: usize = 4096;
/// The pause after the first failed `accept`; it doubles with each one in a row, up to [`ACCEPT_PAUSE_MAX`].
const ACCEPT_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);
const ACCEPT_PAUSE_MAX: std::time::Duration = std::time::Duration::from_secs(1);
/// How long a permission prompt waits for a phone. Below the 60 s timeout the hook is
/// registered with (`atlas setup`); `atlas hook` waits this plus a margin.
pub const DECISION_WAIT: std::time::Duration = std::time::Duration::from_secs(55);
/// How long a crewmate-pane permission prompt waits (30 min). Read from ATLAS_HOOK_DECISION_SECS in the pty env.
pub const CREWMATE_DECISION_WAIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Bind the hook server. When crewmates run as their own users, the firewall names the port they may
/// reach on loopback (`fixed`, `spawn::provision::HOOK_PORT`), so it listens there; if that port is
/// taken it falls back to a random one for now, and [`move_to`] takes the fixed one as soon as it is free (the old hostd of a live
/// upgrade holds it until it exits). Otherwise a random port, as always.
async fn bind_loopback(fixed: Option<u16>) -> std::io::Result<TcpListener> {
    // 0 is "any free port": the same as not asking for one.
    if let Some(want) = fixed.filter(|p| *p != 0) {
        match loopback(want) {
            Ok(l) => return Ok(l),
            // i18n-ignore: log
            Err(e) => eprintln!(
                "atlas hostd: hook port {want} unavailable ({e}); serving on a random port and trying again for the fixed one"
            ),
        }
    }
    TcpListener::bind("127.0.0.1:0").await
}

fn loopback(port: u16) -> std::io::Result<TcpListener> {
    // `std` sets nothing that lets a second socket share a taken port (no `SO_REUSEADDR` on Windows, where it would).
    let l = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
    l.set_nonblocking(true)?;
    TcpListener::from_std(l)
}

/// How long [`move_to`] tries for the fixed port: a test shortens it for its own directory.
#[cfg(test)]
pub(crate) static TEST_REBIND_FOR: parking_lot::Mutex<
    Option<(std::path::PathBuf, std::time::Duration)>,
> = parking_lot::Mutex::new(None);

/// The fixed port `want` has been taken since [`start`] bound a random one. Keep trying for it; once it is bound serve on it too, then
/// publish it (the global endpoint file, `info`, the endpoint files of the live tasks and of the isolated crewmates) and let the
/// random listener go. A port that stays taken is logged and audited (`hook_port_unavailable`); hostd stays on its own.
async fn move_to(
    want: u16,
    random: tokio::task::JoinHandle<()>,
    handle: Accept,
    dir: std::path::PathBuf,
    hub: Arc<AgentHub>,
    token: String,
    crew_hub: Option<std::sync::Weak<crate::server::Hub>>,
) {
    #[cfg(test)]
    let within = TEST_REBIND_FOR
        .lock()
        .clone()
        .filter(|(d, _)| *d == dir)
        .map_or(crate::crew::gateway::REBIND_FOR, |(_, t)| t);
    #[cfg(not(test))]
    let within = crate::crew::gateway::REBIND_FOR;
    let from = *hub.port.lock();
    let listener = match crate::crew::gateway::retry_in_use(within, || loopback(want)).await {
        Ok(l) => l,
        Err(e) => {
            // i18n-ignore: log
            eprintln!(
                "atlas hostd: hook port {want} stays unavailable ({e}); isolated crewmates cannot report (hostd serves on {from})"
            );
            if let Some(h) = crew_hub.and_then(|w| w.upgrade()) {
                h.crew.audit.record(
                    None,
                    "hook_port_unavailable",
                    serde_json::json!({
                        "listener": "127.0.0.1", "port": want, "serving_on": from, "error": e.to_string(),
                    }),
                );
            }
            return;
        }
    };
    accept_loop(listener, handle);
    *hub.port.lock() = want;
    if let Some(h) = crew_hub.and_then(|w| w.upgrade()) {
        #[cfg(unix)]
        h.crew.hook_port_moved(want);
        h.crew.audit.record(
            None,
            "hook_port_moved",
            serde_json::json!({"port": want, "from": from}),
        );
    }
    // The global file last: whoever sees the fixed port there finds every other file and the audit already done.
    if let Err(e) = write_endpoint(&dir, want, &token) {
        // i18n-ignore: log
        eprintln!("atlas hostd: cannot publish hook port {want}: {e}");
    }
    // An agent that read the file a moment ago still reaches the random port for a while.
    tokio::time::sleep(RANDOM_GRACE).await;
    random.abort();
}

/// How long the random listener goes on serving after the fixed one took over.
const RANDOM_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

fn accept_loop(listener: TcpListener, handle: Accept) -> tokio::task::JoinHandle<()> {
    tokio::spawn(accept_forever(listener, handle))
}

/// Serve a crewmate's gateway listener (see [`accept_extra`]) the way the hook server serves its own: a failed accept on it is
/// logged and retried, never the end of that crewmate's hook path.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) async fn accept_gateway(incoming: impl Incoming) {
    accept_forever(incoming, Arc::new(accept_extra)).await;
}

/// Where connections come from: a [`TcpListener`], or a test's stand-in that fails when it is told to.
pub(crate) trait Incoming {
    fn next(&self) -> impl Future<Output = std::io::Result<TcpStream>> + Send;
}

impl Incoming for TcpListener {
    async fn next(&self) -> std::io::Result<TcpStream> {
        self.accept().await.map(|(s, _)| s)
    }
}

/// Hand every connection to `handle`, for as long as the process lives. A failed `accept` (`EMFILE`/`ENFILE` when the
/// descriptors are used up, `ECONNABORTED` for a client that went away in the queue, a firewall's `EPERM`) is logged and tried
/// again after a pause that grows to a second while it goes on: it ends nothing, and every agent's hook calls would otherwise
/// fail until hostd restarted (#1046).
pub(crate) async fn accept_forever(incoming: impl Incoming, handle: Accept) {
    let mut pause = ACCEPT_PAUSE;
    loop {
        match incoming.next().await {
            Ok(stream) => {
                pause = ACCEPT_PAUSE;
                handle(stream);
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas hostd: hook server accept failed ({e}); trying again in {pause:?}"
                );
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(ACCEPT_PAUSE_MAX);
            }
        }
    }
}

/// How long an entry of the pool is safe from displacement: a client that connected a moment ago is not made room for a
/// newcomer, the newcomer is closed instead (a flood cannot push out the call that is being sent right now).
const MIN_AGE: std::time::Duration = std::time::Duration::from_millis(250);
/// The bytes of authenticated hook bodies announced and still being read that one address admits (a body over [`SMALL_BODY`]
/// takes its announced length from it, and a request over what is left is answered `503`), and the part of them one owner of
/// the connections (see [`Guard`]) may hold: two owners can use all of it, one cannot.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_BODY_BYTES_OWNER: usize = 32 * 1024 * 1024;
/// A body up to [`SMALL_BODY`] (every hook call is far below it) takes nothing from those budgets, so a flood of large
/// announcements never refuses an ordinary call; it is charged, for what has arrived from the first byte, against a budget of
/// its own, which is #1153's 64 MiB for the address however many connections it has (4096 of 64 KiB would hold 256 MiB), and
/// half of it for one owner.
const MAX_SMALL_BYTES: usize = 64 * 1024 * 1024;
const MAX_SMALL_BYTES_OWNER: usize = 32 * 1024 * 1024;
/// The same for the bodies of `/github/webhook`, which nobody has been authenticated for: a budget of its own, so that what a
/// local user holds of it never refuses a hook call (and what hook calls hold never refuses a GitHub delivery, which GitHub
/// does not send again). It is charged, whatever the size, for the bytes that have arrived, never for the length a sender
/// announces: announcing costs nothing, holding it costs the upload, and a body that does not arrive at [`BODY_MIN_RATE`] is cut
/// (see [`Slot::body`]). 32 MiB for the address in two halves: a **reserve** only the trusted uid draws on (see [`Trust`]) and a
/// **shared** half for every connection, of which one uid may hold 8 MiB. So local users that cooperate can fill the shared half
/// and no more: the trusted front end still has 16 MiB (8 of the 2 MiB a delivery may be, [`GITHUB_MAX_BODY`]). Where the owner
/// is not known on a system that can tell (Linux without `tcp_diag`), those connections share one 8 MiB; where the system never
/// tells, every connection is that one and may hold the whole shared half.
const MAX_WEBHOOK_BYTES: usize = 16 * 1024 * 1024;
const MAX_WEBHOOK_BYTES_OWNER: usize = 8 * 1024 * 1024;
const MAX_WEBHOOK_BYTES_RESERVE: usize = 16 * 1024 * 1024;
/// How long the trusted uid stays trusted after the last delivery it brought.
const TRUST_SECS: u64 = 24 * 60 * 60;
/// Where [`Trust`] is kept, in the hostd directory: it survives a restart and a live upgrade.
const TRUST_FILE: &str = "webhook-trust.json";

/// The uid the webhook reserve is kept for: the owner of the last connection whose delivery was **accepted** (`202`: signed with
/// the webhook's secret and seen for the first time, so neither a forged nor a replayed one earns it). Sticky: another uid takes
/// over only after this one has delivered nothing for [`TRUST_SECS`].
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Trust {
    uid: u32,
    unix_secs: u64,
}

impl Trust {
    fn fresh(&self) -> bool {
        unix_now().saturating_sub(self.unix_secs) < TRUST_SECS
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The slowest a body may arrive: it is read until `BODY_GRACE + bytes so far / BODY_MIN_RATE` after it was started, a sender
/// that has sent nothing is cut after the grace, one that sends faster than the rate is never cut by it (only by the pool's
/// `READ_WAIT` for the whole body), and one that sends a burst and stops is cut when the burst's credit has run out. A 2 MiB
/// delivery (the most) needs 9 s at the rate itself, under GitHub's own 10 s for a delivery; a hook call's body, sent in the
/// one write its client makes, is far above it.
const BODY_MIN_RATE: usize = 256 * 1024;
const BODY_GRACE: std::time::Duration = std::time::Duration::from_secs(1);
/// The least a body's buffer is made, and so the least a sender is charged for the first byte of it.
const MIN_BODY_BUFFER: usize = 1024;
/// What a body of up to this size is (see [`MAX_SMALL_BYTES`]).
const SMALL_BODY: usize = 64 * 1024;

/// What the pools of connections are made of; [`Sizes::default`] is what hostd runs with.
#[derive(Clone, Copy)]
struct Sizes {
    /// The connections of one owner on one address that are still sending (`MAX_READING`).
    cap: usize,
    /// The connections of all the owners of one address (`MAX_READING_TOTAL`).
    total: usize,
    wait: std::time::Duration,
    min_age: std::time::Duration,
    hook_owner: usize,
    hook_addr: usize,
    small_owner: usize,
    small_addr: usize,
    webhook_owner: usize,
    webhook_addr: usize,
    webhook_reserve: usize,
    body_grace: std::time::Duration,
    body_rate: usize,
}

impl Default for Sizes {
    fn default() -> Self {
        Self {
            cap: MAX_READING,
            total: MAX_READING_TOTAL,
            wait: READ_WAIT,
            min_age: MIN_AGE,
            hook_owner: MAX_BODY_BYTES_OWNER,
            hook_addr: MAX_BODY_BYTES,
            small_owner: MAX_SMALL_BYTES_OWNER,
            small_addr: MAX_SMALL_BYTES,
            webhook_owner: MAX_WEBHOOK_BYTES_OWNER,
            webhook_addr: MAX_WEBHOOK_BYTES,
            webhook_reserve: MAX_WEBHOOK_BYTES_RESERVE,
            body_grace: BODY_GRACE,
            body_rate: BODY_MIN_RATE,
        }
    }
}

/// The pools of connections that are still sending: one for each address they came in on (loopback, and the gateway address of
/// each crewmate that has a namespace), and on loopback one for each owner of the connection, the uid of the process that opened
/// it as the kernel says (`peer_uid`). A flood on one address cannot touch another, and a flood from one user cannot touch the
/// pool a call of another is read in: it competes with itself, and with the others only for what is left of the address's total.
struct Guard {
    sizes: Sizes,
    trust: parking_lot::Mutex<Option<Trust>>,
    /// `None`: trust is kept in memory only (tests).
    trust_file: Option<std::path::PathBuf>,
    addrs: parking_lot::Mutex<std::collections::HashMap<std::net::IpAddr, Addr>>,
}

/// What one address holds: the owners' pools, and what they share.
struct Addr {
    shared: Arc<Shared>,
    pools: std::collections::HashMap<Option<u32>, Arc<Reading>>,
}

impl Addr {
    fn new(s: &Sizes) -> Self {
        Self {
            shared: Arc::new(Shared {
                count: std::sync::atomic::AtomicUsize::new(0),
                hook_bytes: Arc::new(tokio::sync::Semaphore::new(s.hook_addr)),
                small_bytes: Arc::new(tokio::sync::Semaphore::new(s.small_addr)),
                webhook_bytes: Arc::new(tokio::sync::Semaphore::new(s.webhook_addr)),
                webhook_reserve: Arc::new(tokio::sync::Semaphore::new(s.webhook_reserve)),
            }),
            pools: std::collections::HashMap::new(),
        }
    }
}

/// What the pools of one address draw on together.
struct Shared {
    /// Connections in all the pools.
    count: std::sync::atomic::AtomicUsize,
    hook_bytes: Arc<tokio::sync::Semaphore>,
    small_bytes: Arc<tokio::sync::Semaphore>,
    webhook_bytes: Arc<tokio::sync::Semaphore>,
    webhook_reserve: Arc<tokio::sync::Semaphore>,
}

/// Owners an address may have pools for before the pools that are empty are let go (one per user that is sending; a pool
/// costs a few hundred bytes).
const PRUNE_OWNERS: usize = 64;

impl Guard {
    #[cfg(test)]
    fn new(
        cap: usize,
        wait: std::time::Duration,
        min_age: std::time::Duration,
        body_bytes: usize,
    ) -> Arc<Self> {
        Self::sized(Sizes {
            cap,
            wait,
            min_age,
            hook_owner: body_bytes,
            hook_addr: body_bytes,
            // The pool's own wait is the whole of what a body may take: no minimum rate (the tests that want one say so).
            body_grace: wait,
            ..Sizes::default()
        })
    }

    /// The pools hostd runs with, trusting whom the hostd in `dir` trusted before.
    fn production(dir: &Path) -> Arc<Self> {
        let file = dir.join(TRUST_FILE);
        // tree-access: hostd's own file in the hostd directory, which no crewmate can write.
        let trust = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        #[cfg(not(test))]
        let sizes = Sizes::default();
        // A test that holds bodies open while it works takes the clock out of them: a loaded machine must not cut them.
        #[cfg(test)]
        let sizes = if TEST_PATIENT.lock().contains(dir) {
            let wait = std::time::Duration::from_secs(600);
            Sizes {
                wait,
                body_grace: wait,
                ..Sizes::default()
            }
        } else {
            Sizes::default()
        };
        Arc::new(Self {
            sizes,
            trust: parking_lot::Mutex::new(trust),
            trust_file: Some(file),
            addrs: parking_lot::Mutex::new(std::collections::HashMap::new()),
        })
    }

    #[cfg(test)]
    fn sized(sizes: Sizes) -> Arc<Self> {
        Arc::new(Self {
            sizes,
            trust: parking_lot::Mutex::new(None),
            trust_file: None,
            addrs: parking_lot::Mutex::new(std::collections::HashMap::new()),
        })
    }

    /// A delivery from `owner` was accepted: see [`Trust`]. An unknown owner is never trusted.
    fn accepted_delivery(&self, owner: Option<u32>) {
        let Some(uid) = owner else { return };
        let mut trust = self.trust.lock();
        if trust.is_some_and(|t| t.uid != uid && t.fresh()) {
            return;
        }
        let new = Trust {
            uid,
            unix_secs: unix_now(),
        };
        // Written when it changes, or once a minute: deliveries come in bursts.
        let write = trust.is_none_or(|t| t.uid != uid || new.unix_secs >= t.unix_secs + 60);
        if !write {
            return;
        }
        *trust = Some(new);
        if let Some(file) = &self.trust_file
            && let Err(e) =
                paths::write_private(file, serde_json::json!(new).to_string().as_bytes())
        {
            // The reserve works until this hostd ends; the next one earns it again.
            // i18n-ignore: hostd log line
            eprintln!("hook server: cannot keep the webhook trust: {e}");
        }
    }

    /// A place for a connection that came in on `local`, opened by `owner` (`None`: not known, as for every connection on a
    /// system that cannot tell, and for one that is gone already); `None` when its pool is full of connections that are too
    /// young to be displaced.
    fn enter(&self, local: std::net::IpAddr, owner: Option<u32>) -> Option<Slot> {
        let s = &self.sizes;
        let trusted = self
            .trust
            .lock()
            .is_some_and(|t| owner == Some(t.uid) && t.fresh());
        let mut addrs = self.addrs.lock();
        let addr = addrs.entry(local).or_insert_with(|| Addr::new(s));
        if addr.pools.len() >= PRUNE_OWNERS {
            addr.pools.retain(|_, p| p.len() > 0);
        }
        let pool = addr
            .pools
            .entry(owner)
            .or_insert_with(|| Reading::new(s, owner, addr.shared.clone()))
            .clone();
        // The address is full: the owner with the most connections gives up its oldest (this one, when it is the one), so a
        // flood of one user is what is displaced and a newcomer of another is admitted.
        if addr.shared.count.load(std::sync::atomic::Ordering::Relaxed) >= s.total
            && pool.len() < pool.cap
            && !addr
                .pools
                .values()
                .max_by_key(|p| p.len())
                .is_some_and(|p| p.displace_oldest())
        {
            return None;
        }
        // The pools are locked until the slot is in: a pool that is let go meanwhile would take its slot with it.
        pool.enter().map(|mut slot| {
            slot.trusted = trusted;
            slot
        })
    }

    /// Connections held now, in every pool.
    #[cfg(test)]
    fn held(&self) -> usize {
        self.addrs
            .lock()
            .values()
            .map(|a| a.shared.count.load(std::sync::atomic::Ordering::Relaxed))
            .sum()
    }
}

/// The connections of one owner on one address that are still sending their request line, headers or body, oldest first. A
/// descriptor is held for each, and a user's processes can open as many as the limit allows and send nothing: past the cap
/// the oldest (if it is [`MIN_AGE`] old) is let go, and every one is let go after [`READ_WAIT`]. A real client is in here for
/// the milliseconds it takes to send one request; one that is answered (a prompt that waits for a phone, say) has left it.
struct Reading {
    cap: usize,
    wait: std::time::Duration,
    min_age: std::time::Duration,
    next: std::sync::atomic::AtomicU64,
    shared: Arc<Shared>,
    hook_bytes: Arc<tokio::sync::Semaphore>,
    small_bytes: Arc<tokio::sync::Semaphore>,
    webhook_bytes: Arc<tokio::sync::Semaphore>,
    body_grace: std::time::Duration,
    body_rate: usize,
    slots: parking_lot::Mutex<
        std::collections::BTreeMap<u64, (std::time::Instant, Arc<tokio::sync::Notify>)>,
    >,
}

/// Which budget a body is read against.
#[derive(Clone, Copy)]
enum Body {
    /// A hook call's, after its token was accepted.
    Hook,
    /// A GitHub delivery's: nobody has been authenticated.
    Webhook,
}

impl Reading {
    fn new(s: &Sizes, owner: Option<u32>, shared: Arc<Shared>) -> Arc<Self> {
        // Where the system never says who connected, one pool is everybody's: a cap on it protects nobody.
        let webhook = if owner.is_none() && !cfg!(target_os = "linux") {
            s.webhook_addr
        } else {
            s.webhook_owner
        };
        Arc::new(Self {
            cap: s.cap.max(1),
            wait: s.wait,
            min_age: s.min_age,
            next: std::sync::atomic::AtomicU64::new(0),
            shared,
            hook_bytes: Arc::new(tokio::sync::Semaphore::new(s.hook_owner)),
            small_bytes: Arc::new(tokio::sync::Semaphore::new(s.small_owner)),
            webhook_bytes: Arc::new(tokio::sync::Semaphore::new(webhook)),
            body_grace: s.body_grace,
            body_rate: s.body_rate.max(1),
            slots: parking_lot::Mutex::new(std::collections::BTreeMap::new()),
        })
    }

    fn len(&self) -> usize {
        self.slots.lock().len()
    }

    /// Let go of the oldest connection, unless it is younger than [`MIN_AGE`] (then so are all the others).
    fn displace_oldest(&self) -> bool {
        let mut slots = self.slots.lock();
        if slots
            .first_key_value()
            .is_none_or(|(_, (born, _))| born.elapsed() < self.min_age)
        {
            return false;
        }
        if let Some((_, (_, old))) = slots.pop_first() {
            old.notify_one();
            self.shared
                .count
                .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        }
        true
    }

    fn enter(self: Arc<Self>) -> Option<Slot> {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let displaced = Arc::new(tokio::sync::Notify::new());
        {
            let mut slots = self.slots.lock();
            while slots.len() >= self.cap {
                // Entries are in the order they came in: when the oldest is too young, so are all the others.
                if slots
                    .first_key_value()
                    .is_some_and(|(_, (born, _))| born.elapsed() < self.min_age)
                {
                    return None;
                }
                if let Some((_, (_, old))) = slots.pop_first() {
                    old.notify_one();
                    self.shared
                        .count
                        .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
            slots.insert(id, (std::time::Instant::now(), displaced.clone()));
            self.shared
                .count
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Some(Slot {
            pool: self,
            id,
            displaced,
            trusted: false,
        })
    }
}

struct Slot {
    pool: Arc<Reading>,
    id: u64,
    displaced: Arc<tokio::sync::Notify>,
    /// The connection is the trusted uid's: it may draw on the webhook reserve.
    trusted: bool,
}

impl Slot {
    /// `read`, unless it takes longer than the pool allows or the connection is displaced: `TimedOut` either way. A read that
    /// is complete wins over a displacement.
    async fn within<T>(
        &self,
        read: impl Future<Output = std::io::Result<T>>,
    ) -> std::io::Result<T> {
        tokio::select! {
            biased;
            r = tokio::time::timeout(self.pool.wait, read) => {
                r.unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
            }
            () = self.displaced.notified() => Err(std::io::ErrorKind::TimedOut.into()),
        }
    }

    /// The `len` bytes of a body, or `None` when the budget of `kind` has no room for them (see [`MAX_BODY_BYTES`],
    /// [`MAX_SMALL_BYTES`] and [`MAX_WEBHOOK_BYTES`]). A hook call's body over [`SMALL_BODY`] takes its announced length from the
    /// owner's share and the address's before it is read; every other body is charged for what has arrived, from the first byte,
    /// the buffer growing with it (to the next power of two). Either way the sender must keep up with [`BODY_MIN_RATE`] (after [`BODY_GRACE`]) and finish
    /// within the pool's `READ_WAIT`: `TimedOut` otherwise, or when the connection is displaced.
    async fn body(
        &self,
        r: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
        len: usize,
        kind: Body,
    ) -> std::io::Result<Option<Vec<u8>>> {
        let big = len > SMALL_BODY;
        let _announced = match kind {
            Body::Hook if big => {
                let n = u32::try_from(len).unwrap_or(u32::MAX);
                let (Ok(a), Ok(b)) = (
                    self.pool.hook_bytes.clone().try_acquire_many_owned(n),
                    self.pool
                        .shared
                        .hook_bytes
                        .clone()
                        .try_acquire_many_owned(n),
                ) else {
                    return Ok(None);
                };
                Some((a, b))
            }
            _ => None,
        };
        let mut charged: Vec<tokio::sync::OwnedSemaphorePermit> = Vec::new();
        let mut buf: Vec<u8> = Vec::new();
        let start = std::time::Instant::now();
        let end = start + self.pool.wait;
        while buf.len() < len {
            let credit =
                std::time::Duration::from_secs_f64(buf.len() as f64 / self.pool.body_rate as f64);
            let due = (start + self.pool.body_grace + credit).min(end);
            // What has arrived, looked at before it is taken: nothing is allocated or charged for what has not.
            let got = tokio::select! {
                biased;
                g = tokio::time::timeout_at(due.into(), r.fill_buf()) => {
                    g.unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))?
                }
                () = self.displaced.notified() => return Err(std::io::ErrorKind::TimedOut.into()),
            };
            let n = got.len().min(len - buf.len());
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            if buf.capacity() < buf.len() + n {
                // The buffer is a power of two (a KiB at the least, never past the announced length) and the growth is charged
                // before it is made, so what is charged is at least what is allocated and at most twice what has arrived, and a
                // connection that sends a byte costs a KiB, not more.
                let want = (buf.len() + n)
                    .next_power_of_two()
                    .max(MIN_BODY_BUFFER)
                    .min(len);
                let grow = want - buf.capacity();
                let n = u32::try_from(grow).unwrap_or(u32::MAX);
                let shared = &self.pool.shared;
                let budgets = match kind {
                    Body::Hook if big => None,
                    Body::Hook => Some((Some(&self.pool.small_bytes), &shared.small_bytes)),
                    Body::Webhook => Some((Some(&self.pool.webhook_bytes), &shared.webhook_bytes)),
                };
                // The trusted uid takes from its reserve first, then from the shared half like anybody.
                let reserved = (self.trusted && matches!(kind, Body::Webhook))
                    .then(|| {
                        shared
                            .webhook_reserve
                            .clone()
                            .try_acquire_many_owned(n)
                            .ok()
                    })
                    .flatten();
                if let Some(permit) = reserved {
                    charged.push(permit);
                } else if let Some((owner, addr)) = budgets {
                    let a = owner.map(|o| o.clone().try_acquire_many_owned(n));
                    let b = addr.clone().try_acquire_many_owned(n);
                    let (Ok(b), true) = (b, a.as_ref().is_none_or(Result::is_ok)) else {
                        return Ok(None);
                    };
                    charged.extend(a.and_then(Result::ok));
                    charged.push(b);
                }
                // `reserve_exact` counts from the length: the capacity is `want`, which is what was charged.
                buf.reserve_exact(want - buf.len());
            }
            buf.extend_from_slice(&got[..n]);
            r.consume(n);
        }
        Ok(Some(buf))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if self.pool.slots.lock().remove(&self.id).is_some() {
            self.pool
                .shared
                .count
                .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The hostd directories whose hook server never cuts a body for being slow.
#[cfg(test)]
pub(crate) static TEST_PATIENT: std::sync::LazyLock<
    parking_lot::Mutex<std::collections::HashSet<std::path::PathBuf>>,
> = std::sync::LazyLock::new(Default::default);

#[cfg(test)]
pub(crate) static TEST_PEER_UIDS: std::sync::LazyLock<
    parking_lot::Mutex<std::collections::HashMap<u16, u32>>,
> = std::sync::LazyLock::new(Default::default);

/// The uid of the process that opened a connection on loopback, as the kernel says: `NETLINK_SOCK_DIAG` for the connection's
/// own 4-tuple, in hostd's own network namespace (the client's end is a socket of this namespace, whoever made it), so what it
/// costs does not depend on how many sockets exist. `None` where the kernel cannot say (not Linux, no `tcp_diag`) or the
/// connection is gone already: its pool is then the one of the connections of unknown owner.
fn peer_uid(peer: std::net::SocketAddr, local: std::net::SocketAddr) -> Option<u32> {
    // A test cannot open a connection as another user: it says which port is whose.
    #[cfg(test)]
    if let Some(uid) = TEST_PEER_UIDS.lock().get(&peer.port()) {
        return Some(*uid);
    }
    let (std::net::SocketAddr::V4(client), std::net::SocketAddr::V4(server)) = (peer, local) else {
        return None;
    };
    atlas_core::sock_diag::established_tcp4(client, server, OWNER_WAIT)
        .ok()
        .flatten()
        .map(|o| o.uid)
}

/// How long the kernel may take to say who owns a connection: it answers from its hash of sockets at once, the bound is for a
/// task that must not wait.
const OWNER_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// Write the endpoint files of this hostd again: the global one and one for each live task (what its agents read). A successor
/// that took over rewrote them with its own port, and failed before it confirmed.
#[cfg(unix)]
pub(crate) fn republish(dir: &Path, hub: &AgentHub) -> std::io::Result<()> {
    let (port, token) = (*hub.port.lock(), hub.token.lock().clone());
    write_endpoint(dir, port, &token)
}

fn write_endpoint(dir: &Path, port: u16, token: &str) -> std::io::Result<()> {
    paths::write_private(
        &paths::hook_endpoint(dir),
        format!("ATLAS_HOOK_PORT={port}\nATLAS_HOOK_TOKEN={token}\n").as_bytes(),
    )
}

/// A delay before the hook server of the daemon in this directory binds, so a test can show that nothing
/// starts an agent before the endpoint it reports to is published. Keyed by directory: daemons of other
/// tests running at the same time are not slowed.
#[cfg(test)]
pub(crate) static TEST_DELAY_START: parking_lot::Mutex<
    Option<(std::path::PathBuf, std::time::Duration)>,
> = parking_lot::Mutex::new(None);

/// Bind the hook server, publish its endpoint file and serve until the process exits.
/// `mobile` says whether a connected phone may answer a permission prompt.
/// `crew_hub` is an optional weak reference to the full `Hub`; when present, crewmate routes
/// (`/crew/…`) are handled without going through the agent hub.
pub(crate) async fn start(
    dir: &Path,
    hub: Arc<AgentHub>,
    mobile: Arc<crate::mobile::Mobile>,
    crew_hub: Option<std::sync::Weak<crate::server::Hub>>,
    fixed_port: Option<u16>,
) -> std::io::Result<()> {
    #[cfg(test)]
    let delay = TEST_DELAY_START
        .lock()
        .clone()
        .filter(|(d, _)| d == dir)
        .map(|(_, t)| t);
    #[cfg(test)]
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    let listener = bind_loopback(fixed_port).await?;
    let port = listener.local_addr()?.port();
    let token = atlas_core::sys::random_hex(24)?;
    *hub.port.lock() = port;
    hub.token.lock().clone_from(&token);
    write_endpoint(dir, port, &token)?;
    let (agents, token2, crew_hub2) = (hub.clone(), token.clone(), crew_hub.clone());
    let reading = Guard::production(dir);
    let handle: Accept = Arc::new(move |stream| {
        let Ok(peer) = stream.peer_addr() else {
            return;
        };
        let (token, hub, mobile, bh, reading) = (
            token.clone(),
            hub.clone(),
            mobile.clone(),
            crew_hub.clone(),
            reading.clone(),
        );
        tokio::spawn(async move {
            let _ = serve(stream, peer, &hub, &mobile, &token, bh, &reading).await;
        });
    });
    // The listeners on a crewmate's own address (`crew::gateway`) are served by this very server.
    set_accept(handle.clone());
    let serving = accept_loop(listener, handle.clone());
    if let Some(want) = fixed_port.filter(|p| *p != 0 && *p != port) {
        tokio::spawn(move_to(
            want,
            serving,
            handle,
            dir.to_path_buf(),
            agents,
            token2,
            crew_hub2,
        ));
    }
    Ok(())
}

type Accept = Arc<dyn Fn(TcpStream) + Send + Sync>;

/// How a connection is served: set by [`start`], used by the listeners on the crewmates' gateway addresses.
#[cfg(not(test))]
static ACCEPT: parking_lot::Mutex<Option<Accept>> = parking_lot::Mutex::new(None);
/// Tests run many hostds in one process: each sees the handler its own runtime set.
#[cfg(test)]
static ACCEPT: crate::crew::test_scope::PerRuntime<Accept> =
    crate::crew::test_scope::PerRuntime::new();

fn set_accept(handle: Accept) {
    #[cfg(not(test))]
    {
        *ACCEPT.lock() = Some(handle);
    }
    #[cfg(test)]
    ACCEPT.set(Some(handle));
}

fn current_accept() -> Option<Accept> {
    #[cfg(not(test))]
    {
        ACCEPT.lock().clone()
    }
    #[cfg(test)]
    {
        ACCEPT.get()
    }
}

/// Serve a connection that came in on another listener (a crewmate's gateway address) as the hook server does its own.
/// Dropped when the hook server has not started: a crewmate cannot report to a hostd that is not listening yet.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn accept_extra(stream: TcpStream) {
    let handle = current_accept();
    if let Some(h) = handle {
        h(stream);
    }
}

async fn serve(
    stream: TcpStream,
    peer: std::net::SocketAddr,
    hub: &AgentHub,
    mobile: &crate::mobile::Mobile,
    token: &str,
    crew_hub: Option<std::sync::Weak<crate::server::Hub>>,
    reading: &Guard,
) -> std::io::Result<()> {
    // Not loopback: the connection came in on a crewmate's gateway address.
    let via = match stream.local_addr()?.ip() {
        std::net::IpAddr::V4(a) if !a.is_loopback() => Some(a),
        std::net::IpAddr::V6(_) => Some(std::net::Ipv4Addr::UNSPECIFIED),
        _ => None,
    };
    let local = stream.local_addr()?;
    let (r, mut w) = stream.into_split();
    let mut r = BufReader::new(r);
    // On loopback the pool is the one of the user that opened the connection; on a crewmate's gateway address it is that
    // crewmate's (the address says which).
    let owner = if via.is_none() {
        peer_uid(peer, local)
    } else {
        None
    };
    let Some(slot) = reading.enter(local.ip(), owner) else {
        return Ok(());
    };
    let Head {
        method,
        path,
        len,
        tok,
        signature,
        delivery,
        event,
        atlas_delivery,
        idempotency_key,
    } = slot.within(read_head(&mut r)).await?;
    if path == crate::crew::store::GITHUB_WEBHOOK_PATH {
        let (status, body) = github_webhook(
            &method,
            len,
            &mut r,
            [signature, delivery, event],
            crew_hub.as_ref(),
            &slot,
        )
        .await?;
        drop(slot);
        if status.starts_with("202") {
            reading.accepted_delivery(owner);
        }
        return respond(&mut w, status, &body).await;
    }
    let caller = caller_of(&tok, token, crew_hub.as_ref());
    // Counted from here, before the body is read, until the reply is written (`_held` drops at the end of `serve`).
    let (mut _held, mut over) = match (method == "POST" && len <= MAX_BODY)
        .then(|| caller.as_ref().and_then(counted))
        .flatten()
    {
        Some(crewmate) => match Hold::of(crewmate, len).and_then(|mut h| {
            // A task's own token says which task makes the call: it is that task's call from the start.
            if let Some(Caller::Task { task, .. }) = &caller {
                h.bind_task(task)?;
            }
            Ok(h)
        }) {
            Ok(h) => (Some(h), None),
            Err(reason) => (None, Some(reason)),
        },
        None => (None, None),
    };
    // A crewmate's own token (an isolated crewmate) says nothing of the task: the kernel does. Asked before the body is read, so
    // that what the call holds from here on is counted for the task that made it, and not for the crewmate alone (one task
    // sending bare heads would otherwise take every place of its siblings): a call the kernel cannot attribute to a task is
    // counted in a share of its own, the size of a task's.
    let mut looked = None;
    if over.is_none()
        && let (Some(Caller::Crewmate(id)), Some(held)) = (&caller, _held.as_mut())
        && let Some(hub) = crew_hub.as_ref().and_then(|w| w.upgrade())
    {
        let found = hub.crew.hook_binding.lookup(&hub, id, peer, local).await;
        over = match found.task() {
            Some(task) => held.bind_task(task.unwrap_or(UNATTRIBUTED)).err(),
            None => None,
        };
        looked = Some(found);
    }
    // Refused from the head alone: the body, if the client sends one, is still unread when the answer is written.
    let refused = if method.as_str() != "POST" {
        Some(("405 Method Not Allowed", String::new()))
    } else if caller.is_none() {
        Some(("401 Unauthorized", String::new()))
    } else if len > MAX_BODY {
        Some(("413 Payload Too Large", String::new()))
    } else {
        over.map(too_many_calls)
    };
    if let Some((status, body)) = refused {
        respond(&mut w, status, &body).await?;
        linger(&mut w, &mut r, &slot, len).await;
        return Ok(());
    }
    let (status, body) = {
        let Some(body_bytes) = slot.body(&mut r, len, Body::Hook).await? else {
            respond(&mut w, "503 Service Unavailable", "").await?;
            linger(&mut w, &mut r, &slot, len).await;
            return Ok(());
        };
        // Everything the client sends has arrived: from here it may wait as long as its prompt does.
        drop(slot);
        // What it will hold once parsed is charged before it is parsed: a body that does not fit is dropped as it is.
        if let Some(h) = _held.as_mut()
            && let Err(reason) = h.charge(parsed_cost(&body_bytes))
        {
            let (status, body) = too_many_calls(reason);
            return respond(&mut w, status, &body).await;
        }
        // A crewmate's own token opens its own routes only. Webhook payloads are not JSON, so a body that
        // does not parse is `Null` here (and every rule that needs a field then refuses it).
        let parsed = serde_json::from_slice::<Value>(&body_bytes).ok();
        // Parsed once for the whole request, and the bytes let go before anything waits: only a webhook trigger reads its
        // text again.
        let raw = crate::crew::triggers::webhook::parse_webhook_path(&path)
            .is_some()
            .then_some(body_bytes);
        let valid = parsed.is_some();
        let mut parsed = parsed.unwrap_or(Value::Null);
        let verdict = caller.as_ref().map_or(Verdict::Forbidden, |c| {
            let impostor = matches!(c, Caller::Global)
                && speaks_as_a_crewmate(&path, &parsed)
                && crew_hub
                    .as_ref()
                    .and_then(|w| w.upgrade())
                    .is_some_and(|h| !h.crew_host);
            if !impostor && via_gateway_ok(via, c, gateway_of(c, crew_hub.as_ref())) {
                authorize(c, &path, &parsed)
            } else {
                Verdict::Forbidden
            }
        });
        let bound = if verdict == Verdict::Forbidden {
            None
        } else {
            bind_request(caller.as_ref(), looked, crew_hub.as_ref(), &path, &parsed).await
        };
        if bound.is_none() {
            ("403 Forbidden", String::new())
        } else if path.starts_with("/crew/")
            || path.starts_with(crate::crew::triggers::webhook::LEGACY_PREFIX)
        {
            if let Some(bh) = crew_hub.as_ref().and_then(|w| w.upgrade()) {
                let webhook_delivery = atlas_delivery.or(idempotency_key);
                route_crew(
                    &bh,
                    &path,
                    webhook_delivery.as_deref(),
                    raw.as_deref().unwrap_or_default(),
                    &parsed,
                    bound == Some(true)
                        // A task's own token names this task and no other (`authorize`): enough for what `mail` tells it.
                        || (matches!(caller, Some(Caller::Task { .. }))
                            && path.rsplit('/').next().is_some_and(|sub| {
                                sub.starts_with("atlas_agent") || sub.starts_with("atlas_channel")
                            })),
                )
                .await
            } else {
                ("503 Service Unavailable", String::new())
            }
        } else if !valid {
            ("400 Bad Request", String::new())
        } else {
            let v = &mut parsed;
            if let Some(c) = &caller {
                scrub(c, v);
            }
            match crew_decision(crew_hub.as_ref(), &path, v, mobile.can_approve()).await {
                Some(reply) => reply,
                None => {
                    // A crewmate's tool call goes into its journal before the hook is answered, so the
                    // call is on disk before the agent runs it (`crew::journal`).
                    if let Some(h) = crew_hub.as_ref().and_then(|w| w.upgrade()) {
                        crate::crew::journal::feed::hook(&h, &path, v);
                    }
                    route(hub, mobile.can_approve(), &path, v).await
                }
            }
        }
    };
    respond(&mut w, status, &body).await
}

/// After an answer written before the body was read (a refusal): the client may still be sending it. Shut the write side (the
/// answer is whole) and take in what comes, up to `len` bytes (no more than [`MAX_BODY`]), for at most [`LINGER`], while the
/// connection keeps its place in the pool (a displaced one stops at once). Nothing is kept: the bytes go to a sink.
async fn linger(
    w: &mut tokio::net::tcp::OwnedWriteHalf,
    r: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    slot: &Slot,
    len: usize,
) {
    if w.shutdown().await.is_err() {
        return;
    }
    let mut rest = r.take(len.min(MAX_BODY) as u64);
    let mut sink = tokio::io::sink();
    tokio::select! {
        biased;
        _ = tokio::time::timeout(LINGER, tokio::io::copy(&mut rest, &mut sink)) => {}
        () = slot.displaced.notified() => {}
    }
}

/// A request's line and the headers that matter here.
struct Head {
    method: String,
    path: String,
    len: usize,
    tok: String,
    signature: Option<String>,
    delivery: Option<String>,
    event: Option<String>,
    /// A webhook trigger's own delivery id: `X-Atlas-Delivery`, else `Idempotency-Key`.
    atlas_delivery: Option<String>,
    idempotency_key: Option<String>,
}

/// Read the request line and the headers, at most [`MAX_HEAD`] bytes of them.
async fn read_head(r: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> std::io::Result<Head> {
    let mut r = r.take(MAX_HEAD);
    let mut line = String::new();
    r.read_line(&mut line).await?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    // A query string names nothing here (the pane is in the body): the route is the path.
    let path = parts
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .to_string();
    let mut head = Head {
        method,
        path,
        len: 0,
        tok: String::new(),
        signature: None,
        delivery: None,
        event: None,
        atlas_delivery: None,
        idempotency_key: None,
    };
    loop {
        line.clear();
        if r.read_line(&mut line).await? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => head.len = v.parse().unwrap_or(0),
                "x-atlas-hook-token" => head.tok = v.to_string(),
                "x-hub-signature-256" => head.signature = Some(v.to_string()),
                "x-github-delivery" => head.delivery = Some(v.to_string()),
                "x-github-event" => head.event = Some(v.to_string()),
                "x-atlas-delivery" => head.atlas_delivery = Some(v.to_string()),
                "idempotency-key" => head.idempotency_key = Some(v.to_string()),
                _ => {}
            }
        }
    }
    if r.limit() == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the request head is too large",
        ));
    }
    Ok(head)
}

async fn respond(
    w: &mut tokio::net::tcp::OwnedWriteHalf,
    status: &str,
    body: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    w.write_all(resp.as_bytes()).await
}

/// `POST /github/webhook`: read the raw body (bounded, with a deadline: nobody has been authenticated yet) and hand
/// it to `crew::triggers::github_hook::receive`, which checks the signature before anything else.
/// `headers` are `[X-Hub-Signature-256, X-GitHub-Delivery, X-GitHub-Event]`.
async fn github_webhook(
    method: &str,
    len: usize,
    r: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    headers: [Option<String>; 3],
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
    slot: &Slot,
) -> std::io::Result<(&'static str, String)> {
    if method != "POST" {
        return Ok(("405 Method Not Allowed", String::new()));
    }
    let Some(hub) = crew_hub.and_then(|w| w.upgrade()) else {
        return Ok(("503 Service Unavailable", String::new()));
    };
    if len > GITHUB_MAX_BODY {
        return Ok(("413 Payload Too Large", String::new()));
    }
    let raw = match slot.body(r, len, Body::Webhook).await {
        Ok(Some(raw)) => raw,
        Ok(None) => return Ok(("503 Service Unavailable", String::new())),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Ok(("408 Request Timeout", String::new()));
        }
        Err(e) => return Err(e),
    };
    let [signature, delivery, event] = &headers;
    Ok(crate::crew::triggers::github_hook::receive(
        &hub,
        crate::crew::triggers::github_hook::Headers {
            signature: signature.as_deref(),
            delivery: delivery.as_deref(),
            event: event.as_deref(),
        },
        &raw,
    )
    .await)
}

/// The gateway address of the crewmate a token belongs to, when it runs in a namespace.
fn gateway_of(
    caller: &Caller,
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
) -> Option<std::net::Ipv4Addr> {
    let Caller::Crewmate(id) = caller else {
        return None;
    };
    let hub = crew_hub?.upgrade()?;
    let iso = hub.crew.store.isolated(id)?;
    hub.crew.gateways.addr(&iso.user)
}

/// How a request of an isolated crewmate's token stands with the binding (#951, see `crew::hook_binding`): `None` when it
/// is refused because the process that made it is not the live task its pane key names (audited with its reason),
/// else `Some(bound)`, `bound` being whether the kernel said which task made it. The global token is never bound (hostd's
/// own agents, the desktop's, a terminal's `atlas hook`).
async fn bind_request(
    caller: Option<&Caller>,
    looked: Option<crate::crew::hook_binding::Lookup>,
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
    path: &str,
    body: &Value,
) -> Option<bool> {
    let (Some(Caller::Crewmate(id)), Some(lookup)) = (caller, looked) else {
        return Some(false);
    };
    let Some(hub) = crew_hub.and_then(|w| w.upgrade()) else {
        return Some(false);
    };
    // A crewmate's agent always sends one JSON object. Anything else (bytes that are not UTF-8, truncated JSON, `null`, a
    // list) has no claim to compare, so it is refused here, before anything reads it another way (#951, F1).
    if !body.is_object() {
        hub.crew.audit.record(
            Some(id),
            "hook_refused",
            serde_json::json!({
                "code": crate::crew::hook_binding::CODE_REFUSED,
                "reason": "unparsable_body",
                "route": path,
                "claimed": Value::Null,
            }),
        );
        return None;
    }
    let claim = super::hook_auth::claim_of(id, body);
    // The lookup was made as the call was admitted and the call may have waited for its body since: the task it found must be
    // live now (a process of a task that ended meanwhile is a leftover).
    let task = lookup.task().flatten().map(str::to_string);
    let verdict = match (lookup.verdict(claim), task) {
        (crate::crew::hook_binding::Verdict::Serve { bound: true }, Some(task))
            if !hub
                .crew
                .store
                .task(id, &task)
                .is_some_and(|t| is_live(t.state)) =>
        {
            crate::crew::hook_binding::Verdict::Refuse(
                crate::agents::hook_auth::Refusal::NoLiveTask
                    .code()
                    .to_string(),
            )
        }
        (v, _) => v,
    };
    match verdict {
        crate::crew::hook_binding::Verdict::Serve { bound } => Some(bound),
        crate::crew::hook_binding::Verdict::Refuse(why) => {
            hub.crew.audit.record(
                Some(id),
                "hook_refused",
                serde_json::json!({
                    "code": crate::crew::hook_binding::CODE_REFUSED,
                    "reason": why,
                    "route": path,
                    "claimed": match claim {
                        super::hook_auth::Claim::Task(t) => Value::String(t.to_string()),
                        _ => Value::Null,
                    },
                }),
            );
            None
        }
    }
}

/// Who a presented token is: the global one, a crewmate's own, or nobody (`None`: 401). Compared without
/// stopping at the first different byte.
fn caller_of(
    presented: &str,
    global: &str,
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
) -> Option<Caller> {
    use crate::crew::store::constant_time_eq;
    if constant_time_eq(presented.as_bytes(), global.as_bytes()) {
        return Some(Caller::Global);
    }
    let hub = crew_hub?.upgrade()?;
    // A task's own token (a crewmate that is not its own Linux user): good while the task is live. `finish_task` revokes
    // it; the store's word is checked too, as a cancel stores the end before the agent is gone (#1091).
    if let Some((crewmate, task)) = hub.crew.task_hooks.resolve(presented) {
        return hub
            .crew
            .store
            .task(&crewmate, &task)
            .is_some_and(|t| is_live(t.state))
            .then_some(Caller::Task { crewmate, task });
    }
    hub.crew
        .store
        .crewmate_of_hook_token(presented)
        .map(Caller::Crewmate)
}

/// A crewmate pane's permission prompt (`POST /hook/<agent>/decision`): decided by hostd, not held for any
/// phone that happens to be there: the rails, the crewmate's mode and the task's grants first, a person after
/// (`crew::approval`). `None` for every other request, which `route` answers.
async fn crew_decision(
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
    path: &str,
    v: &Value,
    can_approve: bool,
) -> Option<(&'static str, String)> {
    let agent = path.strip_prefix("/hook/")?.strip_suffix("/decision")?;
    if agent.is_empty() || agent.contains('/') {
        return None;
    }
    let pane = v["pane_key"]
        .as_str()
        .filter(|p| crate::crew::pane::is_crewmate_pane(p))?;
    let hub = crew_hub?.upgrade()?;
    let turn = v["turn"].as_str();
    let reply =
        crate::crew::approval::decide(&hub, agent, pane, turn, &v["payload"], can_approve).await;
    Some(("200 OK", reply.body()))
}

async fn route(hub: &AgentHub, can_approve: bool, path: &str, v: &Value) -> (&'static str, String) {
    let Some(rest) = path.strip_prefix("/hook/") else {
        return ("404 Not Found", String::new());
    };
    let (agent, decision) = match rest.strip_suffix("/decision") {
        Some(a) => (a, true),
        None => (rest, false),
    };
    if agent.is_empty() || agent.contains('/') {
        return ("404 Not Found", String::new());
    }
    if !decision {
        return match hub
            .apply(agent, v)
            .and_then(|(pane, _)| hub.mail_for(&pane, agent, v))
        {
            Some(mail) => ("200 OK", serde_json::json!({ "mail": mail }).to_string()),
            None => ("204 No Content", String::new()),
        };
    }
    // Permission prompt: block until a phone answers (or `DECISION_WAIT`). Hooks without a
    // pane key cannot be routed to a tab, so they get no remote answer.
    let answer = match v["pane_key"].as_str() {
        Some(pane) => {
            let wait = if crate::crew::pane::is_crewmate_pane(pane) {
                CREWMATE_DECISION_WAIT
            } else {
                DECISION_WAIT
            };
            hub.ask(pane, agent, &v["payload"], wait, can_approve).await
        }
        None => None,
    };
    ("200 OK", decision_body(answer))
}

/// Route a crewmate-specific request (path under `/crew/`, or a pre-rename `/bots/` webhook).
///
/// Handles:
/// - `POST /crew/<id>/hook/<token>`  — webhook trigger (`webhook::parse_webhook_path` owns the shape; the optional
///   `X-Atlas-Delivery` / `Idempotency-Key` header makes a retry a no-op)
/// - `POST /crew/<id>/ask`           — ask_user call from an engine; blocks until answered
/// - `POST /crew/<id>/set_profile`   — update crewmate name/role from within a task
/// - `POST /crew/<id>/capture`       — the capture tool: real-browser screenshots, attached to the task
/// - `POST /crew/<id>/locate`        — the locate tool: route, component and selector of a screenshot region
/// - `POST /crew/<id>/ui_gate`       — the ui_gate tool: plan per change, rerun failures, regressions
/// - `POST /crew/<id>/set_ui`        — the agent marks its task as a UI task (needs captures to be done)
/// - `POST /crew/<id>/delegate`      — the delegate tool: hand work to another crewmate (`crew::delegation`)
/// - `POST /crew/<id>/task_status`   — the task_status tool: how a task the crewmate delegated (or its own) stands
/// - `POST /crew/<id>/my_tasks`      — the my_tasks tool: what the crewmate delegated
/// - `POST /crew/<id>/my_limits`     — the my_limits tool: what the task may use (`crew::resources`)
/// - `POST /crew/<id>/knowledge_add|knowledge_search|knowledge_retract` — the organization-memory tools (`crew::knowledge`)
/// - `POST /crew/<id>/dev`           — may the task's agent call a project tool (`atlas_start_service`...)? Answers with the
///   work tree to run it in (`crew::devenv`), or the reason it may not
/// - `POST /crew/<id>/gate`          — the gate tool: start the profile's gate through the heavy queue and answer the result, or the
///   run id of a run that outlives the tool-call wait (`crew::devenv::gate`)
/// - `POST /crew/<id>/gate_status`   — the gate_status tool: how a gate run stands, optionally waiting for it
/// - `POST /crew/<id>/git_credential` — the git credential helper: an installation token for one git operation
/// - `POST /crew/<id>/secret`         — a secret as a lease for one operation (`crew::secrets`)
/// - `POST /crew/<id>/secrets`        — the secrets the task may use, by name (the `secrets` tool): never a value
async fn route_crew(
    hub: &Arc<crate::server::Hub>,
    path: &str,
    webhook_delivery: Option<&str>,
    raw: &[u8],
    v: &Value,
    bound: bool,
) -> (&'static str, String) {
    if let Some((crewmate_id, token)) = crate::crew::triggers::webhook::parse_webhook_path(path) {
        // A webhook's payload is the outsider's text, not JSON of ours: the one place the raw bytes are read as text.
        return crate::crew::triggers::webhook::handle(
            hub,
            &crewmate_id,
            &token,
            webhook_delivery,
            &String::from_utf8_lossy(raw),
        );
    }
    let Some((crewmate_id, subpath)) = path
        .strip_prefix("/crew/")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(id, _)| !id.is_empty())
    else {
        return ("404 Not Found", String::new());
    };
    // `v` is the body parsed once for the whole request (the binding decided on this same value): no handler reads the
    // bytes again, so no byte sequence can make two parsers disagree about the pane key (#951, F1 of the review).
    // The grants of the registry (`crew::capability`): a tool revoked for this crewmate is refused at its route, so an
    // agent that posts the route with its own token meets the same answer as one that calls the tool.
    if let Some(refused) = crate::crew::capability::guard(hub, crewmate_id, subpath, v) {
        return refused;
    }
    match subpath {
        "ask" => handle_ask(hub, crewmate_id, v).await,
        "set_profile" => handle_set_profile(hub, crewmate_id, v),
        "capture" => handle_capture(hub, crewmate_id, v).await,
        "locate" => handle_locate(hub, crewmate_id, v).await,
        "ui_gate" => handle_ui_gate(hub, crewmate_id, v).await,
        "set_ui" => handle_set_ui(hub, crewmate_id, v),
        "delegate" => tool_reply(crate::crew::delegation::delegate(hub, crewmate_id, v)),
        "task_status" => tool_reply(crate::crew::delegation::task_status(hub, crewmate_id, v)),
        "my_tasks" => tool_reply(crate::crew::delegation::my_tasks(hub, crewmate_id, v)),
        "atlas_agents"
        | "atlas_agent_send"
        | "atlas_channels"
        | "atlas_channel_read"
        | "atlas_channel_send"
        | "atlas_channel_create"
        | "atlas_channel_leave" => agents_tool(hub, crewmate_id, subpath, v, bound),
        "my_limits" => tool_reply(crate::crew::resources::my_limits(hub, crewmate_id, v)),
        "capabilities" => match hub.crew.store.load_crewmate(crewmate_id) {
            Ok(c) => (
                "200 OK",
                crate::crew::capability::agent_view(hub, &c).to_string(),
            ),
            Err(_) => ("404 Not Found", String::new()),
        },
        "knowledge_add" => tool_reply(crate::crew::knowledge::agent::add(
            hub,
            crewmate_id,
            v,
            bound,
        )),
        "knowledge_search" => tool_reply(crate::crew::knowledge::agent::search(
            hub,
            crewmate_id,
            v,
            bound,
        )),
        "knowledge_retract" => tool_reply(crate::crew::knowledge::agent::retract(
            hub,
            crewmate_id,
            v,
            bound,
        )),
        "dev" => handle_dev(hub, crewmate_id, v),
        "gate" => handle_gate(hub, crewmate_id, v, false).await,
        "gate_status" => handle_gate(hub, crewmate_id, v, true).await,
        "git_credential" => crate::crew::github::app::credential_reply(hub, crewmate_id, v).await,
        "secret" => crate::crew::secrets::route::reply(hub, crewmate_id, v).await,
        "secrets" => crate::crew::secrets::route::list(hub, crewmate_id, v),
        "containers_needed" => {
            crate::crew::containers::needed(hub, crewmate_id, v);
            ("200 OK", "{}".to_string())
        }
        "gate_ready" => handle_gate_ready(hub, crewmate_id, v),
        _ => ("404 Not Found", String::new()),
    }
}

/// The tools of a crewmate about other agents (`crate::mail::crewmates`).
fn agents_tool(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    tool: &str,
    v: &Value,
    bound: bool,
) -> (&'static str, String) {
    use crate::mail::crewmates;
    tool_reply(match tool {
        "atlas_agents" => crewmates::route(hub, crewmate_id, v, false, bound),
        "atlas_agent_send" => crewmates::route(hub, crewmate_id, v, true, bound),
        _ => crewmates::channel_route(hub, crewmate_id, v, tool, bound),
    })
}

/// Handle `POST /crew/<id>/gate_ready`: the engine's hooks (codex) or plugin (opencode) of this turn are running, so
/// the tripwire of `crew::approval` need not end the turn for a call it sees. `204` when the pane is a task of this
/// crewmate, else the `422` of any tool route.
fn handle_gate_ready(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    match task_of_pane(hub, crewmate_id, v, "gate_ready") {
        Ok(_) => {
            // Taken once per turn and only with the turn's nonce (`approval::State::gate_ready`): a refused report is not told apart.
            hub.crew.approvals.gate_ready(
                v["pane_key"].as_str().unwrap_or_default(),
                v["nonce"].as_str().unwrap_or_default(),
            );
            ("204 No Content", String::new())
        }
        Err(e) => e,
    }
}

/// The task a crewmate's tool call belongs to (the pane key names it), or the `422` body that says
/// only a task can call `tool`. The pane key is the crewmate's own word: the task must be one this
/// crewmate has in the store, and a plain name (hostd builds folders from it), never a path.
fn task_of_pane(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &Value,
    tool: &str,
) -> Result<String, (&'static str, String)> {
    task_of_pane_where(hub, crewmate_id, v, tool, is_live)
}

/// [`task_of_pane`] for a task in any state that has `ok`: `gate_status` reports a run the task started after its turn
/// ended (a read of the task's own run, nothing a leftover could rewrite), so it answers for a `done` task too.
fn task_of_pane_where(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &Value,
    tool: &str,
    ok: fn(crate::crew::store::TaskState) -> bool,
) -> Result<String, (&'static str, String)> {
    v["pane_key"]
        .as_str()
        .and_then(|p| crate::crew::pane::task_id(p, crewmate_id))
        .filter(|t| {
            hub.crew
                .store
                .task(crewmate_id, t)
                .is_some_and(|t| ok(t.state))
        })
        .map(str::to_string)
        .ok_or_else(|| {
            (
                "422 Unprocessable Entity",
                serde_json::json!({"error": format!("{tool}: only a crewmate's task can call it (no task pane)")})
                    .to_string(),
            )
        })
}

/// Whether a task in `state` may call the agent's tools: its agent runs or waits for an answer. An ended task has none,
/// so a pane key that names one is a leftover's (#951), on every platform.
pub(crate) fn is_live(state: crate::crew::store::TaskState) -> bool {
    use crate::crew::store::TaskState::{Running, WaitingAction};
    matches!(state, Running | WaitingAction)
}

/// `200` with the tool's answer, or `422 {"error": …}` with what the agent must read.
fn tool_reply(r: Result<Value, String>) -> (&'static str, String) {
    match r {
        Ok(r) => ("200 OK", r.to_string()),
        Err(e) => (
            "422 Unprocessable Entity",
            serde_json::json!({ "error": e }).to_string(),
        ),
    }
}

/// Handle `POST /crew/<id>/capture`: run the capture for the crewmate's current task (the pane key
/// names it). Answers `200` with the combinations visited, or `422 {"error": …}` with what the agent
/// must read: a bad request, no browsers installed, a missing combination.
async fn handle_capture(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let task_id = match task_of_pane(hub, crewmate_id, v, "capture") {
        Ok(t) => t,
        Err(e) => return e,
    };
    // The tree the agent works in: its screenshots are copied there for it to open.
    let work = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .ok()
        .map(|c| crate::crew::approval::work_dir_of(hub, &c, Some(&task_id)));
    let answer = crate::crew::capture::handle_with(
        &hub.crew.dir,
        &hub.crew.store,
        crewmate_id,
        &task_id,
        &v["args"],
        Some(hub.crew.audit.clone()),
        work.as_deref(),
    )
    .await;
    crate::crew::run_events::pictured(hub, crewmate_id, &task_id, v["args"]["url"].as_str());
    tool_reply(answer)
}

/// Handle `POST /crew/<id>/dev`: `{pane_key, tool, args}`. `200 {root, offset}` when the task's profile lets its agent
/// call `tool` (the root is the task's own work tree, never one the agent names), `422 {"error": reason}` otherwise.
fn handle_dev(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let task_id = match task_of_pane(hub, crewmate_id, v, "dev") {
        Ok(t) => t,
        Err(e) => return e,
    };
    let tool = v["tool"].as_str().unwrap_or_default();
    tool_reply(
        hub.crew
            .devenv
            .authorize(hub, crewmate_id, &task_id, tool, &v["args"]),
    )
}

/// Handle `POST /crew/<id>/gate` and `/gate_status`: `{pane_key, args}`. The gate of the crewmate's task runs through the
/// heavy queue and goes on in hostd whatever the agent does; the answer is its result, or `{run_id, state: "running"}`.
async fn handle_gate(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
    status: bool,
) -> (&'static str, String) {
    let tool = if status { "gate_status" } else { "gate" };
    let task_id = match task_of_pane_where(
        hub,
        crewmate_id,
        v,
        tool,
        if status { |_| true } else { is_live },
    ) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let args = &v["args"];
    tool_reply(if status {
        crate::crew::devenv::gate::status(hub, crewmate_id, &task_id, args).await
    } else {
        crate::crew::devenv::gate::call(hub, crewmate_id, &task_id, args).await
    })
}

/// Handle `POST /crew/<id>/ui_gate`: plan, capture, rerun failures or register a regression for the
/// crewmate's current task. Same answers as `capture`.
async fn handle_ui_gate(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let task_id = match task_of_pane(hub, crewmate_id, v, "ui_gate") {
        Ok(t) => t,
        Err(e) => return e,
    };
    let answer = crate::crew::uigate::handle_with(
        &hub.crew.dir,
        &hub.crew.store,
        crewmate_id,
        &task_id,
        &v["args"],
        Some(hub.crew.audit.clone()),
    )
    .await;
    crate::crew::run_events::pictured(hub, crewmate_id, &task_id, v["args"]["url"].as_str());
    tool_reply(answer)
}

/// Handle `POST /crew/<id>/set_ui`: the agent marks its own task as a UI task (`Task.ui`), so it only
/// ends `done` with captures. Only a task of this crewmate (the pane key names it); `422` otherwise.
/// The mark only ever turns the rule on: a task cannot be un-marked by the agent that must satisfy it.
fn handle_set_ui(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let err = |msg: &str| {
        (
            "422 Unprocessable Entity",
            serde_json::json!({ "error": msg }).to_string(),
        )
    };
    // A live task only (the same rule as the other tools, #951): an ended task's pane key is a leftover's.
    let task_id = match task_of_pane(hub, crewmate_id, v, "set_ui") {
        Ok(t) => t,
        Err(_) => return err("set_ui: only a crewmate's task can be marked (no task pane)"),
    };
    match hub.crew.store.update_task(crewmate_id, &task_id, |t| {
        let was = t.ui;
        t.ui = true;
        Ok(was)
    }) {
        Ok(None) => return err("set_ui: task not found"),
        Err(e) => return err(&format!("set_ui: cannot record it: {e}")),
        Ok(Some((task, was))) => {
            if !was {
                hub.broadcast_task(crewmate_id, &task);
            }
        }
    }
    ("200 OK", serde_json::json!({ "ui": true }).to_string())
}

/// Handle `POST /crew/<id>/locate`: rank the elements a screenshot region points at and map them to
/// the crewmate's work tree. Only a crewmate's own task may call it (same pane rule as `capture`),
/// because it reads that crewmate's files. `200` with the candidates, or `422 {"error": …}`.
async fn handle_locate(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let in_task = v["pane_key"]
        .as_str()
        .is_some_and(|p| crate::crew::pane::is_pane_of(p, crewmate_id));
    if !in_task {
        return (
            "422 Unprocessable Entity",
            serde_json::json!({"error": "locate: only a crewmate's task can locate (no task pane)"})
                .to_string(),
        );
    }
    match crate::crew::locate::handle_with(
        &hub.crew.dir,
        &hub.crew.store,
        crewmate_id,
        &v["args"],
        Some(hub.crew.audit.clone()),
    )
    .await
    {
        Ok(r) => ("200 OK", r.to_string()),
        Err(e) => (
            "422 Unprocessable Entity",
            serde_json::json!({ "error": e }).to_string(),
        ),
    }
}

/// Test only: how long an `ask_user` call sits after its question is shown on the task, before it goes on, so a test
/// can answer in the moment a fast owner would.
#[cfg(all(test, unix))]
pub(crate) static TEST_ASK_DELAY: crate::crew::test_scope::PerRuntime<std::time::Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// What one crewmate (its own token, or a task's) may have in flight at once, whatever the route (`ask`, a permission
/// decision, `gate_status` with `wait`, `capture`, an event...): a call holds a connection and a descriptor from its token
/// being accepted until it is answered (up to 30 minutes for an `ask`), and what its body parsed to with it. The owner's own
/// token (hostd's tools, the desktop) is not counted.
#[derive(Clone, Copy)]
struct Limits {
    /// Calls in flight.
    calls: usize,
    /// The bytes charged to them: each body's own length when its request is accepted, and what it parses to ([`parsed_cost`])
    /// once it has been read.
    bytes: usize,
}

/// What one crewmate may hold: a crewmate that uses all of it leaves the headroom for every other.
const LIMITS: Limits = Limits {
    calls: 64,
    bytes: 256 * 1024 * 1024,
};

/// The key of the calls of a crewmate that the kernel cannot attribute to one of its live tasks (a process an ended task left
/// behind, a socket two tasks hold, a lookup that failed): they share what one task may hold, so they cannot take the
/// places of the tasks that can be told apart. No task has an empty id.
const UNATTRIBUTED: &str = "";

impl Limits {
    /// What one task of the crewmate may hold of it, when the call is known to be that task's: a quarter, so a task that
    /// uses all of its share leaves three quarters to its siblings (a task's own calls are few: an agent's tools run one
    /// after the other, with a handful in parallel, and sixteen 1 MiB bodies take about 50 MiB of the 64).
    fn task(self) -> Self {
        Self {
            calls: (self.calls / 4).max(1),
            bytes: self.bytes / 4,
        }
    }
}

/// The copies of a parsed body a call can hold while it waits: the value itself, the clone a permission decision keeps of the
/// tool call (`approval::decide`), and the one a held prompt keeps in the event it announces (`AgentHub::open`).
pub(crate) const COPIES: usize = 3;
/// What an array or an object costs in memory beyond the bytes of its text, whatever its size: the node, a `Vec` or map
/// allocation of a few slots, and the allocator's own overhead. Measured for the worst shapes in
/// `crates/atlas-cli/tests/hook_body_cost.rs`, in the feature set of the `atlas` binary (`serde_json/preserve_order`).
const CONTAINER_COST: usize = 768;
/// What each element of an array or entry of an object costs: a `Value` (72 bytes with `preserve_order`), an index-map entry
/// and hash slot, twice over for the slack a growing `Vec` keeps.
const ELEMENT_COST: usize = 256;

/// The memory a body of this text holds once parsed, copies of it included: [`COPIES`] times its length plus its structure,
/// counted from the text (`[` and `{` outside strings, and `,`). The shape of a body is its sender's choice: `[[0],[0],...]`
/// holds about a hundred times its length, a body of text about once, so the cost is read from the bytes, not from their count.
/// A guard test measures the factor with a counting allocator and fails if this understates it.
pub fn parsed_cost(body: &[u8]) -> usize {
    let (mut containers, mut elements) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    for &b in body {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => containers += 1,
            b',' => elements += 1,
            _ => {}
        }
    }
    COPIES * (body.len() + containers * CONTAINER_COST + (elements + containers) * ELEMENT_COST)
}

/// Test only: other limits `(calls, bytes)`, for the runtime of the test that sets them.
#[cfg(all(test, unix))]
pub(crate) static TEST_LIMITS: crate::crew::test_scope::PerRuntime<(usize, usize)> =
    crate::crew::test_scope::PerRuntime::new();

/// What each crewmate has in flight now, and each task of it whose calls are known: `(calls, bytes)`.
#[derive(Default)]
struct Held {
    crewmates: std::collections::HashMap<String, (usize, usize)>,
    tasks: std::collections::HashMap<(String, String), (usize, usize)>,
}

static HELD: std::sync::LazyLock<parking_lot::Mutex<Held>> =
    std::sync::LazyLock::new(|| parking_lot::Mutex::new(Held::default()));

/// A crewmate's place among its calls in flight, and the bytes charged to it; both come back when it is dropped (after the
/// reply is written). Once the call is known to be a task's ([`Hold::bind_task`]) they are that task's too.
struct Hold {
    crewmate: String,
    task: Option<String>,
    bytes: usize,
    limits: Limits,
}

impl Hold {
    /// The place for a call of `crewmate` whose body announces `len` bytes (charged as they are), or why there is none
    /// (`calls` or `bytes`).
    fn take(crewmate: &str, len: usize, limits: Limits) -> Result<Self, &'static str> {
        let mut held = HELD.lock();
        let (calls, bytes) = held.crewmates.entry(crewmate.to_string()).or_insert((0, 0));
        if *calls >= limits.calls {
            return Err("calls");
        }
        if bytes.saturating_add(len) > limits.bytes {
            return Err("bytes");
        }
        *calls += 1;
        *bytes += len;
        Ok(Self {
            crewmate: crewmate.to_string(),
            task: None,
            bytes: len,
            limits,
        })
    }

    fn of(crewmate: &str, len: usize) -> Result<Self, &'static str> {
        #[cfg(all(test, unix))]
        let limits = TEST_LIMITS
            .get()
            .map_or(LIMITS, |(calls, bytes)| Limits { calls, bytes });
        #[cfg(not(all(test, unix)))]
        let limits = LIMITS;
        Self::take(crewmate, len, limits)
    }

    /// Count this call, and what it holds, for `task` of its crewmate too (its share of the limits, [`Limits::task`]); refused
    /// (`task_calls` or `task_bytes`) when the task has no room, and the call then holds nothing for the task.
    fn bind_task(&mut self, task: &str) -> Result<(), &'static str> {
        if self.task.is_some() {
            return Ok(());
        }
        let share = self.limits.task();
        let key = (self.crewmate.clone(), task.to_string());
        let mut held = HELD.lock();
        let (calls, bytes) = held.tasks.get(&key).copied().unwrap_or((0, 0));
        if calls >= share.calls {
            return Err("task_calls");
        }
        if bytes.saturating_add(self.bytes) > share.bytes {
            return Err("task_bytes");
        }
        held.tasks.insert(key, (calls + 1, bytes + self.bytes));
        self.task = Some(task.to_string());
        Ok(())
    }

    /// Charge what the body parses to (`extra` bytes), now that it has been read; refused (`bytes`, or `task_bytes`) when the
    /// crewmate (or the task) has no room for it, in which case the body is dropped unparsed.
    fn charge(&mut self, extra: usize) -> Result<(), &'static str> {
        let mut held = HELD.lock();
        let (_, bytes) = held.crewmates.get(&self.crewmate).ok_or("bytes")?;
        if bytes.saturating_add(extra) > self.limits.bytes {
            return Err("bytes");
        }
        let key = self.task.clone().map(|t| (self.crewmate.clone(), t));
        if let Some(key) = &key {
            let (_, bytes) = held.tasks.get(key).ok_or("task_bytes")?;
            if bytes.saturating_add(extra) > self.limits.task().bytes {
                return Err("task_bytes");
            }
        }
        if let Some((_, bytes)) = held.crewmates.get_mut(&self.crewmate) {
            *bytes += extra;
        }
        if let Some((_, bytes)) = key.and_then(|k| held.tasks.get_mut(&k)) {
            *bytes += extra;
        }
        self.bytes += extra;
        Ok(())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = HELD.lock();
        if let Some((calls, bytes)) = held.crewmates.get_mut(&self.crewmate) {
            *calls -= 1;
            *bytes -= self.bytes;
            if *calls == 0 {
                held.crewmates.remove(&self.crewmate);
            }
        }
        if let Some(task) = self.task.take() {
            let key = (self.crewmate.clone(), task);
            if let Some((calls, bytes)) = held.tasks.get_mut(&key) {
                *calls -= 1;
                *bytes -= self.bytes;
                if *calls == 0 {
                    held.tasks.remove(&key);
                }
            }
        }
    }
}

/// Test only: how many calls of `crewmate` are in flight now.
#[cfg(all(test, unix))]
pub(crate) fn calls_in_flight(crewmate: &str) -> usize {
    HELD.lock()
        .crewmates
        .get(crewmate)
        .map_or(0, |(calls, _)| *calls)
}

/// The crewmate whose routes a token opens: the owner's own token has none (it is not counted).
fn counted(caller: &Caller) -> Option<&str> {
    match caller {
        Caller::Global => None,
        Caller::Crewmate(id) => Some(id),
        Caller::Task { crewmate, .. } => Some(crewmate),
    }
}

/// The `429` of a call past its crewmate's limits (`calls`, `bytes`) or its task's (`task_calls`, `task_bytes`): which one, so
/// an agent can say so.
fn too_many_calls(reason: &str) -> (&'static str, String) {
    let (who, what) = match reason {
        "calls" => ("crewmate", "calls in flight"),
        "task_calls" => ("task", "calls in flight"),
        "task_bytes" => ("task", "bytes of request bodies in flight"),
        _ => ("crewmate", "bytes of request bodies in flight"),
    };
    (
        "429 Too Many Requests",
        serde_json::json!({
            "error": format!("this {who} has too many {what}: wait for one to be answered"),
            "reason": reason,
        })
        .to_string(),
    )
}

/// Handle `POST /crew/<id>/ask`: record the ask on the task, block until answered (≤30 min).
async fn handle_ask(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    use crate::crew::store::{AskAnswer, AskOption, AskRequest, WaitingOn};

    let ask_id = v["ask_id"].as_str().unwrap_or("").to_string();
    let question = v["question"].as_str().unwrap_or("").to_string();
    if ask_id.is_empty() || question.is_empty() {
        return ("400 Bad Request", String::new());
    }
    let options = crate::crew::store::unique_options(
        serde_json::from_value::<Vec<AskOption>>(v["options"].clone()).unwrap_or_default(),
    );
    let allow_text = v["allow_text"].as_bool().unwrap_or(false);
    let pane_key = v["pane_key"].as_str().unwrap_or("").to_string();

    // A task of an automation that runs unattended (#1065): nobody answers an `actions: false` one, and a question of any
    // other waits no longer than a card of that automation does (`crew::runner::cards`).
    let mut wait = CREWMATE_DECISION_WAIT;
    if let Some(task) = pane_key
        .splitn(3, ':')
        .nth(2)
        .and_then(|task_id| hub.crew.store.task(crewmate_id, task_id))
    {
        let cards = crate::crew::runner::cards::of(hub, crewmate_id, &task);
        if !cards.actions {
            return tool_reply(Err(crate::crew::runner::cards::NOBODY_ANSWERS.to_string()));
        }
        if let Some(minutes) = cards.minutes {
            wait = std::time::Duration::from_secs(u64::from(minutes) * 60);
        }
    }
    // A question for a person of a crew with members: they are asked first. A name that is nobody's is the agent's to fix.
    let member = match v["member"].as_str().filter(|m| !m.trim().is_empty()) {
        None => None,
        Some(name) => match crate::crew::routing::member_named(hub, crewmate_id, name) {
            Some(id) if hub.crew.members.active() => Some(id),
            Some(_) => None,
            None => {
                let known: Vec<String> = crate::crew::routing::hearers(hub, crewmate_id)
                    .into_iter()
                    .map(|m| m.name)
                    .collect();
                return tool_reply(Err(format!(
                    "nobody on this crew is called {name:?}: the people are {}. Ask again with one of those names, or leave member out",
                    known.join(", ")
                )));
            }
        },
    };
    let ask = AskRequest {
        id: ask_id.clone(),
        question,
        options,
        allow_text,
        answered: None,
        answered_by: None,
        member,
    };

    // The call is waiting, and the task says what it waits on, before any client can see the question: a question
    // that is shown is a question that takes its answer (an answer in between was refused, #1131). Block until
    // answered or timed out ([`CREWMATE_DECISION_WAIT`], 30 min).
    let rx = hub.crew.wait_ask(ask_id.clone());
    // The question and what the task waits on are one write (and one push): a client that answers the instant it sees
    // the wait finds the question recorded (#1361). `pane_key` is "crew:<crewmate_id>:<task_id>" (`crew::pane`).
    let _waiting = pane_key.splitn(3, ':').nth(2).map(|task_id| {
        crate::crew::run::Held::with(hub, crewmate_id, task_id, WaitingOn::input(&ask_id), |t| {
            t.ask = Some(ask.clone());
        })
    });

    #[cfg(all(test, unix))]
    if let Some(d) = TEST_ASK_DELAY.get() {
        tokio::time::sleep(d).await;
    }

    // The owner is told the agent waits for an answer (`notify`).
    if let Some(task_id) = pane_key.splitn(3, ':').nth(2)
        && let Ok(c) = hub.crew.store.load_crewmate(crewmate_id)
    {
        crate::crew::notify::notify(
            hub,
            crate::crew::notify::Report::ask(
                crewmate_id,
                &c.name,
                task_id,
                &ask_id,
                &ask.question,
                ask.member.as_deref(),
            ),
        );
    }
    match tokio::time::timeout(wait, rx).await {
        Ok(Ok(answer)) => {
            let text = match &answer {
                AskAnswer::Key { value } => value.clone(),
                AskAnswer::Text { value } => value.clone(),
            };
            (
                "200 OK",
                serde_json::json!({"answer": text, "answer_raw": answer}).to_string(),
            )
        }
        _ => ("504 Gateway Timeout", String::new()),
    }
}

/// Handle `POST /crew/<id>/set_profile`: update name/role on the crewmate from within a task.
fn handle_set_profile(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let Ok(mut crewmate) = hub.crew.store.load_crewmate(crewmate_id) else {
        return ("404 Not Found", String::new());
    };
    let before = crewmate.clone();
    if let Some(name) = v["name"].as_str() {
        let name = name.trim().to_string();
        if name.is_empty() || name.len() > 40 {
            return ("400 Bad Request", String::new());
        }
        if name != crewmate.name {
            crewmate.name_changed_at = Some(crate::crew::now_s());
        }
        crewmate.name = name;
    }
    if let Some(role) = v["role"].as_str() {
        if role.len() > 2000 {
            return ("400 Bad Request", String::new());
        }
        crewmate.role = role.to_string();
    }
    match hub.crew.store.save_crewmate(&crewmate) {
        Ok(()) => {
            // The agent changed who it is: on record, naming the fields and that it was the agent.
            hub.crew.audit.profile_changed(
                crewmate_id,
                &before,
                &crewmate,
                &crate::crew::actor::Actor::agent(crewmate_id),
            );
            ("204 No Content", String::new())
        }
        Err(_) => ("500 Internal Server Error", String::new()),
    }
}

/// The `/decision` reply: `{"decision": "allow"|"deny"|null}`. One place writes it and
/// [`parse_decision`] (used by `atlas hook`) reads it.
pub fn decision_body(answer: Option<bool>) -> String {
    let d = answer.map(|a| if a { "allow" } else { "deny" });
    serde_json::json!({ "decision": d }).to_string()
}

/// Read a `/decision` reply: `Some(true)` allow, `Some(false)` deny, `None` no answer.
pub fn parse_decision(body: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(body).ok()?;
    match v["decision"].as_str()? {
        "allow" => Some(true),
        "deny" => Some(false),
        _ => None,
    }
}

/// Test helper: run `ask` (a hook asking for a permission prompt, blocking on its socket) and return its body,
/// failing at once if the daemon HELD the prompt: a held prompt announces itself as an `agent_approval` on `events`
/// before it waits [`DECISION_WAIT`] for an answer, so seeing that event is the proof, where timing the call is not
/// (a loaded runner makes any "answered within N seconds" budget flake).
#[cfg(all(test, unix))]
pub(crate) async fn answered_without_holding(
    events: &mut tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
    ask: impl FnOnce() -> String + Send + 'static,
) -> String {
    use tokio::sync::broadcast::error::RecvError;
    let call = tokio::task::spawn_blocking(ask);
    tokio::pin!(call);
    loop {
        tokio::select! {
            body = &mut call => return body.unwrap(),
            ev = events.recv() => match ev {
                Ok(e) if e["ev"] == "agent_approval" => panic!("the prompt was held for an answer: {e}"),
                Err(RecvError::Closed) => return call.await.unwrap(),
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::task::JoinSet;

    const TOKEN: &str = "t0ken";

    /// A hook server's connection handler over a hub of its own; `dir` keeps the mobile gateway's files.
    fn handler(dir: &Path, reading: Arc<Guard>) -> Accept {
        let hub = Arc::new(AgentHub::default());
        let mobile = Arc::new(crate::mobile::Mobile::load(dir, false).unwrap());
        Arc::new(move |stream| {
            let Ok(peer) = stream.peer_addr() else {
                return;
            };
            let (hub, mobile, reading) = (hub.clone(), mobile.clone(), reading.clone());
            tokio::spawn(async move {
                let _ = serve(stream, peer, &hub, &mobile, TOKEN, None, &reading).await;
            });
        })
    }

    async fn listening() -> (TcpListener, SocketAddr) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        (l, a)
    }

    /// One complete hook call; the status line of the answer.
    async fn hook_call(addr: SocketAddr) -> String {
        let body = r#"{"pane_key":"p1","payload":{"event":"agent_start"}}"#;
        let mut c = TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-Token: {TOKEN}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        c.write_all(req.as_bytes()).await.unwrap();
        let mut answer = String::new();
        tokio::time::timeout(atlas_core::scaling::HANG, c.read_to_string(&mut answer))
            .await
            .expect("the hook call was not answered")
            .unwrap();
        answer.lines().next().unwrap_or_default().to_string()
    }

    /// Whether the server closes `c` without having been sent more (it has nothing to wait for), within the test's bound.
    async fn closed_by_server(c: &mut TcpStream) -> bool {
        let mut sink = Vec::new();
        matches!(
            tokio::time::timeout(atlas_core::scaling::HANG, c.read_to_end(&mut sink)).await,
            Ok(Ok(_) | Err(_))
        )
    }

    // #1046: a client that never finishes its head is let go after the wait, and a hook call made meanwhile is answered.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_that_never_sends_its_head_is_dropped_and_another_is_served() {
        let dir = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(400);
        let (l, addr) = listening().await;
        tokio::spawn(accept_forever(
            l,
            handler(
                dir.path(),
                Guard::new(MAX_READING, wait, Duration::ZERO, MAX_BODY_BYTES),
            ),
        ));
        let started = std::time::Instant::now();
        let mut slow = TcpStream::connect(addr).await.unwrap();
        slow.write_all(b"POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-")
            .await
            .unwrap();
        assert!(hook_call(addr).await.contains("204"));
        assert!(
            closed_by_server(&mut slow).await,
            "the slow client was left holding its connection"
        );
        assert!(
            started.elapsed() >= wait,
            "dropped before its time: {:?}",
            started.elapsed()
        );
        // A body that is promised and never sent is the same: nobody has been answered, nobody is waited for.
        let mut half = TcpStream::connect(addr).await.unwrap();
        let head = format!(
            "POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-Token: {TOKEN}\r\nContent-Length: 50\r\n\r\n{{"
        );
        half.write_all(head.as_bytes()).await.unwrap();
        assert!(closed_by_server(&mut half).await);
    }

    // A head that never ends its line is not buffered without end: it is refused at the bound, long before any wait.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_head_past_its_size_bound_is_refused_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (l, addr) = listening().await;
        let reading = Guard::new(
            MAX_READING,
            Duration::from_secs(600),
            Duration::ZERO,
            MAX_BODY_BYTES,
        );
        tokio::spawn(accept_forever(l, handler(dir.path(), reading.clone())));
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(&vec![b'a'; MAX_HEAD as usize + 1024])
            .await
            .unwrap();
        assert!(closed_by_server(&mut c).await);
        assert!(
            hook_call(addr).await.contains("204"),
            "an ordinary call is still served"
        );
    }

    // #1046: connections that send nothing, more than the pool holds, displace each other; the call that matters is served.
    #[tokio::test(flavor = "multi_thread")]
    async fn idle_connections_past_the_pool_are_displaced_and_do_not_stop_a_hook_call() {
        let dir = tempfile::tempdir().unwrap();
        let (l, addr) = listening().await;
        let reading = Guard::new(4, Duration::from_secs(600), Duration::ZERO, MAX_BODY_BYTES);
        tokio::spawn(accept_forever(l, handler(dir.path(), reading.clone())));
        let mut idle = JoinSet::new();
        for _ in 0..12 {
            let mut c = TcpStream::connect(addr).await.unwrap();
            idle.spawn(async move { closed_by_server(&mut c).await });
        }
        // The 8 that did not fit are closed by the server (so all 12 have been seen), the wait nowhere near its end.
        for _ in 0..8 {
            let closed = tokio::time::timeout(atlas_core::scaling::HANG, idle.join_next())
                .await
                .expect("idle connections were left open past the pool")
                .unwrap()
                .unwrap();
            assert!(closed);
        }
        assert!(reading.held() <= 4);
        // The four that are left go on holding their descriptors, and a call is served all the same.
        assert!(hook_call(addr).await.contains("204"));
    }

    /// Fails its first `fail` accepts as the kernel does out of descriptors, then accepts from `inner`.
    struct Flaky {
        fail: AtomicUsize,
        inner: TcpListener,
    }

    impl Incoming for Flaky {
        async fn next(&self) -> std::io::Result<TcpStream> {
            if self.fail.load(Ordering::SeqCst) > 0 {
                self.fail.fetch_sub(1, Ordering::SeqCst);
                return Err(std::io::Error::from_raw_os_error(24)); // EMFILE
            }
            self.inner.accept().await.map(|(s, _)| s)
        }
    }

    // #1046: an accept that fails is logged and tried again; it does not end the server.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_accept_does_not_end_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let (inner, addr) = listening().await;
        let flaky = Flaky {
            fail: AtomicUsize::new(3),
            inner,
        };
        let reading = Guard::new(MAX_READING, READ_WAIT, MIN_AGE, MAX_BODY_BYTES);
        let serving = tokio::spawn(accept_forever(flaky, handler(dir.path(), reading)));
        assert!(
            hook_call(addr).await.contains("204"),
            "served after the failed accepts"
        );
        assert!(hook_call(addr).await.contains("204"));
        assert!(!serving.is_finished(), "the accept loop ended");
    }

    fn ip(last: u8) -> std::net::IpAddr {
        std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, last))
    }

    // M1: the pool of one address is not the pool of another: a flood that fills and churns the pool of a crewmate's gateway
    // address leaves the loopback pool, and the calls in it, alone.
    #[tokio::test]
    async fn a_flood_on_one_address_does_not_touch_the_pool_of_another() {
        let g = Guard::new(3, Duration::from_secs(600), Duration::ZERO, MAX_BODY_BYTES);
        let legit: Vec<_> = (0..3).map(|_| g.enter(ip(1), None).unwrap()).collect();
        // Many connections on the other address displace each other, never these.
        let flood: Vec<_> = (0..50).map(|_| g.enter(ip(2), None).unwrap()).collect();
        for s in &legit {
            let r = tokio::time::timeout(Duration::from_millis(50), s.displaced.notified()).await;
            assert!(
                r.is_err(),
                "a connection of the first address was displaced"
            );
        }
        assert_eq!(legit[0].pool.len(), 3);
        drop(flood);
    }

    // M1: an entry younger than `min_age` is not made room for a newcomer: the newcomer is refused, and a pool that has aged
    // entries displaces the oldest as before.
    #[tokio::test]
    async fn a_young_entry_is_not_displaced_and_the_newcomer_is_refused() {
        let g = Guard::new(
            2,
            Duration::from_secs(600),
            Duration::from_millis(150),
            MAX_BODY_BYTES,
        );
        let (a, b) = (g.enter(ip(1), None).unwrap(), g.enter(ip(1), None).unwrap());
        assert!(
            g.enter(ip(1), None).is_none(),
            "a young pool takes no newcomer"
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(20), a.displaced.notified())
                .await
                .is_err()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        let c = g.enter(ip(1), None).expect("an aged entry gives its place");
        a.within(std::future::pending::<std::io::Result<()>>())
            .await
            .expect_err("the oldest was displaced");
        drop((b, c));
    }

    // M1: a read that is complete wins over a displacement that is pending.
    #[tokio::test]
    async fn a_finished_read_is_not_lost_to_a_displacement() {
        let g = Guard::new(1, Duration::from_secs(600), Duration::ZERO, MAX_BODY_BYTES);
        let a = g.enter(ip(1), None).unwrap();
        let _b = g.enter(ip(1), None).unwrap(); // displaces `a`
        for _ in 0..50 {
            assert_eq!(a.within(async { Ok(7) }).await.unwrap(), 7);
            a.displaced.notify_one();
        }
    }

    // M1, end to end: a legitimate call whose request is half sent when a flood arrives is still served when the rest comes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_flood_does_not_evict_a_call_that_is_being_sent() {
        let dir = tempfile::tempdir().unwrap();
        let (l, addr) = listening().await;
        let reading = Guard::new(
            4,
            Duration::from_secs(600),
            Duration::from_secs(30),
            MAX_BODY_BYTES,
        );
        tokio::spawn(accept_forever(l, handler(dir.path(), reading.clone())));
        let body = r#"{"pane_key":"p1","payload":{"event":"agent_start"}}"#;
        let mut legit = TcpStream::connect(addr).await.unwrap();
        let head = format!(
            "POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-Token: {TOKEN}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        legit.write_all(head.as_bytes()).await.unwrap();
        legit.write_all(&body.as_bytes()[..10]).await.unwrap();
        // The flood starts only once the server holds the call in its pool (its place is the oldest): were it to start first,
        // the call would be a newcomer and the flood's entries the ones displaced, whatever the rule.
        let start = std::time::Instant::now();
        while reading.held() < 1 {
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the server never took the call"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // A flood far over the pool's size, all of it younger than `min_age`: it is the flood that is closed.
        let mut flood = JoinSet::new();
        for _ in 0..40 {
            let mut c = TcpStream::connect(addr).await.unwrap();
            flood.spawn(async move { closed_by_server(&mut c).await });
        }
        // Every connection the pool had no room for is closed by now (40 + the call, for 4 places): when the call is the one
        // let go instead, it is closed too, and the answer below says so.
        for _ in 0..36 {
            flood.join_next().await.unwrap().unwrap();
        }
        legit.write_all(&body.as_bytes()[10..]).await.unwrap();
        let mut answer = String::new();
        tokio::time::timeout(atlas_core::scaling::HANG, legit.read_to_string(&mut answer))
            .await
            .expect("no answer")
            .unwrap();
        assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
        flood.abort_all();
    }

    // R1 (#1174), end to end: connections another user opens and leaves idle fill the pool of that user, not the one a call
    // of this user is read in. Run as root (`cargo test -- --ignored`, in a Linux container): the flooder is a process of its
    // own uid, which is what the kernel tells the server about the connection (`NETLINK_SOCK_DIAG`).
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs root and Linux: the flood comes from another uid"]
    async fn a_flood_from_one_uid_does_not_refuse_a_call_from_another() {
        use std::os::unix::process::CommandExt;
        assert_eq!(unsafe { libc::geteuid() }, 0, "run as root");
        let dir = tempfile::tempdir().unwrap();
        let (l, addr) = listening().await;
        let reading = Guard::new(
            4,
            Duration::from_secs(600),
            Duration::from_secs(30),
            MAX_BODY_BYTES,
        );
        tokio::spawn(accept_forever(l, handler(dir.path(), reading.clone())));
        let mut flood = std::process::Command::new("bash")
            .args([
                "-c",
                &format!(
                    "for i in $(seq 40); do exec {{fd}}<>/dev/tcp/127.0.0.1/{}; done; sleep 60",
                    addr.port()
                ),
            ])
            .uid(4001)
            .spawn()
            .unwrap();
        // The flood has filled its pool when the server holds 4 connections and has closed the others (all younger than
        // `min_age`: it is the newcomers that are closed).
        let start = std::time::Instant::now();
        while reading.held() < 4 {
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the flood never arrived"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        // A call from this process (uid 0) while the flood holds its connections.
        let answer = hook_call(addr).await;
        flood.kill().ok();
        flood.wait().ok();
        assert!(
            answer.contains("204"),
            "a call of another uid was refused by the flood: {answer:?}"
        );
    }

    // F1' of the review of #1197, end to end: a local user that sends part of a 2 MiB body on many connections, stops, and does it
    // again holds the webhook's budget for as long as it keeps doing it: it may hold half of it, so a delivery from the front
    // end's uid (here: root) is still read. Run as root in a Linux container, like the test of R1.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs root and Linux: the flood comes from another uid"]
    async fn a_local_user_holding_webhook_bodies_does_not_refuse_a_delivery_from_another_uid() {
        use std::os::unix::process::CommandExt;
        const MIB: usize = 1 << 20;
        assert_eq!(unsafe { libc::geteuid() }, 0, "run as root");
        let (l, addr) = listening().await;
        let g = Guard::sized(Sizes::default());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let (s, peer) = l.accept().await.unwrap();
                let (g, tx) = (g.clone(), tx.clone());
                tokio::spawn(async move {
                    let local = s.local_addr().unwrap();
                    let uid = peer_uid(peer, local);
                    let Some(slot) = g.enter(local.ip(), uid) else {
                        return;
                    };
                    let (r, _w) = s.into_split();
                    let mut r = BufReader::new(r);
                    // The flooder announces 2 MiB; the delivery is 1 MiB.
                    let len = if uid == Some(0) { MIB } else { 2 * MIB };
                    let got = slot.body(&mut r, len, Body::Webhook).await;
                    if uid == Some(0) {
                        tx.send(got.map(|b| b.map(|b| b.len()))).ok();
                    }
                });
            }
        });
        // Forty connections of uid 4001, each sends a MiB less a little and stops: more than the whole budget when it is charged by
        // what has arrived.
        let mut flood = std::process::Command::new("bash")
            .args([
                "-c",
                &format!(
                    "for i in $(seq 40); do exec {{fd}}<>/dev/tcp/127.0.0.1/{}; head -c 1047576 /dev/zero >&$fd; done; sleep 60",
                    addr.port()
                ),
            ])
            .uid(4001)
            .spawn()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(&vec![7u8; MIB]).await.unwrap();
        let got = tokio::time::timeout(atlas_core::scaling::HANG, rx.recv())
            .await
            .expect("the delivery was never read")
            .unwrap();
        flood.kill().ok();
        flood.wait().ok();
        assert_eq!(
            got.unwrap(),
            Some(MIB),
            "a delivery was refused while another uid held the webhook's budget"
        );
    }

    // #1205: who is trusted survives the hostd (restart, live upgrade), is not taken over while its owner keeps delivering,
    // and is after a day without one. An owner nobody can name is never trusted.
    #[test]
    fn the_webhook_trust_is_sticky_kept_on_disk_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let lo = std::net::IpAddr::from([127, 0, 0, 1]);
        let trusted = |g: &Arc<Guard>, uid| g.enter(lo, Some(uid)).unwrap().trusted;
        let g = Guard::production(dir.path());
        g.accepted_delivery(None);
        assert!(!trusted(&g, 7) && !g.enter(lo, None).unwrap().trusted);
        g.accepted_delivery(Some(7));
        g.accepted_delivery(Some(8));
        assert!(trusted(&g, 7) && !trusted(&g, 8), "a second uid took over");
        let restarted = Guard::production(dir.path());
        assert!(trusted(&restarted, 7) && !trusted(&restarted, 8));
        let old = serde_json::json!({"uid": 7, "unix_secs": unix_now() - TRUST_SECS - 1});
        std::fs::write(dir.path().join(TRUST_FILE), old.to_string()).unwrap();
        let later = Guard::production(dir.path());
        assert!(!trusted(&later, 7), "trust did not expire");
        later.accepted_delivery(Some(8));
        assert!(trusted(&later, 8));
    }

    // #1205 with real users: two other uids each hold all they may of the webhook's budget and the trusted one is still
    // read, while a third is refused. Run as root in a Linux container or on the CI job for root tests.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs root and Linux: the floods come from other uids"]
    async fn two_other_uids_holding_webhook_bodies_do_not_refuse_the_trusted_one() {
        use std::os::unix::process::CommandExt;
        const MIB: usize = 1 << 20;
        assert_eq!(unsafe { libc::geteuid() }, 0, "run as root");
        let (l, addr) = listening().await;
        // No body is cut for being slow: the held ones stay held however loaded the machine is.
        let wait = Duration::from_secs(600);
        let g = Guard::sized(Sizes {
            wait,
            body_grace: wait,
            ..Sizes::default()
        });
        g.accepted_delivery(Some(0));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let serving = g.clone();
        tokio::spawn(async move {
            loop {
                let (s, peer) = l.accept().await.unwrap();
                let (g, tx) = (serving.clone(), tx.clone());
                tokio::spawn(async move {
                    let local = s.local_addr().unwrap();
                    let uid = peer_uid(peer, local);
                    let Some(slot) = g.enter(local.ip(), uid) else {
                        return;
                    };
                    let (r, _w) = s.into_split();
                    let mut r = BufReader::new(r);
                    // The holders announce 2 MiB and stop a byte short; the others send their whole MiB.
                    let whole = matches!(uid, Some(0 | 4003));
                    let len = if whole { MIB } else { 2 * MIB };
                    let got = slot.body(&mut r, len, Body::Webhook).await;
                    if whole {
                        tx.send((uid, got.map(|b| b.map(|b| b.len())))).ok();
                    }
                });
            }
        });
        let flood = |uid: u32| {
            std::process::Command::new("bash")
                .args([
                    "-c",
                    &format!(
                        "for i in 1 2 3 4; do exec {{fd}}<>/dev/tcp/127.0.0.1/{}; head -c 2097151 /dev/zero >&$fd; done; sleep 120",
                        addr.port()
                    ),
                ])
                .uid(uid)
                .spawn()
                .unwrap()
        };
        let mut holders = [flood(4001), flood(4002)];
        let shared = || {
            g.addrs.lock()[&addr.ip()]
                .shared
                .webhook_bytes
                .available_permits()
        };
        let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
        while g.addrs.lock().is_empty() || shared() != 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the shared half never filled"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Another uid is refused: the shared half is full.
        let mut third = std::process::Command::new("bash")
            .args([
                "-c",
                &format!(
                    "exec {{fd}}<>/dev/tcp/127.0.0.1/{}; head -c {MIB} /dev/zero >&$fd; sleep 120",
                    addr.port()
                ),
            ])
            .uid(4003)
            .spawn()
            .unwrap();
        let (uid, got) = tokio::time::timeout(atlas_core::scaling::HANG, rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!((uid, got.unwrap()), (Some(4003), None));
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(&vec![7u8; MIB]).await.unwrap();
        let (uid, got) = tokio::time::timeout(atlas_core::scaling::HANG, rx.recv())
            .await
            .unwrap()
            .unwrap();
        for child in holders.iter_mut().chain([&mut third]) {
            child.kill().ok();
            child.wait().ok();
        }
        assert_eq!((uid, got.unwrap()), (Some(0), Some(MIB)));
    }

    // M3: connections that announce large bodies and send none take permits, not memory, and past the pool's allowance are
    // answered 503; an ordinary call is still served.
    #[tokio::test(flavor = "multi_thread")]
    async fn large_announced_bodies_that_never_arrive_are_bounded_and_a_normal_call_is_served() {
        let dir = tempfile::tempdir().unwrap();
        let (l, addr) = listening().await;
        let reading = Guard::new(
            1024,
            Duration::from_secs(600),
            Duration::ZERO,
            2 * 1024 * 1024,
        );
        tokio::spawn(accept_forever(l, handler(dir.path(), reading)));
        let mut held = Vec::new();
        let mut refused = 0;
        for _ in 0..6 {
            let mut c = TcpStream::connect(addr).await.unwrap();
            let head = format!(
                "POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-Token: {TOKEN}\r\nContent-Length: {}\r\n\r\n",
                MAX_BODY
            );
            c.write_all(head.as_bytes()).await.unwrap();
            let mut buf = [0u8; 64];
            match tokio::time::timeout(Duration::from_millis(300), c.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => {
                    assert!(String::from_utf8_lossy(&buf[..n]).contains("503"));
                    refused += 1;
                }
                _ => held.push(c), // waiting for a body that never comes
            }
        }
        assert_eq!(
            (held.len(), refused),
            (2, 4),
            "2 MiB admit two bodies of 1 MiB"
        );
        assert!(hook_call(addr).await.contains("204"));
    }

    // M2: an accept that fails on a crewmate's gateway listener does not end the way its hook calls come in.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_accept_on_a_gateway_listener_does_not_end_it() {
        let dir = tempfile::tempdir().unwrap();
        let (inner, addr) = listening().await;
        let handle = handler(
            dir.path(),
            Guard::new(MAX_READING, READ_WAIT, MIN_AGE, MAX_BODY_BYTES),
        );
        set_accept(handle);
        let serving = tokio::spawn(accept_gateway(Flaky {
            fail: AtomicUsize::new(3),
            inner,
        }));
        assert!(hook_call(addr).await.contains("204"));
        assert!(!serving.is_finished());
    }

    // N1: calls in flight are counted by crewmate, past the cap the next is refused with the reason, another crewmate is not
    // counted, and a place comes back when its call ends.
    #[test]
    fn a_crewmate_has_a_bounded_number_of_calls_in_flight() {
        let held: Vec<_> = (0..LIMITS.calls)
            .map(|_| Hold::take("c-calls-test", 100, LIMITS).unwrap())
            .collect();
        assert_eq!(Hold::take("c-calls-test", 100, LIMITS).err(), Some("calls"));
        assert!(Hold::take("c-other-test", 100, LIMITS).is_ok());
        drop(held);
        assert!(Hold::take("c-calls-test", 100, LIMITS).is_ok());
    }

    // N1: a body is charged its length when its call is accepted and what it parses to once it is read: text costs about
    // three times its length (the value and the two copies a decision keeps), a body of tiny arrays a hundred times that.
    #[test]
    fn bodies_in_flight_are_charged_by_what_they_parse_to_against_the_budget() {
        let limits = Limits {
            calls: 100,
            bytes: 10 * 1024 * 1024,
        };
        let text = |n: usize| format!("{{\"a\":\"{}\"}}", "x".repeat(n)).into_bytes();
        let charge = |who: &str, body: &[u8]| {
            let mut h = Hold::take(who, body.len(), limits)?;
            h.charge(parsed_cost(body)).map(|()| h)
        };
        let one_mib = text(1024 * 1024);
        let (first, _second) = (
            charge("c-bytes-test", &one_mib).unwrap(),
            charge("c-bytes-test", &one_mib).unwrap(),
        );
        // 3 x (1 MiB + 1 MiB) of a third would be over 10 MiB: refused, and nothing of it stays charged.
        assert_eq!(charge("c-bytes-test", &one_mib).err(), Some("bytes"));
        assert!(
            charge("c-bytes-other", &one_mib).is_ok(),
            "another crewmate is not counted"
        );
        drop(first);
        assert!(
            charge("c-bytes-test", &one_mib).is_ok(),
            "admitted again after one is answered"
        );
        // The same length of tiny arrays holds about 100 times as much: it does not fit alone.
        let tiny = repeated_arrays(64 * 1024);
        assert_eq!(charge("c-bytes-tiny", &tiny).err(), Some("bytes"));
        assert!(parsed_cost(&tiny) > 50 * tiny.len());
    }

    // N1: what the limits are for must still pass: a `Write` of a file as large as a hook body may be (1 MiB of text in
    // `tool_input`) is admitted, and a crewmate can have a score of them in flight at once.
    #[test]
    fn a_one_mebibyte_write_passes_and_twenty_of_them_fit() {
        let content = "line of code { with, braces [and] commas }\\n".repeat(23_500);
        let body = format!(
            r#"{{"pane_key":"crew:c:t","payload":{{"tool_name":"Write","tool_input":{{"file_path":"a","content":"{content}"}}}}}}"#
        )
        .into_bytes();
        assert!(
            body.len() > 1_000_000 && body.len() <= MAX_BODY,
            "{}",
            body.len()
        );
        let held: Vec<_> = (0..20)
            .map(|_| {
                let mut h = Hold::take("c-write-test", body.len(), LIMITS).unwrap();
                h.charge(parsed_cost(&body)).unwrap();
                h
            })
            .collect();
        drop(held);
    }

    // R1: the pool of one owner on an address is not the pool of another: a flood from one uid fills and churns its own,
    // and the connections of the other are neither refused nor displaced.
    #[tokio::test]
    async fn a_flood_of_one_owner_does_not_touch_the_pool_of_another() {
        let g = Guard::new(
            3,
            Duration::from_secs(600),
            Duration::from_secs(30),
            MAX_BODY_BYTES,
        );
        let legit: Vec<_> = (0..3)
            .map(|_| g.enter(ip(1), Some(1000)).unwrap())
            .collect();
        // The flood is young: its own newcomers are the ones refused.
        let flood: Vec<_> = (0..50).filter_map(|_| g.enter(ip(1), Some(4001))).collect();
        assert_eq!(flood.len(), 3, "the flooder has the same cap as any owner");
        assert!(g.enter(ip(1), Some(4001)).is_none());
        // A newcomer of the other owner is admitted as soon as one of its own is let go, whatever the flood does.
        drop(legit.into_iter().next());
        assert!(g.enter(ip(1), Some(1000)).is_some());
        drop(flood);
    }

    // R1: what all the owners of an address hold together is bounded too: past the total the owner with the most connections
    // gives up its oldest, and an owner with room is admitted.
    #[tokio::test]
    async fn owners_together_are_bounded_and_the_biggest_gives_way() {
        let g = Guard::sized(Sizes {
            cap: 4,
            total: 6,
            wait: Duration::from_secs(600),
            min_age: Duration::ZERO,
            ..Sizes::default()
        });
        let big: Vec<_> = (0..4).map(|_| g.enter(ip(1), Some(1)).unwrap()).collect();
        let small: Vec<_> = (0..2).map(|_| g.enter(ip(1), Some(2)).unwrap()).collect();
        assert_eq!(g.held(), 6);
        let newcomer = g
            .enter(ip(1), Some(3))
            .expect("an owner with no connection is admitted");
        assert_eq!(g.held(), 6, "the biggest owner gave one up");
        big[0]
            .within(std::future::pending::<std::io::Result<()>>())
            .await
            .expect_err("the biggest owner's oldest was displaced");
        drop((small, newcomer, big));
        assert_eq!(g.held(), 0);
    }

    /// `body` of `len` bytes read for `owner` on a connection of which `send` bytes arrive: the task that reads it, the client,
    /// and whether it was refused for room (it finishes with `Ok(None)` at once).
    async fn read_body(
        g: &Arc<Guard>,
        l: &TcpListener,
        owner: u32,
        kind: Body,
        len: usize,
        send: usize,
    ) -> (
        tokio::task::JoinHandle<std::io::Result<Option<usize>>>,
        TcpStream,
    ) {
        let mut client = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        let (server, _) = l.accept().await.unwrap();
        let slot = g.enter(ip(1), Some(owner)).unwrap();
        let task = tokio::spawn(async move {
            let (r, _w) = server.into_split();
            let mut r = BufReader::new(r);
            let got = slot.body(&mut r, len, kind).await;
            got.map(|b| b.map(|b| b.len()))
        });
        // A refusal closes the connection before all of it is sent: that is no concern of the sender here.
        client.write_all(&vec![7u8; send]).await.ok();
        (task, client)
    }

    /// Every body in `held` is still being read: none has finished, with a refusal or an error.
    async fn still_reading(
        held: &mut [(
            tokio::task::JoinHandle<std::io::Result<Option<usize>>>,
            TcpStream,
        )],
    ) {
        for (i, (t, _)) in held.iter_mut().enumerate() {
            if t.is_finished() {
                panic!("body {i} ended: {:?}", t.await);
            }
        }
    }

    /// Long enough for a refusal, which is at once, to have happened.
    async fn settle() {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // R2: a delivery's body is charged for the bytes that have arrived and not for the length its sender announced, against the
    // owner's share and the address's; the hook calls' bodies are charged what they announce, against the owner's share and the
    // address's. Neither budget is touched by the other.
    #[tokio::test(flavor = "multi_thread")]
    async fn webhook_and_hook_bodies_have_budgets_of_their_own() {
        const MIB: usize = 1 << 20;
        let g = Guard::sized(Sizes {
            cap: 100,
            min_age: Duration::ZERO,
            wait: Duration::from_secs(600),
            body_grace: Duration::from_secs(600),
            hook_owner: 3 * MIB,
            hook_addr: 4 * MIB,
            webhook_owner: 2 * MIB,
            webhook_addr: 3 * MIB,
            ..Sizes::default()
        });
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut held = Vec::new();
        // Twenty senders announce 2 MiB and send nothing: they hold nothing of the webhook's budget.
        for i in 0..20 {
            held.push(read_body(&g, &l, i, Body::Webhook, 2 * MIB, 0).await);
        }
        settle().await;
        still_reading(&mut held).await;
        // Senders that have sent 1 MiB less a little hold 1 MiB each. An owner may hold 2 MiB of the 3: two fit, the third does
        // not; another owner has the MiB that is left, and then the address is full.
        for _ in 0..2 {
            held.push(read_body(&g, &l, 99, Body::Webhook, 2 * MIB, MIB - 1000).await);
        }
        settle().await;
        still_reading(&mut held).await;
        let (refused, _c) = read_body(&g, &l, 99, Body::Webhook, 2 * MIB, MIB - 1000).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "the owner's share of the webhook budget"
        );
        held.push(read_body(&g, &l, 98, Body::Webhook, 2 * MIB, MIB - 1000).await);
        settle().await;
        still_reading(&mut held).await;
        let (refused, _c) = read_body(&g, &l, 97, Body::Webhook, 2 * MIB, MIB - 1000).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "the address's webhook budget"
        );
        // The hook budget is whole meanwhile: 3 MiB for an owner, 4 for the address.
        for _ in 0..3 {
            held.push(read_body(&g, &l, 1, Body::Hook, MIB, 0).await);
        }
        // Their permits are taken before the next one asks for its own (they are taken as each task runs).
        settle().await;
        let (refused, _c) = read_body(&g, &l, 1, Body::Hook, MIB, 0).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "the owner's hook share"
        );
        held.push(read_body(&g, &l, 2, Body::Hook, MIB, 0).await);
        settle().await;
        let (refused, _c) = read_body(&g, &l, 3, Body::Hook, MIB, 0).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "the address's hook budget"
        );
    }

    // M1 of the re-review of #1197: a body up to 64 KiB is charged too, for what has arrived from its first byte, against a
    // budget for the address and a share of it for one owner: many connections cannot hold 64 KiB each without limit.
    #[tokio::test(flavor = "multi_thread")]
    async fn small_bodies_are_charged_for_what_has_arrived() {
        const KIB: usize = 1 << 10;
        let g = Guard::sized(Sizes {
            cap: 100,
            min_age: Duration::ZERO,
            wait: Duration::from_secs(600),
            body_grace: Duration::from_secs(600),
            small_owner: 100 * KIB,
            small_addr: 150 * KIB,
            ..Sizes::default()
        });
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut held = Vec::new();
        // 40 KiB announced, 39 KiB sent: 40 KiB charged (the buffer is 40 KiB). An owner holds two of them in 100 KiB.
        for _ in 0..2 {
            held.push(read_body(&g, &l, 1, Body::Hook, 40 * KIB, 39 * KIB).await);
        }
        settle().await;
        assert!(held.iter().all(|(t, _)| !t.is_finished()));
        let (refused, _c) = read_body(&g, &l, 1, Body::Hook, 40 * KIB, 39 * KIB).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "the owner's share"
        );
        // Another owner has the rest of the address's 150 KiB: one, not two.
        held.push(read_body(&g, &l, 2, Body::Hook, 40 * KIB, 39 * KIB).await);
        settle().await;
        assert!(!held.last().unwrap().0.is_finished());
        let (refused, _c) = read_body(&g, &l, 2, Body::Hook, 40 * KIB, 39 * KIB).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "the address's budget"
        );
        // A body announced and not sent holds nothing, and a call that arrives whole is served meanwhile.
        let (idle, _c) = read_body(&g, &l, 3, Body::Hook, 40 * KIB, 0).await;
        settle().await;
        assert!(!idle.is_finished());
        let (whole, _c) = read_body(&g, &l, 4, Body::Hook, KIB, KIB).await;
        assert_eq!(whole.await.unwrap().unwrap(), Some(KIB));
    }

    // F3 of the review of #1197: the pools hostd runs with (`Guard::production`, what `start` builds) give one owner 32 MiB of
    // the hook calls' 64 MiB, not all of it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_production_pools_give_one_owner_half_of_the_hook_budget() {
        let g = Guard::sized(Sizes::default());
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut held = Vec::new();
        for _ in 0..32 {
            held.push(read_body(&g, &l, 1000, Body::Hook, 1 << 20, 0).await);
        }
        settle().await;
        let (refused, _c) = read_body(&g, &l, 1000, Body::Hook, 1 << 20, 0).await;
        assert!(
            matches!(refused.await.unwrap(), Ok(None)),
            "an owner took more than half"
        );
        // Another owner still has the other half.
        held.push(read_body(&g, &l, 1001, Body::Hook, 1 << 20, 0).await);
        settle().await;
        assert!(!held.last().unwrap().0.is_finished());
    }

    // F1 of the review of #1197: a body is read at a minimum rate: nothing arriving is cut after the grace, a trickle at
    // once past it, a burst when its credit has run out; a sender that keeps up, or that sends it all at once, is never cut.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_body_that_does_not_arrive_at_the_minimum_rate_is_cut() {
        const MIB: usize = 1 << 20;
        let g = Guard::sized(Sizes {
            cap: 100,
            min_age: Duration::ZERO,
            wait: Duration::from_secs(600),
            body_grace: Duration::from_millis(300),
            body_rate: MIB,
            ..Sizes::default()
        });
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let timed_out = |t: tokio::task::JoinHandle<std::io::Result<Option<usize>>>| async move {
            let r = tokio::time::timeout(Duration::from_secs(10), t)
                .await
                .expect("not cut in 10 s")
                .unwrap();
            r.is_err_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
        };
        // Announced: 20 s at this rate, twice what `timed_out` waits, so a credit for more than what arrived fails there.
        // Nothing arrives: cut after the grace.
        let (t, _c) = read_body(&g, &l, 1, Body::Webhook, 20 * MIB, 0).await;
        assert!(timed_out(t).await);
        // 1000 bytes, then nothing: the credit of 1000 bytes is a millisecond.
        let (t, _c) = read_body(&g, &l, 1, Body::Webhook, 20 * MIB, 1000).await;
        assert!(timed_out(t).await);
        // 512 KiB at once, then nothing: cut when its credit (half a second) has run out, not before.
        let (t, _c) = read_body(&g, &l, 1, Body::Hook, 2 * MIB, MIB / 2).await;
        let started = std::time::Instant::now();
        assert!(
            timed_out(t).await && started.elapsed() > Duration::from_millis(250),
            "{:?}",
            started.elapsed()
        );
        // All of it at once is read, and so is a body of the size a hook call is.
        let (t, _c) = read_body(&g, &l, 1, Body::Webhook, MIB, MIB).await;
        assert_eq!(t.await.unwrap().unwrap(), Some(MIB));
    }

    // R3: what a task holds is counted for the task as well: past its share it is refused (`task_calls`, `task_bytes`) while
    // a sibling of the same crewmate, and the crewmate's other calls, are still admitted; the share comes back with the call.
    #[test]
    fn one_task_cannot_take_every_place_of_its_crewmate() {
        let limits = Limits {
            calls: 8,
            bytes: 8000,
        };
        let take = |task: &str, len: usize| {
            let mut h = Hold::take("c-task-test", len, limits)?;
            h.bind_task(task).map(|()| h)
        };
        let mine: Vec<_> = (0..2).map(|_| take("t1", 100).unwrap()).collect();
        assert_eq!(
            take("t1", 100).err(),
            Some("task_calls"),
            "a quarter of 8 is 2"
        );
        // The refused call took nothing from the crewmate: 2 held, and the siblings fit in the 6 left.
        assert_eq!(Hold::take("c-task-test", 0, limits).map(drop), Ok(()));
        let others: Vec<_> = (0..2)
            .map(|i| take(&format!("t{}", i + 2), 100).unwrap())
            .collect();
        assert_eq!(take("t1", 100).err(), Some("task_calls"));
        assert_eq!(
            take("t4", 3000).err(),
            Some("task_bytes"),
            "a quarter of 8000 is 2000"
        );
        drop(mine);
        assert!(
            take("t1", 100).is_ok(),
            "the share comes back with the call"
        );
        drop(others);
        // Calls the kernel cannot attribute to a task share what one task may hold: they cannot take the places of the others.
        let unattributed: Vec<_> = (0..2).map(|_| take(UNATTRIBUTED, 100).unwrap()).collect();
        assert_eq!(take(UNATTRIBUTED, 100).err(), Some("task_calls"));
        assert!(take("t5", 100).is_ok());
        drop(unattributed);
        // A call whose task is not known is counted for the crewmate only.
        let anonymous: Vec<_> = (0..8)
            .map(|_| Hold::take("c-task-test", 10, limits).unwrap())
            .collect();
        assert_eq!(Hold::take("c-task-test", 10, limits).err(), Some("calls"));
        drop(anonymous);
    }

    /// `[[0],[0],...]` of about `size` bytes.
    fn repeated_arrays(size: usize) -> Vec<u8> {
        let mut s = String::from("[");
        while s.len() + 5 < size {
            s.push_str("[0],");
        }
        s.push_str("[0]]");
        s.into_bytes()
    }
}
