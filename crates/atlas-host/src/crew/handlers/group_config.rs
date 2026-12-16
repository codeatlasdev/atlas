//! What a group carries for its members (#805): `group_instructions`, `group_instructions_set`, `group_secrets`,
//! `group_secret_set`, `group_secret_delete` and `group_defaults_set`. The files and the limits are in
//! `store::group_config`; this is the replies, the audit and the `group_changed` push.
//!
//! A secret's value goes from the request to `secrets.json` and nowhere else: not into the reply, not into the
//! audit (the name only), not into the event.

use serde_json::{Value, json};

use super::super::events;
use super::super::store::group_config::GroupDefaults;
use super::super::store::groups::GroupError;
use super::super::store::secrets::Owner;
use super::super::triggers;
use super::groups::{failure, group_json, members_of};
use super::secrets;
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

/// Check a defaults object against what a new crewmate could start with: the same rules `crewmate_create`
/// applies (a mode the engine can ask under, `bypass` only when the crew allows it, known author kinds).
fn check_defaults(hub: &Hub, d: &GroupDefaults) -> Result<(), Failure> {
    let bad = |field: &'static str, reason: String| -> Failure {
        invalid_argument("defaults", "invalid", format!("{field}: {reason}")).into()
    };
    if let Some(engine) = &d.engine
        && !matches!(
            engine.kind.as_str(),
            "claude" | "codex" | "opencode" | "omp"
        )
        && engine.kind != crate::crew::agui::engine::KIND
    {
        return Err(bad("engine", format!("unknown engine '{}'", engine.kind)));
    }
    if let Some(engine) = &d.engine {
        crate::crew::engine::settings::check(engine).map_err(|e| bad("engine", e))?;
    }
    super::crewmates::parse_mode(
        hub,
        d.mode.map(|m| m.as_str()),
        d.engine.as_ref().map(|e| e.kind.as_str()),
    )
    .map_err(|e| bad("mode", e))?;
    if let Some(authors) = &d.authors {
        triggers::check_authors(authors).map_err(|e| bad("authors", e))?;
    }
    Ok(())
}

pub(crate) fn handle(hub: &Hub, cmd: HostCmd) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    match cmd {
        HostCmd::GroupInstructions { id } => {
            store.load_group(&id).map_err(failure)?;
            Ok(json!({"id": id, "text": store.group_instructions(&id)}))
        }
        HostCmd::GroupInstructionsSet { id, text } => {
            let before = store.set_group_instructions(&id, &text).map_err(failure)?;
            if before != text {
                // The sizes, not the text: it can be pages long, and the file is where to read it.
                hub.crew.audit.record(
                    None,
                    "group_updated",
                    json!({
                        "id": id, "field": "instructions",
                        "from_chars": before.chars().count(), "to_chars": text.chars().count(),
                    }),
                );
                hub.broadcast(events::group_changed(&id));
            }
            reply(hub, &id)
        }
        HostCmd::GroupSecrets { id } => {
            store.load_group(&id).map_err(failure)?;
            let secrets = secrets::list_json(hub, &Owner::Group(id));
            let names: Vec<&Value> = secrets.iter().map(|s| &s["name"]).collect();
            Ok(json!({"names": names, "secrets": secrets}))
        }
        HostCmd::GroupSecretSet {
            id,
            key,
            value,
            mode,
            description,
            allow_print,
        } => {
            store.load_group(&id).map_err(failure)?;
            secrets::put(
                hub,
                &Owner::Group(id),
                &key,
                &value,
                (mode.as_deref(), description.as_deref(), allow_print),
            )?;
            Ok(json!({}))
        }
        HostCmd::GroupSecretDelete { id, key } => {
            let owner = Owner::Group(id.clone());
            // The records of its members are scrubbed with the value that is about to go (`crew::knowledge`).
            super::super::knowledge::group_secrets_changing(hub, &id);
            if store.delete_secret(&owner, &key).map_err(failure)? {
                hub.crew.secrets.end_secret("group", &id, &key);
                hub.crew
                    .audit
                    .record(None, "group_secret_deleted", json!({"id": id, "name": key}));
                hub.broadcast(events::group_changed(&id));
            }
            Ok(json!({}))
        }
        HostCmd::GroupDefaultsSet { id, defaults } => {
            store.load_group(&id).map_err(failure)?;
            check_defaults(hub, &defaults)?;
            let before = store.set_group_defaults(&id, &defaults).map_err(failure)?;
            if before != defaults {
                hub.crew.audit.record(
                    None,
                    "group_updated",
                    json!({"id": id, "field": "defaults", "from": before, "to": defaults}),
                );
                hub.broadcast(events::group_changed(&id));
            }
            reply(hub, &id)
        }
        _ => Err("not a group config command".into()),
    }
}

fn reply(hub: &Hub, id: &str) -> Result<Value, Failure> {
    let g = hub
        .crew
        .store
        .load_group(id)
        .map_err(|e: GroupError| failure(e))?;
    Ok(group_json(hub, &g, &members_of(hub, id)))
}
