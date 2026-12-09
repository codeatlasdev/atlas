//! `crew_policy_get` / `crew_policy_set` (#681): the owner reads and replaces the rules hostd enforces
//! (`crew::policy`). Owner clients only: a connection that names itself `crewmate:<id>` is refused for both, and
//! a phone may read (`scope: read`) but never write.

use serde_json::{Value, json};

use crate::crew::policy::{self, Rule, Scope, defaults, egress::Egress, rule};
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
    let mut reply = json!({
        "scope": scope.name(),
        "id": scope.id(),
        "version": rule::VERSION,
        "rules": rules,
        "defaults": &*defaults::DEFAULTS,
        "error": error,
        "files": files,
    });
    if matches!(scope, Scope::Crew) {
        let required = hub.crew.policy.capture_sandbox_required();
        reply["capture_sandbox"] = json!(if required { "required" } else { "preferred" });
    }
    if let Scope::Crewmate(id) = scope {
        reply["egress"] = json!(hub.crew.policy.egress_of(id).ok().flatten());
        // What is applied to it: the section with `ssh` filled in from the crewmate's triggers.
        if let Ok(c) = hub.crew.store.load_crewmate(id) {
            let spec = crate::crew::egress::spec_for(hub, &c, false);
            reply["egress_effective"] = json!({
                "ssh": if spec.ssh { "allow" } else { "deny" },
                "deny_hosts": spec.deny_hosts,
                "allow_ports": spec.allow_ports,
            });
        }
    }
    reply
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
    egress: Option<Option<Value>>,
    capture_sandbox: Option<String>,
    origin: &str,
) -> Result<Value, Failure> {
    refuse_crewmate(origin)?;
    let scope = scope_of(hub, &scope, id.as_deref(), true)?;
    if capture_sandbox.is_some() && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "capture_sandbox",
            "unexpected",
            "only the crew's policy carries capture_sandbox".to_string(),
        )
        .into());
    }
    let capture_sandbox = match capture_sandbox.as_deref() {
        None => None,
        Some("required") => Some(rule::CaptureSandbox::Required),
        Some("preferred") => Some(rule::CaptureSandbox::Preferred),
        Some(other) => {
            return Err(invalid_argument(
                "capture_sandbox",
                "invalid",
                format!("capture_sandbox is required or preferred, not {other:?}"),
            )
            .into());
        }
    };
    if egress.as_ref().is_some_and(Option::is_some) && !matches!(scope, Scope::Crewmate(_)) {
        return Err(invalid_argument(
            "egress",
            "unexpected",
            "only a crewmate's own policy carries egress".to_string(),
        )
        .into());
    }
    let invalid = |text: String| Failure::from(invalid_argument("rules", "invalid_rule", text));
    let new = rules
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            serde_json::from_value::<Rule>(v).map_err(|e| invalid(format!("rule {}: {e}", i + 1)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // tree-access: builds the in-memory policy file value; nothing is opened here (the store writes it)
    let mut file = rule::File::new(new);
    let (old, old_egress, old_sandbox) = match hub.crew.policy.load(&scope) {
        policy::Loaded::Ok(f) => (f.rules, f.egress, f.capture_sandbox),
        // Missing, or unreadable and about to be replaced.
        _ => (vec![], None, None),
    };
    // Left out, it stays as it was: a client that edits rules does not loosen the browser's sandbox.
    file.capture_sandbox = capture_sandbox.or(old_sandbox);
    // Left out, the section stays as it was: a client that edits rules does not lift the owner's network rules.
    file.egress = match egress {
        None => old_egress.clone(),
        Some(None) => None,
        Some(Some(v)) => Some(serde_json::from_value::<Egress>(v).map_err(|e| {
            Failure::from(invalid_argument("egress", "invalid_egress", e.to_string()))
        })?),
    };
    file.check(false).map_err(|e| {
        let field = if e.starts_with("egress") {
            "egress"
        } else {
            "rules"
        };
        let reason = if field == "egress" {
            "invalid_egress"
        } else {
            "invalid_rule"
        };
        Failure::from(invalid_argument(field, reason, e))
    })?;
    hub.crew
        .policy
        .save(&scope, &file)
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
    let mut details = json!({
        "field": "policy",
        "scope": scope.name(),
        "id": scope.id(),
        "rule_ids": after,
        "added": added,
        "removed": removed,
        "changed": changed,
        "by": origin,
    });
    if matches!(scope, Scope::Crewmate(_)) && file.egress != old_egress {
        details["egress"] = json!(file.egress);
    }
    if matches!(scope, Scope::Crew) && file.capture_sandbox != old_sandbox {
        details["capture_sandbox"] = json!(file.capture_sandbox);
    }
    hub.crew.audit.record(
        match &scope {
            Scope::Crewmate(id) => Some(id.as_str()),
            _ => None,
        },
        "config_changed",
        details,
    );
    // A call waiting for a person is decided again under the new rules.
    hub.crew.approvals.bump(origin);
    let mut out = reply(hub, &scope);
    // The crewmate's network follows its file at once. The file is saved either way: a failure here is reported, and
    // the next task or refresh applies it again.
    if let Scope::Crewmate(id) = &scope {
        // Names are looked up and the table loaded: off the async worker's other work, like the provisioning calls.
        match crate::crew::egress::sync_blocking(hub, id, "policy", false) {
            Ok(applied) => out["egress_applied"] = json!(applied),
            Err(e) => out["egress_error"] = json!(e),
        }
    }
    Ok(out)
}
