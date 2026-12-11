//! `crew_policy_get` / `crew_policy_set` (#681): the owner reads and replaces the rules hostd enforces
//! (`crew::policy`). Owner clients only: a connection that names itself `crewmate:<id>` is refused for both, and
//! a phone may read (`scope: read`) but never write.

use serde_json::{Value, json};

use crate::crew::actor::Actor;
use crate::crew::budget::Limits as Budget;
use crate::crew::notify::policy::Policy;
use crate::crew::policy::delegation::Delegation;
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
        ("team", Some(id)) => {
            // `exists`: a write for a team nobody has would leave a file nothing reads.
            if !valid_id(id) || (exists && hub.crew.store.find_team(id).is_none()) {
                return Err(bad("id", "not_found", format!("team {id} not found")));
            }
            Ok(Scope::Team(id.to_string()))
        }
        ("crewmate", Some(id)) => {
            if !valid_id(id) || (exists && hub.crew.store.load_crewmate(id).is_err()) {
                return Err(bad("id", "not_found", format!("crewmate {id} not found")));
            }
            Ok(Scope::Crewmate(id.to_string()))
        }
        ("project" | "team" | "crewmate", None) => Err(bad(
            "id",
            "missing",
            format!("the {scope} policy needs an id"),
        )),
        _ => Err(bad(
            "scope",
            "invalid",
            format!("scope is crew, project, team or crewmate, not {scope:?}"),
        )),
    }
}

/// What both commands reply: the file's rules as stored, the shipped defaults, the files that exist.
fn reply(hub: &Hub, scope: &Scope) -> Value {
    let (rules, grant_ttl, notify, budget, delegation, error) = match hub.crew.policy.load(scope) {
        policy::Loaded::Missing => (vec![], None, None, None, None, None),
        policy::Loaded::Ok(f) => (
            f.rules,
            f.grant_ttl_minutes,
            f.notify,
            f.budget,
            f.delegation,
            None,
        ),
        policy::Loaded::Unreadable(e) => (vec![], None, None, None, None, Some(e)),
    };
    // Its own file (`approvals.json`), carried by the crew scope only.
    let approvals = serde_json::to_value(if matches!(scope, Scope::Crew) {
        hub.crew.policy.load_approvals().unwrap_or_default()
    } else {
        Default::default()
    })
    .unwrap_or_else(|_| json!({}));
    let notify = serde_json::to_value(notify.unwrap_or_default()).unwrap_or_else(|_| json!({}));
    let budget =
        serde_json::to_value(budget.map(|b| *b).unwrap_or_default()).unwrap_or_else(|_| json!({}));
    let delegation =
        serde_json::to_value(delegation.unwrap_or_default()).unwrap_or_else(|_| json!({}));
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
        // How long "allow for this task" lasts, as the crew's file says it (null: the default, 30).
        "grant_ttl_minutes": grant_ttl,
        "defaults": &*defaults::DEFAULTS,
        "error": error,
        "files": files,
        // Only the crew's file carries it: `{}` when it holds no section, the defaults then apply (`crew::notify`).
        "notify": notify,
        // The crew's and a crewmate's file carry it: `{}` when it holds no section (`crew::budget`).
        "budget": budget,
        // Only the crew's file carries it: `{}` when it holds no section, then every delegation is held for the owner
        // (`crew::delegation`).
        "delegation": delegation,
        // Only the crew's file carries it: `{}` when it holds no section, then a held call waits as the defaults say
        // (`crew::runner::suspend`).
        "approvals": approvals,
        // Only the crew's file carries it (`policy::rule::File::allow_unattended_engines`).
        "allow_unattended_engines": matches!(scope, Scope::Crew) && hub.crew.policy.allow_unattended_engines(),
    });
    if matches!(scope, Scope::Crew) {
        let required = hub.crew.policy.capture_sandbox_required();
        reply["capture_sandbox"] = json!(if required { "required" } else { "preferred" });
    }
    if let Scope::Crewmate(id) = scope {
        reply["egress"] = json!(hub.crew.policy.egress_of(id).ok().flatten());
        // The policy of the team it is in, shown with its own: what binds it besides what its own file says. A team's
        // rules bind a hostd that has this field and no other (the docs say what a rollback does to them).
        reply["team"] = team_summary(hub, id);
        // Its place cannot be read: its calls wait under `policy.unreadable` until the owner repairs the file.
        if let Err(e) = hub.crew.store.try_team_of(id) {
            reply["team_error"] = json!(e);
        }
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

/// The policy of the team crewmate `id` is in, as its settings show it: `{id, name, rules, budget, error?}`, `null`
/// when it is in none.
fn team_summary(hub: &Hub, crewmate: &str) -> Value {
    let team = match hub.crew.store.try_team_of(crewmate) {
        Ok(Some(team)) => team,
        // In none, or its place cannot be read (`reply` says so in `team_error`).
        Ok(None) | Err(_) => return Value::Null,
    };
    let name = hub
        .crew
        .store
        .find_team(&team)
        .map(|(_, t)| t.name)
        .unwrap_or_default();
    let (rules, budget, error) = match hub.crew.policy.load(&Scope::Team(team.clone())) {
        policy::Loaded::Missing => (vec![], None, None),
        policy::Loaded::Ok(f) => (f.rules, f.budget, None),
        policy::Loaded::Unreadable(e) => (vec![], None, Some(e)),
    };
    json!({
        "id": team,
        "name": name,
        "rules": rules,
        "budget": serde_json::to_value(budget.map(|b| *b).unwrap_or_default()).unwrap_or_else(|_| json!({})),
        "error": error,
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

/// What a `crew_policy_set` changes: each field left out keeps what the file has.
pub(crate) struct Changes {
    pub rules: Option<Vec<Value>>,
    pub notify: Option<Value>,
    pub budget: Option<Value>,
    pub delegation: Option<Value>,
    pub allow_unattended_engines: Option<bool>,
    pub grant_ttl_minutes: Option<u32>,
    /// A crewmate's network (`policy::egress`): `Some(None)` removes the section.
    pub egress: Option<Option<Value>>,
    /// `required` or `preferred`, the crew's file only.
    pub capture_sandbox: Option<String>,
    /// How a held call waits (`policy::rule::Approvals`), the crew's file only; `{}` goes back to the defaults.
    pub approvals: Option<Value>,
}

/// `CrewPolicySet`
pub(crate) fn set(
    hub: &Hub,
    scope: String,
    id: Option<String>,
    changes: Changes,
    origin: &str,
) -> Result<Value, Failure> {
    let Changes {
        rules,
        notify,
        budget,
        delegation,
        allow_unattended_engines,
        grant_ttl_minutes,
        egress,
        capture_sandbox,
        approvals,
    } = changes;
    refuse_crewmate(origin)?;
    let scope = scope_of(hub, &scope, id.as_deref(), true)?;
    // The file is read, edited and written back under one hold: another writer's change is never loaded over.
    let _write = hub.crew.policy.write_lock();
    if grant_ttl_minutes.is_some() && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "grant_ttl_minutes",
            "unexpected",
            "the time to live of task grants is set in the crew's policy file",
        )
        .into());
    }
    if notify.is_some() && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "notify",
            "unexpected",
            "only the crew's policy carries notify".to_string(),
        )
        .into());
    }
    if budget.is_some() && matches!(scope, Scope::Project(_)) {
        return Err(invalid_argument(
            "budget",
            "unexpected",
            "budgets are set in the crew's policy, a team's and a crewmate's, not in a project's"
                .to_string(),
        )
        .into());
    }
    if allow_unattended_engines.is_some() && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "allow_unattended_engines",
            "unexpected",
            "only the crew's policy carries allow_unattended_engines".to_string(),
        )
        .into());
    }
    if delegation.is_some() && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "delegation",
            "unexpected",
            "only the crew's policy carries delegation".to_string(),
        )
        .into());
    }
    if approvals.is_some() && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "approvals",
            "unexpected",
            "only the crew's policy carries approvals".to_string(),
        )
        .into());
    }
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
    let new = match rules {
        Some(rules) => rules
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                serde_json::from_value::<Rule>(v)
                    .map_err(|e| invalid(format!("rule {}: {e}", i + 1)))
            })
            .collect::<Result<Vec<_>, _>>()?,
        // Only the flag changes: the rules stay as they are.
        None if allow_unattended_engines.is_some()
            || grant_ttl_minutes.is_some()
            || notify.is_some()
            || budget.is_some()
            || delegation.is_some()
            || egress.is_some()
            || capture_sandbox.is_some()
            || approvals.is_some() =>
        {
            match hub.crew.policy.load(&scope) {
                policy::Loaded::Ok(f) => f.rules,
                policy::Loaded::Missing => vec![],
                policy::Loaded::Unreadable(e) => {
                    return Err(invalid_argument(
                        "rules",
                        "unreadable",
                        format!("the file cannot be read ({e}): send its rules to replace it"),
                    )
                    .into());
                }
            }
        }
        None => {
            return Err(invalid_argument(
                "rules",
                "missing",
                "send rules, notify, budget, delegation, allow_unattended_engines, grant_ttl_minutes, egress, capture_sandbox, or several of them"
                    .to_string(),
            )
            .into());
        }
    };
    // tree-access: builds the in-memory policy file value; nothing is opened here (the store writes it)
    let mut file = rule::File::new(new);
    let (old, was, was_ttl, was_notify, was_budget, was_delegation, old_egress, old_sandbox) =
        match hub.crew.policy.load(&scope) {
            policy::Loaded::Ok(f) => (
                f.rules,
                f.allow_unattended_engines,
                f.grant_ttl_minutes,
                f.notify,
                f.budget,
                f.delegation,
                f.egress,
                f.capture_sandbox,
            ),
            // Missing, or unreadable and about to be replaced.
            _ => (vec![], false, None, None, None, None, None, None),
        };
    // How a held call waits is a file of its own (`approvals.json`, see `PolicyStore::load_approvals`); `{}` goes back to the
    // defaults. Checked here, written with the policy file below.
    let was_approvals = hub.crew.policy.load_approvals().unwrap_or_default();
    let new_approvals = match approvals {
        None => was_approvals.clone(),
        Some(v) => {
            let a = serde_json::from_value::<rule::Approvals>(v).map_err(|e| {
                Failure::from(invalid_argument("approvals", "invalid", e.to_string()))
            })?;
            a.check()
                .map_err(|e| Failure::from(invalid_argument("approvals", "invalid", e)))?;
            a
        }
    };
    // Left out, they stay as they were: a client that edits rules does not loosen the browser's sandbox or lift the
    // owner's network rules.
    file.capture_sandbox = capture_sandbox.or(old_sandbox);
    file.egress = match egress {
        None => old_egress.clone(),
        Some(None) => None,
        Some(Some(v)) => Some(serde_json::from_value::<Egress>(v).map_err(|e| {
            Failure::from(invalid_argument("egress", "invalid_egress", e.to_string()))
        })?),
    };
    // Left out, the flag and the time to live stay as they were: a client that edits rules does not reset them.
    file.allow_unattended_engines = allow_unattended_engines.unwrap_or(was);
    file.grant_ttl_minutes = grant_ttl_minutes.or(was_ttl);
    // Likewise the notify section; `{}` goes back to the defaults.
    file.notify = match notify {
        None => was_notify.clone(),
        Some(v) => Some(
            serde_json::from_value::<Policy>(v)
                .map_err(|e| Failure::from(invalid_argument("notify", "invalid", e.to_string())))?,
        )
        .filter(|n| *n != Policy::default()),
    };
    // Likewise the budget section; `{}` takes the limits off.
    file.budget = match budget {
        None => was_budget.clone(),
        Some(v) => Some(Box::new(serde_json::from_value::<Budget>(v).map_err(
            |e| {
                Failure::from(invalid_argument(
                    "budget",
                    "invalid",
                    format!("budget: {e}"),
                ))
            },
        )?))
        .filter(|b| **b != Budget::default()),
    };
    // Likewise the delegation section; `{}` goes back to the default (every delegation is held for the owner). It names
    // crewmates by id, and an id of nobody is a typo that would silently never match.
    file.delegation = match delegation {
        None => was_delegation.clone(),
        Some(v) => {
            let section = serde_json::from_value::<Delegation>(v).map_err(|e| {
                Failure::from(invalid_argument(
                    "delegation",
                    "invalid",
                    format!("delegation: {e}"),
                ))
            })?;
            for pair in &section.rules {
                for who in [&pair.from, &pair.to] {
                    if who != crate::crew::policy::delegation::ANY
                        && hub.crew.store.load_crewmate(who).is_err()
                    {
                        return Err(invalid_argument(
                            "delegation",
                            "unknown_crewmate",
                            format!(
                                "delegation: rule {:?} names {who:?}, which is not a crewmate of this crew (a rule names ids, never names)",
                                pair.id
                            ),
                        )
                        .into());
                    }
                }
            }
            Some(section).filter(|d| !d.is_empty())
        }
    };
    // The day's zone belongs to the crew: a crewmate's own file only tightens limits.
    if file.budget.as_ref().is_some_and(|b| b.tz.is_some()) && !matches!(scope, Scope::Crew) {
        return Err(invalid_argument(
            "budget",
            "invalid",
            "tz is set in the crew's budget: a day ends at the same midnight for every crewmate"
                .to_string(),
        )
        .into());
    }
    file.check(false).map_err(|e| {
        if e.starts_with("grant_ttl_minutes") {
            Failure::from(invalid_argument("grant_ttl_minutes", "invalid", e))
        } else if e.starts_with("notify") {
            Failure::from(invalid_argument("notify", "invalid", e))
        } else if e.starts_with("budget") {
            Failure::from(invalid_argument("budget", "invalid", e))
        } else if e.starts_with("delegation") {
            Failure::from(invalid_argument("delegation", "invalid", e))
        } else if e.starts_with("egress") {
            Failure::from(invalid_argument("egress", "invalid_egress", e))
        } else {
            invalid(e)
        }
    })?;
    hub.crew
        .policy
        .save(&scope, &file)
        .map_err(|e| format!("policy: {e}"))?;
    if new_approvals != was_approvals {
        hub.crew
            .policy
            .save_approvals(&new_approvals)
            .map_err(|e| format!("policy: approvals: {e}"))?;
    }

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
            "notify_changed": file.notify != was_notify,
            "budget_changed": file.budget != was_budget,
            "delegation_changed": file.delegation != was_delegation,
            "approvals_changed": new_approvals != was_approvals,
            "by": origin,
            "actor": Actor::from_origin(origin).to_value(),
    });
    // Who set what a crewmate may spend is the first thing asked after a bill: the limits, as they are now.
    if file.budget != was_budget {
        details["budget"] = json!(file.budget);
        details["was_budget"] = json!(was_budget);
    }
    // Who may delegate to whom is a grant of authority: the rules, as they are now and as they were.
    if file.delegation != was_delegation {
        details["delegation"] = json!(file.delegation);
        details["was_delegation"] = json!(was_delegation);
    }
    if new_approvals != was_approvals {
        details["approvals"] = json!(new_approvals);
        details["was_approvals"] = json!(was_approvals);
    }
    if matches!(scope, Scope::Crew) {
        details["allow_unattended_engines"] = json!(file.allow_unattended_engines);
        details["grant_ttl_minutes"] = json!(file.grant_ttl_minutes);
        if file.capture_sandbox != old_sandbox {
            details["capture_sandbox"] = json!(file.capture_sandbox);
        }
    }
    if matches!(scope, Scope::Crewmate(_)) && file.egress != old_egress {
        details["egress"] = json!(file.egress);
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
    if file.budget != was_budget {
        match &scope {
            Scope::Crew => crate::crew::budget::policy_changed(hub, None),
            Scope::Crewmate(id) => crate::crew::budget::policy_changed(hub, Some(id)),
            Scope::Project(_) => {}
            // Every member's limits changed with the team's.
            Scope::Team(id) => {
                for member in hub.crew.store.team_members(id) {
                    crate::crew::budget::policy_changed(hub, Some(&member));
                }
            }
        }
    }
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
