//! A crewmate's and a group's secrets, as the owner manages them (R8, #705): `crewmate_secret_set`, `crewmate_secrets`,
//! `crew_secret_revoke`, `crew_secret_restore` and `crew_secret_mode_set` (the group's own `group_secret_*` commands are
//! in `group_config`, and share [`put`] and [`list_json`]). The files are `store::secrets`, the leases and the read path
//! `crew::secrets`; this is the replies, the coded refusals, the audit and the push.
//!
//! No reply, event or audit line carries a value, and a crewmate's own connection changes none of it
//! (`approval::owner_only`, `crew.approval.forbidden`).

use serde_json::{Value, json};

use super::super::approval::owner_only;
use super::super::events;
use super::super::secrets::unknown;
use super::super::store::secrets::{Change, Delivery, Info, Owner, Put};
use super::groups::failure;
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

/// A secret as a client lists it: names and state, never the value. `leases` is how many tasks hold a live lease on it.
pub(crate) fn info_json(hub: &Hub, owner: &Owner, i: &Info) -> Value {
    let now = hub.crew.audit.now();
    let leases = hub.crew.secrets.count(now, i.owner, owner.id(), &i.name);
    let mut v = json!({
        "name": i.name,
        "scope": i.owner,
        "mode": i.delivery.as_str(),
        "revoked": i.meta.revoked,
        "allow_print": i.meta.allow_print,
        "leases": leases,
    });
    if let Some(d) = &i.meta.description {
        v["description"] = json!(d);
    }
    if i.meta.created_at != 0 {
        v["created_at"] = json!(i.meta.created_at);
    }
    v
}

/// The secrets of `owner` as `[info_json]`.
pub(crate) fn list_json(hub: &Hub, owner: &Owner) -> Vec<Value> {
    hub.crew
        .store
        .list_secrets(owner)
        .iter()
        .map(|i| info_json(hub, owner, i))
        .collect()
}

fn delivery(mode: Option<&str>) -> Result<Option<Delivery>, Failure> {
    mode.map(|m| {
        Delivery::parse(m).ok_or_else(|| {
            Failure::from(invalid_argument(
                "mode",
                "invalid",
                "mode: must be lease or env",
            ))
        })
    })
    .transpose()
}

/// What the owner's secrets are about to be (or just were) changed to: the stored text of what its crewmates wrote.
fn knowledge_scrub(hub: &Hub, owner: &Owner) {
    match owner {
        Owner::Crewmate(id) => super::super::knowledge::secrets_changing(hub, id),
        Owner::Group(id) => super::super::knowledge::group_secrets_changing(hub, id),
    }
}

/// Store one secret of `owner` and say so in the audit (the name and the mode, never the value).
pub(crate) fn put(
    hub: &Hub,
    owner: &Owner,
    key: &str,
    value: &str,
    (mode, description, allow_print): (Option<&str>, Option<&str>, Option<bool>),
) -> Result<(), Failure> {
    let delivery = delivery(mode)?;
    // The records of the crewmate (or of a group's members) are scrubbed with the value that is about to change, and
    // with the new one after (`crew::knowledge`).
    knowledge_scrub(hub, owner);
    hub.crew
        .store
        .put_secret(
            owner,
            key,
            &Put {
                value,
                delivery,
                description,
                allow_print,
            },
        )
        .map_err(failure)?;
    knowledge_scrub(hub, owner);
    let mode = hub
        .crew
        .store
        .list_secrets(owner)
        .into_iter()
        .find(|i| i.name == key)
        .map(|i| i.delivery.as_str());
    match owner {
        Owner::Crewmate(id) => hub.crew.audit.record(
            Some(id),
            "secret_set",
            json!({"name": key, "mode": mode, "allow_print": allow_print}),
        ),
        Owner::Group(id) => hub.crew.audit.record(
            None,
            "group_secret_set",
            json!({"id": id, "name": key, "mode": mode, "allow_print": allow_print}),
        ),
    }
    if let Owner::Group(id) = owner {
        hub.broadcast(events::group_changed(id));
    }
    Ok(())
}

fn owner_of(crewmate: Option<String>, group: Option<String>) -> Result<Owner, Failure> {
    match (crewmate, group) {
        (Some(id), None) => Ok(Owner::Crewmate(id)),
        (None, Some(id)) => Ok(Owner::Group(id)),
        _ => Err(invalid_argument(
            "crewmate",
            "invalid",
            "name exactly one of crewmate and group",
        )
        .into()),
    }
}

fn audit_line(hub: &Hub, owner: &Owner, kind: &str, fields: Value) {
    let mut f = fields;
    f["scope"] = json!(owner.scope());
    match owner {
        Owner::Crewmate(id) => hub.crew.audit.record(Some(id), kind, f),
        Owner::Group(id) => {
            f["id"] = json!(id);
            hub.crew.audit.record(None, kind, f);
        }
    }
}

fn changed(hub: &Hub, owner: &Owner) {
    if let Owner::Group(id) = owner {
        hub.broadcast(events::group_changed(id));
    }
}

pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    owner_only(origin, "change a crew's secrets")?;
    let store = &hub.crew.store;
    match cmd {
        HostCmd::CrewmateSecretSet {
            id,
            key,
            value,
            mode,
            description,
            allow_print,
        } => {
            store
                .load_crewmate(&id)
                .map_err(|_| Failure::from(format!("crewmate {id} not found")))?;
            put(
                hub,
                &Owner::Crewmate(id),
                &key,
                &value,
                (mode.as_deref(), description.as_deref(), allow_print),
            )?;
            Ok(json!({}))
        }
        HostCmd::CrewmateSecrets { id } => {
            store
                .load_crewmate(&id)
                .map_err(|_| Failure::from(format!("crewmate {id} not found")))?;
            let inherited = store
                .group_id_of(&id)
                .map(|g| list_json(hub, &Owner::Group(g)))
                .unwrap_or_default();
            Ok(json!({"secrets": list_json(hub, &Owner::Crewmate(id)), "inherited": inherited}))
        }
        HostCmd::CrewSecretRevoke {
            crewmate,
            group,
            name,
        } => {
            let owner = owner_of(crewmate, group)?;
            match store.revoke_secret(&owner, &name).map_err(failure)? {
                Change::Unknown => return Err(unknown(&name).into()),
                Change::Same => {}
                Change::Done => {
                    let ended = hub
                        .crew
                        .secrets
                        .end_secret(owner.scope(), owner.id(), &name);
                    audit_line(
                        hub,
                        &owner,
                        "secret_revoked",
                        json!({"name": name, "by": origin, "leases_ended": ended}),
                    );
                    changed(hub, &owner);
                }
            }
            Ok(json!({}))
        }
        HostCmd::CrewSecretRestore {
            crewmate,
            group,
            name,
        } => {
            let owner = owner_of(crewmate, group)?;
            match store.restore_secret(&owner, &name).map_err(failure)? {
                Change::Unknown => return Err(unknown(&name).into()),
                Change::Same => {}
                Change::Done => {
                    audit_line(
                        hub,
                        &owner,
                        "secret_restored",
                        json!({"name": name, "by": origin}),
                    );
                    changed(hub, &owner);
                }
            }
            Ok(json!({}))
        }
        HostCmd::CrewSecretModeSet {
            crewmate,
            group,
            name,
            mode,
            all,
        } => {
            let owner = owner_of(crewmate, group)?;
            let to = delivery(Some(&mode))?.unwrap_or(Delivery::Lease);
            let names: Vec<String> = if all {
                store
                    .list_secrets(&owner)
                    .into_iter()
                    .map(|i| i.name)
                    .collect()
            } else {
                vec![name.clone()]
            };
            let mut moved = Vec::new();
            for n in &names {
                let from = store
                    .list_secrets(&owner)
                    .into_iter()
                    .find(|i| &i.name == n)
                    .map(|i| i.delivery);
                match store.set_secret_delivery(&owner, n, to).map_err(failure)? {
                    Change::Unknown => return Err(unknown(n).into()),
                    Change::Same => {}
                    Change::Done => {
                        moved.push(n.clone());
                        audit_line(
                            hub,
                            &owner,
                            "secret_mode_changed",
                            json!({"name": n, "from": from.map(Delivery::as_str), "to": to.as_str(), "by": origin}),
                        );
                    }
                }
            }
            if !moved.is_empty() {
                changed(hub, &owner);
            }
            Ok(json!({"moved": moved}))
        }
        _ => Err("not a secrets command".into()),
    }
}
