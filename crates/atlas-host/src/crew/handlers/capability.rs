//! `capability_list`, `capability_set`, `crewmate_capability_set`, `capability_server_set` and
//! `capability_server_delete` (#704): the owner reads and writes the registry (`crew::capability`).
//!
//! Every write is the owner's: a connection that names itself `crewmate:<id>` is refused (`crew.approval.forbidden`, `approval::owner_only`),
//! and a phone may write only one crewmate's own grants (the wire's scope table, and again here). No value of a server's
//! `env` or `args` is in an audit line: they are the owner's text and may name a host or a project.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use crate::crew::actor::Actor;
use crate::crew::capability::{
    self, BUILTIN, CORE, Loaded, grant,
    server::{self, Server},
    store::Scope,
};
use crate::crew::events;
use crate::crew::store::{groups::valid_id, now_s};
use crate::protocol::Failure;
use crate::server::Hub;

pub const FORBIDDEN: &str = "crew.capability.forbidden";
pub const NOT_FOUND: &str = "crew.capability.not_found";
pub const INVALID: &str = "crew.capability.invalid";
pub const CORE_TOOL: &str = "crew.capability.core";
pub const LIMIT: &str = "crew.capability.limit";
pub const SECRET: &str = "crew.capability.secret";

pub(crate) fn forbidden_coded() -> Coded {
    Coded::new(
        FORBIDDEN,
        json!({}),
        "only the owner can read or change what crewmates may use",
    )
}

fn forbidden() -> Failure {
    forbidden_coded().into()
}

pub(crate) fn invalid_coded(field: &str, text: impl Into<String>) -> Coded {
    let text = text.into();
    Coded::new(INVALID, json!({"field": field}), text)
}

fn invalid(field: &str, text: impl Into<String>) -> Failure {
    invalid_coded(field, text).into()
}

pub(crate) fn not_found_coded(id: &str) -> Coded {
    Coded::new(NOT_FOUND, json!({"id": id}), format!("{id} not found"))
}

pub(crate) fn core_coded(text: &str) -> Coded {
    Coded::new(CORE_TOOL, json!({}), text)
}

pub(crate) fn limit_coded(max: usize) -> Coded {
    Coded::new(
        LIMIT,
        json!({"max": max}),
        format!("at most {max} entries or servers"),
    )
}

/// A server needs a secret the crewmate cannot lease (it has none of that name, or the owner revoked it).
pub(crate) fn secret_coded(server: &str, name: &str) -> Coded {
    Coded::new(
        SECRET,
        json!({"server": server, "name": name}),
        format!(
            "the server {server} needs the secret {name} and this crewmate cannot lease it: set it for the crewmate or its group (or restore it) first"
        ),
    )
}

/// A connection of a crewmate's own process never reads or writes the registry: the one owner-only check of every
/// command that changes what a crewmate may do (`crew.approval.forbidden`, #1073).
fn refuse_crewmate(origin: &str) -> Result<(), Failure> {
    crate::crew::approval::owner_only(origin, "read or change what crewmates may use")?;
    Ok(())
}

fn scope_of(hub: &Hub, scope: &str, id: Option<&str>) -> Result<Scope, Failure> {
    match (scope, id) {
        ("crew", None) => Ok(Scope::Crew),
        ("crew", Some(_)) => Err(invalid("id", "the crew's grants have no id")),
        ("project", Some(id)) => crate::crew::policy::project_key(&format!("https://{id}"))
            .map(Scope::Project)
            .ok_or_else(|| {
                invalid(
                    "id",
                    format!("{id:?} is not a project key (github.com/<owner>/<repo>)"),
                )
            }),
        ("team", Some(id)) => {
            if !valid_id(id) {
                return Err(invalid("id", "not a team id"));
            }
            // R1's teams: a grant is written for a team that exists (the file of a team deleted later stays on disk
            // and applies to nobody).
            if hub.crew.store.find_team(id).is_none() {
                return Err(super::org::team_not_found(id).into());
            }
            Ok(Scope::Team(id.to_string()))
        }
        ("crewmate", Some(id)) => {
            if !valid_id(id) || hub.crew.store.load_crewmate(id).is_err() {
                return Err(not_found_coded(id).into());
            }
            Ok(Scope::Crewmate(id.to_string()))
        }
        ("project" | "team" | "crewmate", None) => {
            Err(invalid("id", format!("the {scope} grants need an id")))
        }
        _ => Err(invalid(
            "scope",
            format!("scope is crew, project, team or crewmate, not {scope:?}"),
        )),
    }
}

fn file_json(f: &Loaded<grant::File>) -> Value {
    match f {
        Loaded::Missing => json!({"version": grant::VERSION, "grants": []}),
        Loaded::Ok(f) => json!(f),
        Loaded::Unreadable(_) => json!({"version": grant::VERSION, "grants": []}),
    }
}

fn error_of<T>(f: &Loaded<T>) -> Option<&str> {
    match f {
        Loaded::Unreadable(e) => Some(e),
        _ => None,
    }
}

/// `CapabilityList`
pub(crate) fn list(hub: &Hub, crewmate: Option<String>, origin: &str) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    list_value(&hub.crew.capabilities, &hub.crew.store, crewmate)
}

/// The reply of `capability_list`, from the files alone: `atlas hostd --crew-capabilities` reads it with hostd stopped.
pub(crate) fn list_value(
    caps: &capability::CapabilityStore,
    store: &crate::crew::store::CrewStore,
    crewmate: Option<String>,
) -> Result<Value, Failure> {
    let mut errors = vec![];
    let servers: Vec<Value> = caps
        .servers()
        .into_iter()
        .map(|(name, loaded)| match &loaded {
            Loaded::Ok(s) => {
                let mut v = json!(s);
                v["warnings"] = json!(s.warnings());
                v
            }
            Loaded::Unreadable(e) => {
                errors.push(json!({"file": format!("servers/{name}"), "error": e}));
                json!({"name": name, "error": e})
            }
            Loaded::Missing => json!({"name": name}),
        })
        .collect();
    let covering = match &crewmate {
        Some(id) => Some(capability::scope::of(
            store,
            &store.load_crewmate(id).map_err(|_| not_found_coded(id))?,
        )),
        None => None,
    };
    let grants: Vec<Value> = caps
        .all_grants()
        .into_iter()
        // One crewmate: only the files that cover it.
        .filter(|(scope, _)| covering.as_ref().is_none_or(|c| c.contains(scope)))
        .map(|(scope, loaded)| {
            if let Some(e) = error_of(&loaded) {
                errors.push(json!({"file": format!("{}/{}", scope.name(), scope.id().unwrap_or("")), "error": e}));
            }
            json!({
                "scope": scope.name(),
                "id": scope.id(),
                "file": file_json(&loaded),
                "error": error_of(&loaded),
            })
        })
        .collect();
    let mut out = json!({
        "version": 1,
        "builtin": BUILTIN.iter().map(|b| json!({"name": b.name, "group": b.group, "core": CORE.contains(&b.name)})).collect::<Vec<_>>(),
        "servers": servers,
        "grants": grants,
        "errors": errors,
    });
    if let Some(id) = crewmate {
        let c = store.load_crewmate(&id).map_err(|_| not_found_coded(&id))?;
        out["effective"] = json!(capability::effective(caps, store, &c));
    }
    Ok(out)
}

fn entries(values: Option<Vec<Value>>) -> Result<Vec<grant::Entry>, Failure> {
    values
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            serde_json::from_value::<grant::Entry>(v)
                .map_err(|e| invalid("set", format!("entry {}: {e}", i + 1)))
        })
        .collect()
}

/// What a `capability_set` changes.
pub(crate) struct Edit {
    pub set: Option<Vec<Value>>,
    pub remove: Option<Vec<String>>,
    /// Replace a grants file that cannot be read.
    pub replace: bool,
}

/// `CapabilitySet` and `CrewmateCapabilitySet`
pub(crate) fn set(
    hub: &Hub,
    scope: &str,
    id: Option<String>,
    edit: Edit,
    origin: &str,
) -> Result<Value, Failure> {
    let Edit {
        set,
        remove,
        replace,
    } = edit;
    refuse_crewmate(origin)?;
    // A phone changes one crewmate's own grants and nothing wider (the wire's scope table says the same), and never
    // replaces a file hostd cannot read.
    if origin.starts_with("phone:") && (scope != "crewmate" || replace) {
        return Err(forbidden());
    }
    let scope = scope_of(hub, scope, id.as_deref())?;
    let (set, remove) = (entries(set)?, remove.unwrap_or_default());
    if set.is_empty() && remove.is_empty() {
        return Err(invalid("set", "send set, remove, or both"));
    }
    let caps = &hub.crew.capabilities;
    let _writing = caps.lock();
    let mut backup = None;
    let old = match caps.grants(&scope) {
        Loaded::Ok(f) => f,
        // tree-access: not a path: the grants file's own type, empty
        Loaded::Missing => grant::File::default(),
        // A file hostd cannot read may hold denies it cannot see (a newer format, a rolled-back hostd, a bad edit): one
        // entry merged into nothing would drop them all. The owner replaces it on purpose, from a computer, and the old
        // text is kept.
        Loaded::Unreadable(why) if !replace => {
            return Err(invalid(
                "replace",
                format!(
                    "the grants file cannot be read ({why}); send replace: true from a computer to replace it (the old file is kept)"
                ),
            ));
        }
        Loaded::Unreadable(_) => {
            backup = caps
                .back_up_grants(&scope, now_s())
                .map_err(|e| Failure::from(format!("capabilities: {e}")))?;
            // tree-access: not a path: the grants file's own type, empty
            grant::File::default()
        }
    };
    let new = old.merged(set, &remove);
    new.check().map_err(|e| {
        if e.contains("core tool") {
            Failure::from(core_coded(&e))
        } else if e.contains("at most") && e.contains("entries") {
            Failure::from(limit_coded(grant::MAX_ENTRIES))
        } else {
            invalid("set", e)
        }
    })?;
    // A server that names secrets is granted to a crewmate only when it can lease each one now: the grant would
    // otherwise be a server that never renders. A wider scope cannot know the crewmate, so the render says it there.
    if let Scope::Crewmate(crewmate) = &scope {
        for g in new
            .grants
            .iter()
            .filter(|g| g.effect == grant::Effect::Allow && g.server.is_some())
            .filter(|g| old.grants.iter().all(|o| o != *g))
        {
            let name = g.server.as_deref().unwrap_or_default();
            if let Loaded::Ok(def) = caps.server(name)
                && let Some(missing) =
                    capability::missing_secrets(&hub.crew.store, crewmate, &def).first()
            {
                return Err(secret_coded(name, missing).into());
            }
        }
    }
    caps.save_grants(&scope, &new)
        .map_err(|e| Failure::from(format!("capabilities: {e}")))?;
    let ids = |f: &grant::File| f.grants.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
    let (before, after) = (ids(&old), ids(&new));
    let added: Vec<_> = after.iter().filter(|i| !before.contains(i)).collect();
    let removed: Vec<_> = before.iter().filter(|i| !after.contains(i)).collect();
    let changed: Vec<_> = new
        .grants
        .iter()
        .filter(|g| old.grants.iter().any(|o| o.id == g.id && o != *g))
        .map(|g| &g.id)
        .collect();
    hub.crew.audit.record(
        match &scope {
            Scope::Crewmate(id) => Some(id.as_str()),
            _ => None,
        },
        "capability_changed",
        json!({
            "scope": scope.name(),
            "id": scope.id(),
            "added": added,
            "removed": removed,
            "changed": changed,
            "replaced_unreadable": backup,
            "by": origin,
            "actor": Actor::from_origin(origin).to_value(),
        }),
    );
    // A call waiting for a person is decided again under the new grants.
    hub.crew.approvals.bump(origin);
    hub.broadcast(events::capability_changed(scope.name(), scope.id()));
    let mut out = json!({"scope": scope.name(), "id": scope.id(), "file": new});
    if let Scope::Crewmate(id) = &scope
        && let Ok(c) = hub.crew.store.load_crewmate(id)
    {
        out["effective"] = json!(capability::effective(caps, &hub.crew.store, &c));
    }
    Ok(out)
}

/// `CapabilityServerSet`
pub(crate) fn server_set(hub: &Hub, definition: Value, origin: &str) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    if origin.starts_with("phone:") {
        return Err(forbidden());
    }
    let mut def: Server = serde_json::from_value(definition)
        .map_err(|e| invalid("definition", format!("definition: {e}")))?;
    def.check().map_err(|e| invalid("definition", e))?;
    let caps = &hub.crew.capabilities;
    let _writing = caps.lock();
    let others = caps.server_names();
    if let Some(clash) = others
        .iter()
        .find(|n| **n != def.name && server::ambiguous(n, &def.name))
        .cloned()
        .or_else(|| {
            server::ambiguous(capability::OWN, &def.name).then(|| capability::OWN.to_string())
        })
    {
        return Err(invalid(
            "name",
            format!(
                "{} cannot be told apart from {clash} in the tool names an engine reports (omp writes a - as _ and joins the server and the tool with one _)",
                def.name
            ),
        ));
    }
    let existing = match caps.server(&def.name) {
        Loaded::Ok(s) => Some(s),
        _ => None,
    };
    if existing.is_none() && !others.contains(&def.name) && others.len() >= server::MAX_SERVERS {
        return Err(limit_coded(server::MAX_SERVERS).into());
    }
    let now = now_s();
    def.created_at = existing.as_ref().map_or(now, |s| s.created_at);
    def.updated_at = now;
    caps.save_server(&def)
        .map_err(|e| Failure::from(format!("capabilities: {e}")))?;
    let fields: Vec<&str> = match &existing {
        None => vec![],
        Some(old) => [
            ("label", old.label != def.label),
            ("command", old.command != def.command),
            ("args", old.args != def.args),
            ("env", old.env != def.env),
            ("secrets", old.secrets != def.secrets),
            ("tools", old.tools != def.tools),
            ("trusted_output", old.trusted_output != def.trusted_output),
        ]
        .into_iter()
        .filter_map(|(f, changed)| changed.then_some(f))
        .collect(),
    };
    hub.crew.audit.record(
        None,
        "mcp_server_changed",
        json!({
            "name": def.name,
            "change": if existing.is_some() { "updated" } else { "added" },
            "fields": fields,
            "trusted_output": def.trusted_output,
            // Names, never values: the owner's own list of what the server may lease.
            "secrets": def.secrets,
            "by": origin,
            "actor": Actor::from_origin(origin).to_value(),
        }),
    );
    hub.crew.approvals.bump(origin);
    hub.broadcast(events::capability_changed("server", Some(&def.name)));
    let mut out = json!(def);
    out["warnings"] = json!(def.warnings());
    Ok(out)
}

/// `CapabilityServerDelete`
pub(crate) fn server_delete(hub: &Hub, name: &str, origin: &str) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    if origin.starts_with("phone:") {
        return Err(forbidden());
    }
    let caps = &hub.crew.capabilities;
    let _writing = caps.lock();
    let deleted = caps
        .delete_server(name)
        .map_err(|e| Failure::from(format!("capabilities: {e}")))?;
    if !deleted {
        return Err(not_found_coded(name).into());
    }
    hub.crew.audit.record(
        None,
        "mcp_server_changed",
        json!({
            "name": name,
            "change": "deleted",
            "fields": [],
            "by": origin,
            "actor": Actor::from_origin(origin).to_value(),
        }),
    );
    hub.crew.approvals.bump(origin);
    hub.broadcast(events::capability_changed("server", Some(name)));
    Ok(json!({}))
}
