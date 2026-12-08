//! `crew_policy_get` / `crew_policy_set` (#681): the owner reads and replaces the rules hostd enforces
//! (`crew::policy`). Owner clients only: a connection that names itself `crewmate:<id>` is refused for both, and
//! a phone may read (`scope: read`) but never write.

use serde_json::{Value, json};

use crate::crew::policy::{self, Rule, Scope, defaults, rule};
use crate::crew::store::groups::valid_id;
use crate::protocol::{Failure, invalid_argument};
use crate::server::Hub;

fn refuse_crewmate(origin: &str) -> Result<(), Failure> {
    if origin.starts_with("crewmate:") {
        return Err("only the owner can read or change the policy".into());
    }
    Ok(())
}

/// The file `scope` and `id` name. `exists`: a crewmate must be one of this server's (a write for an id nobody has
/// would leave a file nothing reads).
fn scope_of(hub: &Hub, scope: &str, id: Option<&str>, exists: bool) -> Result<Scope, Failure> {
    let bad = |field: &str, reason: &str, text: String| {
        Failure::from(invalid_argument(field, reason, text))
    };
    match (scope, id) {
        ("crew", None) => Ok(Scope::Crew),
        ("crew", Some(_)) => Err(bad(
            "id",
            "unexpected",
            "the crew's policy has no id".into(),
        )),
        ("project", Some(id)) => policy::project_key(&format!("https://{id}"))
            .map(Scope::Project)
            .ok_or_else(|| {
                bad(
                    "id",
                    "invalid",
                    format!("{id:?} is not a project key (github.com/<owner>/<repo>)"),
                )
            }),
        ("crewmate", Some(id)) => {
            if !valid_id(id) || (exists && hub.crew.store.load_crewmate(id).is_err()) {
                return Err(bad("id", "not_found", format!("crewmate {id} not found")));
            }
            Ok(Scope::Crewmate(id.to_string()))
        }
        ("project" | "crewmate", None) => Err(bad(
            "id",
            "missing",
            format!("the {scope} policy needs an id"),
        )),
        _ => Err(bad(
            "scope",
            "invalid",
            format!("scope is crew, project or crewmate, not {scope:?}"),
        )),
    }
}

/// What both commands reply: the file's rules as stored, the shipped defaults, the files that exist.
fn reply(hub: &Hub, scope: &Scope) -> Value {
    let (rules, error) = match hub.crew.policy.load(scope) {
        policy::Loaded::Missing => (vec![], None),
        policy::Loaded::Ok(f) => (f.rules, None),
        policy::Loaded::Unreadable(e) => (vec![], Some(e)),
    };
    let files: Vec<Value> = hub
        .crew
        .policy
        .list()
        .into_iter()
        .map(|f| json!({"scope": f.scope.name(), "id": f.scope.id(), "error": f.error}))
        .collect();
    json!({
        "scope": scope.name(),
        "id": scope.id(),
        "version": rule::VERSION,
        "rules": rules,
        "defaults": &*defaults::DEFAULTS,
        "error": error,
        "files": files,
    })
}

/// `CrewPolicyGet`
pub(crate) fn get(
    hub: &Hub,
    scope: Option<String>,
    id: Option<String>,
    origin: &str,
) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    let scope = scope_of(
        hub,
        scope.as_deref().unwrap_or("crew"),
        id.as_deref(),
        false,
    )?;
    Ok(reply(hub, &scope))
}

/// `CrewPolicySet`
pub(crate) fn set(
    hub: &Hub,
    scope: String,
    id: Option<String>,
    rules: Vec<Value>,
    origin: &str,
) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    let scope = scope_of(hub, &scope, id.as_deref(), true)?;
    let invalid = |text: String| Failure::from(invalid_argument("rules", "invalid_rule", text));
    let new = rules
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            serde_json::from_value::<Rule>(v).map_err(|e| invalid(format!("rule {}: {e}", i + 1)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // tree-access: builds the in-memory policy file value; nothing is opened here (the store writes it)
    let file = rule::File::new(new);
    file.check(false).map_err(invalid)?;
    let old = match hub.crew.policy.load(&scope) {
        policy::Loaded::Ok(f) => f.rules,
        // Missing, or unreadable and about to be replaced.
        _ => vec![],
    };
    hub.crew
        .policy
        .save(&scope, file.rules.clone())
        .map_err(|e| format!("policy: {e}"))?;

    let ids = |rules: &[Rule]| rules.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    let (before, after) = (ids(&old), ids(&file.rules));
    let added: Vec<_> = after.iter().filter(|i| !before.contains(i)).collect();
    let removed: Vec<_> = before.iter().filter(|i| !after.contains(i)).collect();
    let changed: Vec<_> = file
        .rules
        .iter()
        .filter(|r| old.iter().any(|o| o.id == r.id && o != *r))
        .map(|r| &r.id)
        .collect();
    hub.crew.audit.record(
        match &scope {
            Scope::Crewmate(id) => Some(id.as_str()),
            _ => None,
        },
        "config_changed",
        json!({
            "field": "policy",
            "scope": scope.name(),
            "id": scope.id(),
            "rule_ids": after,
            "added": added,
            "removed": removed,
            "changed": changed,
            "by": origin,
        }),
    );
    // A call waiting for a person is decided again under the new rules.
    hub.crew.approvals.bump(origin);
    Ok(reply(hub, &scope))
}
