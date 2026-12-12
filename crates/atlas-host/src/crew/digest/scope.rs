//! Whose work a report is about. [`members`] is the one place that turns a scope into crewmates: a crew, a group, a team
//! or one crewmate. Nothing else under `crew/digest/` asks the store which group or team a crewmate is in, so when R1's
//! teams land (`team_members`) this is the only function that changes.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::crew::store::{CrewStore, Crewmate};

/// What a digest or a value report is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Scope {
    /// Every crewmate of the server.
    Crew,
    /// The crewmates of one crew group (`id`); the default group is no group.
    Group { id: String },
    /// The members of one team (R1, #698). Refused until teams exist.
    Team { id: String },
    /// One crewmate.
    Crewmate { id: String },
}

/// Why a scope names nobody.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// This hostd has no such scope (teams, before R1).
    Unsupported,
    /// The group or crewmate does not exist (a deleted one is not an empty success).
    NotFound,
}

impl Scope {
    /// `kind` (`crew`, `group`, `team`, `crewmate`) and `id` as a command carries them.
    pub(crate) fn parse(kind: Option<&str>, id: Option<&str>) -> Result<Scope, String> {
        let need = |k: &str| {
            id.filter(|i| !i.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("scope {k} needs an id"))
        };
        match kind.unwrap_or("crew") {
            "crew" if id.is_none() => Ok(Scope::Crew),
            "crew" => Err("the crew scope has no id".into()),
            "group" => Ok(Scope::Group { id: need("group")? }),
            "team" => Ok(Scope::Team { id: need("team")? }),
            "crewmate" => Ok(Scope::Crewmate {
                id: need("crewmate")?,
            }),
            other => Err(format!("unknown scope {other}")),
        }
    }
}

/// The crewmates `scope` names, oldest first as the store lists them. Archived ones are members: what they did before
/// they were archived is in the window.
pub(crate) fn members(store: &CrewStore, scope: &Scope) -> Result<Vec<Crewmate>, Refused> {
    let all = store.list_crewmates();
    match scope {
        Scope::Crew => Ok(all),
        Scope::Crewmate { id } => all
            .into_iter()
            .find(|c| &c.id == id)
            .map(|c| vec![c])
            .ok_or(Refused::NotFound),
        Scope::Group { id } => {
            if !store.group_exists(id) {
                return Err(Refused::NotFound);
            }
            let ids: HashSet<String> = store
                .group_members()
                .remove(id)
                .unwrap_or_default()
                .into_iter()
                .collect();
            Ok(all.into_iter().filter(|c| ids.contains(&c.id)).collect())
        }
        // `team_members(team_id)` of R1 (organization.md) goes here.
        Scope::Team { .. } => Err(Refused::Unsupported),
    }
}
