//! hostd's side of per-crewmate egress (#693): which rules a crewmate's firewall chain is made from, and keeping them
//! in step with the owner's policy.
//!
//! The rules themselves are the provisioning service's (`spawn::provision`: root, `nft`); hostd tells it what a crewmate
//! may reach ([`crate::crew::spawn::egress::Spec`], built from the crewmate's policy file by [`spec_for`]) and the
//! service resolves the host names of `deny_hosts`, writes the chain and answers with what it applied. Hostd records that
//! set in the audit as `egress_applied` whenever it differs from the one before.
//!
//! When it asks:
//!
//! * before every task of an isolated crewmate ([`sync`], from `runner::isolation::Ctx::prepare`), so a crewmate that
//!   got an automatic trigger since its last task starts with SSH denied;
//! * when the owner changes the crewmate's policy (`crew_policy_set`);
//! * every [`REFRESH_EVERY`] ([`tick`], from [`start`]): the addresses of a name change, and the rule must follow.
//!   nftables matches addresses, so a host rule is refreshed, never exact; the window between a change of address and
//!   the next refresh is the time a denied host can be reached at its new address.
//!
//! A server without the helper has no per-crewmate chains: nothing here does anything there.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::crew::policy::egress::spec_of;
use crate::crew::spawn::egress::{Applied, Spec};
use crate::crew::store::Crewmate;
use crate::server::Hub;

/// How often every isolated crewmate's rules are written again (and so its host names resolved again).
pub(crate) const REFRESH_EVERY: Duration = Duration::from_secs(300);
/// How often [`start`]'s loop looks for crewmates that are due.
const TICK_EVERY: Duration = Duration::from_secs(30);

/// What hostd last applied for each crewmate, and when: what decides whether a new set is worth an audit line and
/// whether a crewmate is due.
#[derive(Default)]
pub(crate) struct Last {
    applied: Mutex<HashMap<String, (Applied, Instant)>>,
    /// Crewmates whose last apply failed: how many times in a row, and when [`tick`] may try again.
    failing: Mutex<HashMap<String, (u32, Instant)>>,
    /// One lock per crewmate, held from the moment the spec is read until its applied set is written: two syncs of one
    /// crewmate (a task starting, the refresh, a policy change) cannot finish out of order and leave the older set on disk.
    locks: Mutex<HashMap<String, std::sync::Arc<Mutex<()>>>>,
}

impl Last {
    fn due(&self, id: &str, now: Instant) -> bool {
        if let Some((_, retry_at)) = self.failing.lock().get(id) {
            return now >= *retry_at;
        }
        self.applied
            .lock()
            .get(id)
            .is_none_or(|(_, at)| now.saturating_duration_since(*at) >= REFRESH_EVERY)
    }

    /// An apply failed at `now`: the next try is later each time (30 s, 60 s, ... at most [`REFRESH_EVERY`]), so a crewmate
    /// the service cannot take (a name that never resolves is not a failure, but a refused spec or a service that is down
    /// is) does not send a request every tick, for ever.
    fn fail(&self, id: &str, now: Instant) {
        let mut all = self.failing.lock();
        let n = all.get(id).map_or(0, |(n, _)| *n) + 1;
        let wait = (TICK_EVERY * 2u32.saturating_pow(n - 1)).min(REFRESH_EVERY);
        all.insert(id.to_string(), (n, now + wait));
    }

    /// Remember `applied` as of `now`; whether it differs from the one before (the first is always new).
    #[cfg(unix)]
    fn set(&self, id: &str, applied: &Applied, now: Instant) -> bool {
        self.failing.lock().remove(id);
        let mut all = self.applied.lock();
        let changed = all.get(id).is_none_or(|(a, _)| a != applied);
        all.insert(id.to_string(), (applied.clone(), now));
        changed
    }

    /// Whether anything is kept for `id` (a test of delete).
    #[cfg(all(test, unix))]
    pub(crate) fn knows(&self, id: &str) -> bool {
        self.applied.lock().contains_key(id)
            || self.failing.lock().contains_key(id)
            || self.locks.lock().contains_key(id)
    }

    fn lock_of(&self, id: &str) -> std::sync::Arc<Mutex<()>> {
        self.locks.lock().entry(id.to_string()).or_default().clone()
    }

    /// Run `f` while no apply of `id` is running or can start: what the delete of a crewmate does, so an apply that read the
    /// crewmate before the delete cannot write for it after (blocking: from async code it parks one worker).
    pub(crate) fn exclusive<R>(&self, id: &str, f: impl FnOnce() -> R) -> R {
        let run = || {
            let lock = self.lock_of(id);
            let _held = lock.lock();
            f()
        };
        match tokio::runtime::Handle::try_current() {
            Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(run)
            }
            _ => run(),
        }
    }

    pub(crate) fn forget(&self, id: &str) {
        self.locks.lock().remove(id);
        self.applied.lock().remove(id);
        self.failing.lock().remove(id);
    }
}

/// Test seam: runs inside an apply once it holds its crewmate's lock and has read the crewmate, before it asks the service
/// (a delete that lands here is the race the lock closes).
#[cfg(all(test, unix))]
pub(crate) static TEST_BEFORE_APPLY: crate::crew::test_scope::PerRuntime<
    std::sync::Arc<dyn Fn() + Send + Sync>,
> = crate::crew::test_scope::PerRuntime::new();

/// A crewmate that something starts by itself: an enabled trigger of any kind. Its tasks have nobody at the keyboard,
/// so SSH is denied unless the owner says otherwise.
pub(crate) fn automatic(c: &Crewmate) -> bool {
    c.triggers.iter().any(|t| t.enabled)
}

/// Whether a task of `id` that is running now was not started by the owner (a schedule, a webhook, another crewmate,
/// a stranger's text): such a task has nobody at the keyboard whatever triggers the crewmate has.
fn running_unattended(hub: &Hub, id: &str) -> bool {
    hub.crew.runners.has_unattended_running(id)
}

/// What `c` may reach: its policy file's `egress` and, for what it leaves out, the default: SSH is denied for a crewmate that
/// is *unattended now*, that is with an enabled trigger, or a task running that the owner did not start, or the task that is
/// about to start (`unattended`: its origin is not the owner's). A policy file that cannot be read denies SSH (the owner's
/// intent is unknown, and an unreadable file fails closed everywhere else too).
pub(crate) fn spec_for(hub: &Hub, c: &Crewmate, unattended: bool) -> Spec {
    match hub.crew.policy.egress_of(&c.id) {
        Ok(e) => spec_of(
            e.as_ref(),
            unattended || automatic(c) || running_unattended(hub, &c.id),
        ),
        Err(_) => Spec {
            ssh: false,
            ..Spec::default()
        },
    }
}

/// Apply `c`'s egress now and, when it differs from what was applied before, record it. Blocking: the provisioning
/// service resolves names and loads the table. `Ok(None)`: this server has no per-crewmate chains.
pub(crate) fn sync(
    hub: &Hub,
    id: &str,
    why: &str,
    unattended: bool,
) -> Result<Option<Applied>, String> {
    sync_at(hub, id, why, unattended, Instant::now())
}

/// [`sync`] from a handler that is not on a blocking thread: on a multi-thread runtime it parks only this worker (the
/// service resolves names and loads the table, which takes a moment).
pub(crate) fn sync_blocking(
    hub: &Hub,
    id: &str,
    why: &str,
    unattended: bool,
) -> Result<Option<Applied>, String> {
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(|| sync(hub, id, why, unattended))
        }
        _ => sync(hub, id, why, unattended),
    }
}

pub(crate) fn sync_at(
    hub: &Hub,
    id: &str,
    why: &str,
    unattended: bool,
    now: Instant,
) -> Result<Option<Applied>, String> {
    #[cfg(unix)]
    {
        use crate::crew::spawn::provision::ProvClient;
        let Some((setup, iso)) = hub.crew.store.isolation().zip(hub.crew.store.isolated(id)) else {
            return Ok(None);
        };
        // From here to the end of the record, nothing else touches this crewmate's egress, and the delete of the crewmate waits
        // for it (`exclusive`): what is applied is for a crewmate that exists, and a delete never lands between the apply and
        // its record (which would bring back the Linux user and the folder of a crewmate that is gone).
        // A crewmate that is gone has nothing to apply: not an error (the tick must not keep retrying for it), and nothing is
        // kept for it (not even its lock).
        // tree-access: hostd's own crewmate directory (the crew store), never a crewmate's tree
        let gone = || hub.crew.store.is_deleted(id) || !hub.crew.store.crewmate_dir(id).is_dir();
        if gone() {
            return Ok(None);
        }
        let serialized = hub.crew.egress.lock_of(id);
        let _one_at_a_time = serialized.lock();
        if gone() {
            hub.crew.egress.forget(id);
            return Ok(None);
        }
        let crewmate = hub
            .crew
            .store
            .load_crewmate(id)
            .map_err(|e| format!("cannot read crewmate {id}: {e}"))?;
        #[cfg(all(test, unix))]
        if let Some(hook) = TEST_BEFORE_APPLY.get() {
            hook();
        }
        let spec = spec_for(hub, &crewmate, unattended);
        let prov = ProvClient::at(&setup.provision_socket);
        let applied = match prov.set_egress(&iso.user, &spec) {
            // A crewmate made before the helper existed, or imported, has no user until its first task creates it
            // (idempotent): create it here, the apply is the first thing a task does.
            Err(e)
                if e.kind() == std::io::ErrorKind::Other
                    && e.to_string().contains("does not exist") =>
            {
                prov.provision(&iso.user)
                    .map_err(|e| format!("creating the Linux user {}: {e}", iso.user))?;
                prov.set_egress(&iso.user, &spec)
            }
            r => r,
        }
        .map_err(|e| explain(&iso.user, &e))?;
        // The proxy of a capture judges a page's connections by what was applied, read from here (it is hostd's, never
        // the crewmate's: the crewmate cannot enter its crew directory).
        // A record that cannot be written is an error, and the old one is removed: a capture would otherwise judge by a set
        // that is no longer the chain's (it then finds none and refuses).
        if let Err(e) = write_applied(&hub.crew.store, id, &applied) {
            return Err(format!("cannot record the applied egress set of {id}: {e}"));
        }
        if hub.crew.egress.set(id, &applied, now) {
            use serde_json::json;
            hub.crew.audit.record(
                Some(id),
                "egress_applied",
                json!({
                    "ssh": applied.ssh,
                    "hosts": applied.hosts,
                    "ports": applied.ports,
                    "unresolved": applied.unresolved,
                    "why": why,
                }),
            );
        }
        Ok(Some(applied))
    }
    #[cfg(not(unix))]
    {
        let _ = (hub, id, why, unattended, now);
        Ok(None)
    }
}

/// Why a request to the provisioning service failed, with the likely cause when it looks like an old service: one that
/// predates egress rules does not know the request and closes the connection.
#[cfg(unix)]
fn explain(user: &str, e: &std::io::Error) -> String {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset, InvalidData, UnexpectedEof};
    let old = matches!(
        e.kind(),
        ConnectionAborted | ConnectionReset | InvalidData | UnexpectedEof
    );
    format!(
        "cannot set the egress rules of {user}: {e}{}",
        if old {
            " (the server's provisioning helper may be older than hostd: run `atlas crew install <target>` from your computer to update it, `atlas crew status <target>` says whether it is)"
        } else {
            ""
        }
    )
}

/// Every isolated crewmate that is due, applied again. The caller gives the time: the loop gives now, a test gives
/// the clock it wants.
pub(crate) fn tick(hub: &Hub, now: Instant) {
    if hub.crew.store.isolation().is_none() {
        return;
    }
    // A proxy port that could not be taken (a socket of a crewmate that is bound and never listening is not in any table)
    // is tried again on every tick, not only when a capture asks for a port.
    #[cfg(unix)]
    crate::crew::capture::guard::recover_ports(now);
    for c in hub.crew.store.list_crewmates() {
        if hub.crew.egress.due(&c.id, now)
            && let Err(e) = sync_at(hub, &c.id, "refresh", false, now)
        {
            hub.crew.egress.fail(&c.id, now);
            // i18n-ignore: log
            eprintln!("atlas crew: egress: {e}");
        }
    }
}

#[cfg(unix)]
const APPLIED_FILE: &str = "egress-applied.json";

/// Remember what was applied for `id` where the capture proxy reads it. On a failure the record is removed (the capture
/// then finds none and refuses: it never loads on a guess) and the error returned.
#[cfg(unix)]
fn write_applied(
    store: &crate::crew::store::CrewStore,
    id: &str,
    applied: &Applied,
) -> std::io::Result<()> {
    let data = serde_json::to_vec(applied).map_err(std::io::Error::other)?;
    // Only into the folder of a crewmate that exists, under the lock a delete holds while it removes it: this never makes
    // `crew/<id>/` (`write_atomic` creates the parent of what it writes, and a folder made for a deleted crewmate is one
    // nothing removes).
    store
        .with_live_dir(id, |dir| {
            // tree-access: hostd's own crewmate directory (the crew store), never a crewmate's tree
            if !dir.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("crewmate {id} is gone"),
                ));
            }
            let path = dir.join(APPLIED_FILE);
            // tree-access: hostd's own crewmate directory (the crew store), never a crewmate's tree
            let written =
                atlas_core::fs::write_atomic(&path, &data, atlas_core::fs::Mode::OwnerOnly);
            if written.is_err() {
                // tree-access: hostd's own crewmate directory (the crew store), never a crewmate's tree
                let _ = std::fs::remove_file(&path);
            }
            written
        })
        .unwrap_or_else(|| {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("crewmate {id} was deleted"),
            ))
        })
}

/// What was last applied for `id`, or `None` (nothing was, or the record cannot be read).
#[cfg(unix)]
pub(crate) fn read_applied(store: &crate::crew::store::CrewStore, id: &str) -> Option<Applied> {
    read_applied_in(&store.crewmate_dir(id))
}

/// [`read_applied`] by the crewmate's directory, for what outlives a borrow of the store (a capture's proxy reads it per request).
#[cfg(unix)]
pub(crate) fn read_applied_in(dir: &std::path::Path) -> Option<Applied> {
    // tree-access: hostd's own crewmate directory (the crew store), never a crewmate's tree
    let bytes = std::fs::read(dir.join(APPLIED_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether the applied set on record for `id` denies ssh (what a task applied without it checks before it starts).
pub(crate) fn records_ssh_denied(hub: &Hub, id: &str) -> bool {
    #[cfg(unix)]
    {
        read_applied(&hub.crew.store, id).is_some_and(|a| !a.ssh)
    }
    #[cfg(not(unix))]
    {
        let _ = (hub, id);
        true
    }
}

/// The crew policy's `capture_sandbox: required` (see `policy::rule::CaptureSandbox`).
#[cfg(unix)]
pub(crate) fn capture_sandbox_required(store: &crate::crew::store::CrewStore, id: &str) -> bool {
    store
        .crewmate_dir(id)
        .parent()
        .and_then(std::path::Path::parent)
        .is_some_and(|hostd_dir| {
            crate::crew::policy::PolicyStore::new(hostd_dir).capture_sandbox_required()
        })
}

/// Keep the rules of every isolated crewmate fresh while hostd runs.
pub(crate) fn start(hub: std::sync::Weak<Hub>) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(TICK_EVERY);
        // The first tick of an interval is at once; a test's hostd would apply a crewmate's egress behind the test's back
        // (an extra `egress_applied` in the audit, a service that heard of rules nobody set): tests call `tick` themselves.
        #[cfg(test)]
        every.reset();
        loop {
            every.tick().await;
            let Some(hub) = hub.upgrade() else { return };
            let _ = tokio::task::spawn_blocking(move || tick(&hub, Instant::now())).await;
        }
    });
}

/// Whether `url` is cloned over SSH: `ssh://…`, `git+ssh://…` or the scp form `user@host:path`. `git@github.com:o/r` is
/// not: hostd turns it into its HTTPS URL (`project::ssh_to_https`) before it clones.
pub(crate) fn ssh_remote(url: &str) -> bool {
    let url = crate::crew::project::ssh_to_https(url.trim());
    if let Some((scheme, _)) = url.split_once("://") {
        return matches!(scheme, "ssh" | "git+ssh" | "ssh+git");
    }
    // `user@host:path`: an `@` and a `:` before the first `/`; a Windows path or a plain local one has neither.
    let head = url.split('/').next().unwrap_or("");
    head.contains('@') && head.contains(':')
}

/// The message of a task that cannot start because its project is cloned over SSH and its crewmate may not use SSH, or
/// `None` when nothing is in the way.
pub(crate) fn ssh_project_refusal(name: &str, url: &str, spec: &Spec) -> Option<String> {
    (!spec.ssh && ssh_remote(url)).then(|| {
        format!(
            "{name}'s project {url} is cloned over SSH, and this crewmate's network does not allow SSH (TCP 22): a crewmate with an automatic trigger gets its git over HTTPS with the GitHub App's credential. Change the project's URL to its https:// form, or allow SSH for this crewmate with crew_policy_set (scope \"crewmate\", egress {{\"ssh\": \"allow\"}})."
        )
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_ssh_transports_are_ssh_and_a_github_scp_url_is_not_because_hostd_makes_it_https() {
        for ssh in [
            "ssh://git@gitlab.example.com/o/r.git",
            "git+ssh://git@host/o/r",
            "git@gitlab.example.com:o/r.git",
            "deploy@10.0.0.5:srv/repo",
        ] {
            assert!(ssh_remote(ssh), "{ssh}");
        }
        for not in [
            "https://github.com/o/r.git",
            "git@github.com:o/r.git",
            "file:///srv/repo",
            "/srv/repo",
            "../repo",
            "C:/repo",
        ] {
            assert!(!ssh_remote(not), "{not}");
        }
    }

    #[test]
    fn an_ssh_project_is_refused_with_the_fix_only_when_ssh_is_denied() {
        let denied = Spec {
            ssh: false,
            ..Spec::default()
        };
        let msg = ssh_project_refusal("Nina", "git@gitlab.example.com:o/r.git", &denied).unwrap();
        assert!(
            msg.contains("Nina") && msg.contains("https://") && msg.contains("crew_policy_set"),
            "{msg}"
        );
        assert!(
            ssh_project_refusal("Nina", "git@gitlab.example.com:o/r.git", &Spec::default())
                .is_none()
        );
        assert!(
            ssh_project_refusal("Nina", "https://gitlab.example.com/o/r.git", &denied).is_none()
        );
        assert!(ssh_project_refusal("Nina", "git@github.com:o/r.git", &denied).is_none());
    }

    // F12: a crewmate the service cannot take is not asked every tick for ever: the wait doubles, up to the refresh period,
    // and a success starts over.
    #[test]
    fn a_failing_crewmate_backs_off_and_a_success_resets_it() {
        let last = Last::default();
        let t0 = Instant::now();
        let mut waits = vec![];
        let mut now = t0;
        for _ in 0..6 {
            last.fail("c", now);
            let retry = (0u64..=REFRESH_EVERY.as_secs())
                .find(|s| last.due("c", now + Duration::from_secs(*s)))
                .unwrap();
            waits.push(retry);
            now += Duration::from_secs(retry);
        }
        assert_eq!(waits, [30, 60, 120, 240, 300, 300], "{waits:?}");
        last.fail("c", now);
        assert!(
            !last.due("c", now + Duration::from_secs(1)),
            "after a failure it waits"
        );
        last.set("c", &Applied::default(), now);
        assert!(!last.due("c", now + Duration::from_secs(1)));
        assert!(last.due("c", now + REFRESH_EVERY));
        last.fail("c", now);
        assert!(last.due("c", now + TICK_EVERY), "the count started over");
    }

    #[test]
    fn a_crewmate_is_due_for_its_first_apply_and_then_every_refresh_period() {
        let last = Last::default();
        let t0 = Instant::now();
        assert!(last.due("c", t0));
        let a = Applied::default();
        assert!(last.set("c", &a, t0), "the first set is new");
        assert!(!last.due("c", t0 + REFRESH_EVERY - Duration::from_secs(1)));
        assert!(last.due("c", t0 + REFRESH_EVERY));
        assert!(
            !last.set("c", &a, t0 + REFRESH_EVERY),
            "the same set is not news"
        );
        assert!(
            !last.due("c", t0 + REFRESH_EVERY + Duration::from_secs(1)),
            "the clock restarts at each apply"
        );
        let mut other = a.clone();
        other.ports.push(8080);
        assert!(last.set("c", &other, t0 + REFRESH_EVERY));
        last.forget("c");
        assert!(last.due("c", t0));
    }
}
