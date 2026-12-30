//! `crew_toolchain_status` and `crew_toolchain_record`: the Rust toolchains of a crew server's shared `RUSTUP_HOME`
//! (`crew::toolchain`, #990).
//!
//! * `crew_toolchain_status` is read-only, for every client (a phone included): what the shared home holds, and what
//!   the projects of the crew pin that it lacks, each with the `atlas crew toolchain sync` line that fixes it. A
//!   server without isolation has no shared home (`isolated: false`): its crewmates run the crew user's own rustup.
//! * `crew_toolchain_record` is what `atlas crew toolchain sync` tells hostd once it installed something (hostd, as the
//!   crew user, cannot write the home itself): the audit line `toolchain_synced`, written for the owner's connection
//!   only. It changes nothing on disk.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::crew::project;
use crate::crew::toolchain::{self, RustPin};
use crate::server::Hub;
use atlas_core::progress::Failure;

/// The reply of `crew_toolchain_status`.
pub(crate) fn status(hub: &Hub) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    let Some(setup) = store.isolation() else {
        return Ok(json!({"isolated": false}));
    };
    let installed = toolchain::read_installed(&setup.rustup_home);
    // The shared home is `<rust dir>/rustup` beside `<rust dir>/cargo/bin`, where `sync` puts the proxies.
    let rust_dir = setup.rustup_home.parent();
    // tree-access: a stat of the shared Rust home, owned by the crew user; no crewmate can write it
    let proxies = rust_dir.is_some_and(|r| r.join("cargo/bin/rustup").is_file());
    let mut seen = BTreeSet::new();
    let mut projects = vec![];
    for crewmate in store.list_crewmates() {
        let Some(iso) = store.isolated(&crewmate.id) else {
            continue;
        };
        let Ok(work) = project::current_work_dir(&hub.crew.dir, &crewmate, None, Some(&iso)) else {
            continue;
        };
        let Ok(Some((pin, file))) = RustPin::read(&work) else {
            continue;
        };
        if !seen.insert(serde_json::to_string(&pin).unwrap_or_default()) {
            continue;
        }
        let missing = pin.missing(&installed);
        projects.push(json!({
            "file": file,
            "channel": pin.channel,
            "components": pin.components,
            "targets": pin.targets,
            "missing": missing,
            "met": missing.is_empty(),
            "fix": pin.sync_command(),
        }));
    }
    Ok(json!({
        "isolated": true,
        "rustup_home": setup.rustup_home,
        "proxies": proxies,
        "toolchains": installed
            .iter()
            .map(|t| json!({"name": t.name, "components": t.components().collect::<Vec<_>>()}))
            .collect::<Vec<_>>(),
        "projects": projects,
    }))
}

/// `crew_toolchain_record`: audit what `atlas crew toolchain sync` installed. Only the owner's connections: the
/// desktop (or the CLI over the local socket) and the owner's Telegram chat; never a phone or a crewmate's process.
pub(crate) fn record(
    hub: &Hub,
    origin: &str,
    channel: &str,
    components: &[String],
    targets: &[String],
) -> Result<Value, Failure> {
    if !crate::crew::voice::is_owner(origin) {
        return Err("only the owner can record a toolchain sync".into());
    }
    let pin = RustPin::new(channel, components, targets).map_err(Failure::from)?;
    hub.crew.audit.record(
        None,
        "toolchain_synced",
        json!({
            "channel": pin.channel,
            "components": pin.components,
            "targets": pin.targets,
            "origin": origin,
        }),
    );
    Ok(json!({}))
}
