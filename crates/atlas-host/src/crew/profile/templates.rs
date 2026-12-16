//! The starting policy templates, and what happens when the owner gives a crewmate a repository.
//!
//! Atlas ships a reviewed starting profile for each of its own repositories in `docs/crew/profiles/`:
//!
//! ```text
//! <name>.policy.json   the authority half: a policy file (the format of `crew_policy_set`), copied to
//!                      crew/policy/projects/<key>.json when a crewmate is first given the repository
//! <name>.yaml          the descriptive half, an example of the repository's own .atlas/crew.yaml (docs only:
//!                      a repository carries its own, hostd does not embed it)
//! ```
//!
//! The templates are compiled into hostd, so a crew server needs nothing but its binary. A template is matched by
//! the repository's [`project_key`](crate::crew::policy::project_key) (`github.com/codeatlasdev/ac`), so the
//! HTTPS, SSH and `.git` forms of a remote, and its upper case letters, all find the same one.
//!
//! The copy is made once. A project that already has a policy file (the owner's edit of an earlier copy, or a file
//! of their own) is never overwritten, and neither is a file that cannot be read: it keeps holding every call
//! until the owner repairs it. A crewmate given its repository before this existed gets the template when the
//! owner sends its project again (`crewmate_update`).

use crate::crew::actor::Actor;
use serde_json::json;

use crate::crew::policy::{Loaded, Scope, project_key, rule};
use crate::crew::store::ProjectRef;
use crate::server::Hub;

/// A starting profile.
pub(crate) struct Template {
    /// The file name: `docs/crew/profiles/<name>.policy.json` and `<name>.yaml`.
    pub name: &'static str,
    /// The repository it is for, as [`project_key`](crate::crew::policy::project_key) writes it.
    pub key: &'static str,
    /// The policy file.
    pub policy: &'static str,
}

macro_rules! template {
    ($name:literal) => {
        Template {
            name: $name,
            key: concat!("github.com/codeatlasdev/", $name),
            policy: include_str!(concat!(
                "../../../../../docs/crew/profiles/",
                $name,
                ".policy.json"
            )),
        }
    };
}

/// Every starting profile.
pub(crate) static TEMPLATES: [Template; 4] = [
    template!("atlas"),
    template!("ac"),
    template!("zelvo"),
    template!("wi"),
];

/// The template for the repository `key` names.
pub(crate) fn template_for(key: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.key == key)
}

/// A crewmate has `project`: write the template of its repository as the project's policy file, unless the project
/// already has one (or one hostd cannot read). Audited as `policy_template_applied` (`project`, `template`, `actor`).
/// `by`: who gave the crewmate its repository: the owner's channel for `crewmate_create` and `crewmate_update`, hostd's
/// own `profile` (a `system` actor) for a task that finds none.
pub(crate) fn apply(hub: &Hub, crewmate_id: &str, project: &ProjectRef, by: &Actor) {
    let ProjectRef::Git { url, .. } = project else {
        return;
    };
    let Some(key) = project_key(url) else { return };
    let Some(template) = template_for(&key) else {
        return;
    };
    let scope = Scope::Project(key.clone());
    let _write = hub.crew.policy.write_lock();
    if !matches!(hub.crew.policy.load(&scope), Loaded::Missing) {
        return;
    }
    // tree-access: parses the template compiled into hostd; nothing is opened
    let file = match rule::File::parse(template.policy.as_bytes()) {
        Ok(f) => f,
        Err(e) => {
            // The templates are checked by a test; a hostd that ships one that fails is a bug, never a user's file.
            // i18n-ignore: log
            eprintln!(
                "atlas crew: the {} template is not a policy file: {e}",
                template.name
            );
            return;
        }
    };
    if let Err(e) = hub.crew.policy.save(&scope, &file) {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: cannot write the {} policy template: {e}",
            template.name
        );
        return;
    }
    hub.crew.audit.record(
        None,
        "policy_template_applied",
        json!({"project": key, "template": template.name, "crewmate_id": crewmate_id, "actor": by.to_value()}),
    );
    // A call waiting for a person is decided again under the new rules, by the channel that wrote them.
    hub.crew
        .approvals
        .bump(by.device.as_deref().unwrap_or(&by.id));
}
