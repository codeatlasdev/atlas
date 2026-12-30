//! The first mate (#1259): `crewmate_set_first_mate` marks the crewmate that takes what names no crewmate, `crew_send` is the
//! message that names none (the phone's quick send, the desktop's "New task"). Telegram resolves it the same way
//! (`store::first_mate`). The first mate only receives: what it hands to the others goes through `delegate` and its policy.

use serde_json::{Value, json};

use super::super::approval::owner_only;
use super::super::attachments::Sent;
use super::super::events;
use super::super::store::first_mate::FirstMate;
use super::tasks::{self, Marks};
use super::{groups, status};
use crate::server::Hub;
use atlas_core::progress::Coded;
use atlas_core::progress::Failure;

/// `crew.first_mate.ask`: nobody is the first mate and there is more than one crewmate to choose from.
pub(crate) const ASK: &str = "crew.first_mate.ask";
/// `crew.first_mate.nobody`: there is no crewmate to take the message.
pub(crate) const NOBODY: &str = "crew.first_mate.nobody";

fn named(choices: &[crate::crew::store::Crewmate]) -> Value {
    json!(
        choices
            .iter()
            .map(|c| json!({"id": c.id, "name": c.name}))
            .collect::<Vec<_>>()
    )
}

/// `CrewmateSetFirstMate`: `id` is the crewmate that takes the messages that name none, in the group it is in (a
/// crewmate in no group: for the whole server); `null` takes the mark off `group` (absent: the crewmates in no group).
/// Owner clients only: a crewmate's own process is refused (`crew.approval.forbidden`).
pub(crate) fn set(
    hub: &Hub,
    id: Option<String>,
    group: Option<String>,
    origin: &str,
) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    owner_only(origin, "choose the first mate")?;
    let store = &hub.crew.store;
    if let Some(id) = &id {
        store
            .load_crewmate(id)
            .map_err(|_| format!("crewmate {id} not found"))?;
        // An archived crewmate takes no tasks: it cannot be the one that receives them.
        if hub.crew.is_archived(id) {
            return Err(status::archived(id).into());
        }
    } else if let Some(g) = &group
        && !store.group_exists(g)
    {
        return Err(groups::not_found(g).into());
    }
    let scope = match &id {
        Some(id) => store.group_of(id),
        None => group.clone(),
    };
    let changed = store
        .set_first_mate(id.as_deref(), group.as_deref())
        .map_err(|e| format!("first mate: {e}"))?;
    hub.crew.audit.record(
        id.as_deref(),
        if id.is_some() {
            "first_mate_set"
        } else {
            "first_mate_cleared"
        },
        json!({"group": scope, "device": origin}),
    );
    // The `first_mate` of the crewmate before and the one now changed: every client reads the list again.
    for c in &changed {
        hub.broadcast(events::crewmate_updated(c));
    }
    Ok(json!({"first_mate": id, "group": scope}))
}

/// `CrewSend`: a task for whoever takes what names no crewmate in `group` (absent: the whole server): its first mate, or
/// the only crewmate there is. Refused with `crew.first_mate.ask` (and the `choices`) when there are several and none is
/// marked, and nothing is queued. Replies `{task, crewmate: {id, name}, first_mate}`: who has it, so a misrouted message is
/// visible at once.
#[allow(clippy::too_many_arguments)]
pub(crate) fn send(
    hub: &Hub,
    prompt: String,
    group: Option<String>,
    source: String,
    tz: Option<String>,
    attachments: Vec<Sent>,
    marks: Marks<'_>,
) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    let store = &hub.crew.store;
    if let Some(g) = &group
        && !store.group_exists(g)
    {
        return Err(groups::not_found(g).into());
    }
    let who = match store.resolve_first_mate(group.as_deref()) {
        FirstMate::Is(c) => c,
        FirstMate::Ask { choices, archived } => {
            let mut args = json!({"choices": named(&choices), "group": group});
            if let Some(name) = &archived {
                args["archived"] = json!(name);
            }
            return Err(Coded::new(
                ASK,
                args,
                "no first mate is set and there is more than one crewmate: name one, or make one the first mate",
            )
            .into());
        }
        FirstMate::Nobody => {
            return Err(Coded::new(
                NOBODY,
                json!({"group": group}),
                "there is no crewmate to take this: recruit one first",
            )
            .into());
        }
    };
    let marked = store.is_first_mate(&who.id);
    let mut reply = tasks::send_task(hub, who.id.clone(), prompt, source, tz, attachments, marks)?;
    reply["crewmate"] = json!({"id": who.id, "name": who.name});
    reply["first_mate"] = json!(marked);
    Ok(reply)
}
