//! Whether an isolated crewmate's engine runs in a configuration directory hostd owns (R16, #713): codex's
//! `CODEX_HOME` ([`codex_home`]) and opencode's `XDG_CONFIG_HOME` ([`opencode_home`]). What the gate of those engines
//! (a hook, a plugin) is worth against an agent that can write its own configuration is the whole question
//! [`crate::crew::approval::unattended_ok`] answers, and this module is what it asks.
//!
//! The answer is kept in `hub.crew.unsealed` (id to engine) for `info`, the crewmate list and `atlas crew status`: the
//! list and the admission of a task only look ([`is_sealed`]); a crewmate's creation, its turns, its first unattended
//! task and the repair at hostd's start render ([`prepare`]).

use super::{codex_home, opencode_home};
use crate::crew::spawn::layout::Isolated;
use crate::crew::store::{Crewmate, EngineConfig};
use crate::server::Hub;

/// Which engine's directory the crewmate's engine needs sealed, when it has one: `Some` for an isolated crewmate on an
/// engine hostd gates from inside the agent (codex, opencode). `None` for the rest.
fn target<'a>(hub: &Hub, c: &'a Crewmate) -> Option<(Isolated, &'a EngineConfig)> {
    let e = c.engine.as_ref()?;
    matches!(
        super::gate_of(&e.kind),
        Some("pre_tool_use_hook" | "plugin")
    )
    .then_some(())?;
    Some((hub.crew.store.isolated(&c.id)?, e))
}

fn dir_of(kind: &str, iso: &Isolated) -> std::path::PathBuf {
    if kind == "opencode" {
        opencode_home::dir(&iso.runtime())
    } else {
        iso.codex_home()
    }
}

fn is_sealed_dir(kind: &str, dir: &std::path::Path) -> bool {
    if kind == "opencode" {
        opencode_home::sealed(dir)
    } else {
        codex_home::sealed(dir)
    }
}

fn remember(hub: &Hub, c: &Crewmate, kind: &str, sealed: bool) {
    let mut unsealed = hub.crew.unsealed.lock();
    if sealed {
        unsealed.remove(&c.id);
    } else {
        unsealed.insert(c.id.clone(), kind.to_string());
    }
}

/// Whether the engine of `c` runs in a sealed directory: `None` for a crewmate this does not concern. Reads metadata only,
/// so the crewmate list and the admission of a task never write to disk.
pub(crate) fn is_sealed(hub: &Hub, c: &Crewmate) -> Option<bool> {
    let (iso, e) = target(hub, c)?;
    let ok = is_sealed_dir(&e.kind, &dir_of(&e.kind, &iso));
    remember(hub, c, &e.kind, ok);
    Some(ok)
}

/// [`is_sealed`] after rendering hostd's files: what a crewmate's creation, its first unattended task and the repair at
/// start ask, so the directory is ready before anything asks whether an unattended task may run.
pub(crate) fn prepare(hub: &Hub, c: &Crewmate) -> Option<bool> {
    let (iso, e) = target(hub, c)?;
    let dir = dir_of(&e.kind, &iso);
    let ok = if e.kind == "opencode" {
        opencode_home::ensure(&dir, e, None)
    } else {
        codex_home::ensure(&dir, e)
    };
    remember(hub, c, &e.kind, ok);
    Some(ok)
}

/// What hostd does at start for every isolated codex or opencode crewmate whose directory is not sealed (a server updated
/// from before the directory existed, or before the names in it did): renders it, and for codex, whose home the root
/// helper makes, asks the helper to provision the crewmate again first when hostd cannot (idempotent: it makes the
/// directory and the modes of the layout). A helper that cannot (an older binary still running as the unit) leaves it
/// unsealed, which the list, `info` and `atlas crew status` say, with the command that updates the helper.
#[cfg(unix)]
pub(crate) fn repair(hub: &Hub) {
    let Some(setup) = hub.crew.store.isolation() else {
        return;
    };
    let prov = crate::crew::spawn::provision::ProvClient::at(&setup.provision_socket);
    for c in hub.crew.store.list_crewmates() {
        if prepare(hub, &c) != Some(false) {
            continue;
        }
        if let Some(iso) = hub.crew.store.isolated(&c.id)
            && let Err(e) = prov.provision(&iso.user)
        {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {}: the root helper did not provision its engine directory: {e}",
                c.id
            );
            continue;
        }
        prepare(hub, &c);
    }
}

#[cfg(not(unix))]
pub(crate) fn repair(_hub: &Hub) {}
