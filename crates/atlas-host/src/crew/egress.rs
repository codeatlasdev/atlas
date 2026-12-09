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
use serde_json::json;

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
pub(crate) struct Last(Mutex<HashMap<String, (Applied, Instant)>>);

impl Last {
    fn due(&self, id: &str, now: Instant) -> bool {
        self.0
            .lock()
            .get(id)
            .is_none_or(|(_, at)| now.saturating_duration_since(*at) >= REFRESH_EVERY)
    }

    /// Remember `applied` as of `now`; whether it differs from the one before (the first is always new).
    fn set(&self, id: &str, applied: &Applied, now: Instant) -> bool {
        let mut all = self.0.lock();
        let changed = all.get(id).is_none_or(|(a, _)| a != applied);
        all.insert(id.to_string(), (applied.clone(), now));
        changed
    }

    pub(crate) fn forget(&self, id: &str) {
        self.0.lock().remove(id);
    }
}

/// A crewmate that something starts by itself: an enabled trigger of any kind. Its tasks have nobody at the keyboard,
/// so SSH is denied unless the owner says otherwise.
pub(crate) fn automatic(c: &Crewmate) -> bool {
    c.triggers.iter().any(|t| t.enabled)
}

/// What `c` may reach: its policy file's `egress` and, for what it leaves out, the default. A policy file that cannot
/// be read denies SSH (the owner's intent is unknown, and an unreadable file fails closed everywhere else too).
pub(crate) fn spec_for(hub: &Hub, c: &Crewmate) -> Spec {
    match hub.crew.policy.egress_of(&c.id) {
        Ok(e) => spec_of(e.as_ref(), automatic(c)),
        Err(_) => Spec {
            ssh: false,
            ..Spec::default()
        },
    }
}

/// Apply `c`'s egress now and, when it differs from what was applied before, record it. Blocking: the provisioning
/// service resolves names and loads the table. `Ok(None)`: this server has no per-crewmate chains.
pub(crate) fn sync(hub: &Hub, id: &str, why: &str) -> Result<Option<Applied>, String> {
    sync_at(hub, id, why, Instant::now())
}

pub(crate) fn sync_at(
    hub: &Hub,
    id: &str,
    why: &str,
    now: Instant,
) -> Result<Option<Applied>, String> {
    #[cfg(unix)]
    {
        use crate::crew::spawn::provision::ProvClient;
        let Some((setup, iso)) = hub.crew.store.isolation().zip(hub.crew.store.isolated(id)) else {
            return Ok(None);
        };
        let crewmate = hub
            .crew
            .store
            .load_crewmate(id)
            .map_err(|e| format!("cannot read crewmate {id}: {e}"))?;
        let spec = spec_for(hub, &crewmate);
        let applied = ProvClient::at(&setup.provision_socket)
            .set_egress(&iso.user, &spec)
            .map_err(|e| explain(&iso.user, &e))?;
        if hub.crew.egress.set(id, &applied, now) {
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
        let _ = (hub, id, why, now);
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
    for c in hub.crew.store.list_crewmates() {
        if hub.crew.egress.due(&c.id, now)
            && let Err(e) = sync_at(hub, &c.id, "refresh", now)
        {
            // i18n-ignore: log
            eprintln!("atlas crew: egress: {e}");
        }
    }
}

/// Keep the rules of every isolated crewmate fresh while hostd runs.
pub(crate) fn start(hub: std::sync::Weak<Hub>) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(TICK_EVERY);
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

#[cfg(test)]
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
