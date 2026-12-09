//! Which grants files cover a crewmate, in order: the crew's, its project's, its team's, its own.
//!
//! **`team_of` is the only place in the registry that names teams.** R1 (#698, `docs/architecture/crew-autonomous-
//! organizations/organization.md`) adds `CrewStore::team_of`; until it is on `main` no crewmate has a team, this
//! returns `None`, and the `team` scope cannot be written ([`teams_supported`]). When R1 lands, this function calls it
//! and nothing else of the registry changes: a team's file applies to a member exactly while R1 says it is one.

use super::store::{CapabilityStore, Loaded, Scope};
use crate::crew::store::{CrewStore, Crewmate};

/// The team of `crewmate_id`.
pub(crate) fn team_of(_store: &CrewStore, _crewmate_id: &str) -> Option<String> {
    None
}

/// Whether a team can be named in a grant (R1 is part of this hostd).
pub(crate) fn teams_supported() -> bool {
    false
}

/// The grants scopes that cover `c`, widest first.
pub(crate) fn of(store: &CrewStore, c: &Crewmate) -> Vec<Scope> {
    let mut scopes = vec![Scope::Crew];
    if let Some(key) = crate::crew::approval::project_key_of(c) {
        scopes.push(Scope::Project(key));
    }
    if let Some(team) = team_of(store, &c.id) {
        scopes.push(Scope::Team(team));
    }
    scopes.push(Scope::Crewmate(c.id.clone()));
    scopes
}

/// The files of those scopes, each with its scope's name, as [`super::grant::decide`] reads them.
pub(crate) fn files(
    caps: &CapabilityStore,
    store: &CrewStore,
    c: &Crewmate,
) -> Vec<(&'static str, Loaded<super::grant::File>)> {
    // A crewmate id names a file: one that is not an id names none.
    let id_ok = crate::crew::store::groups::valid_id(&c.id);
    of(store, c)
        .into_iter()
        .filter(|s| id_ok || !matches!(s, Scope::Crewmate(_)))
        .map(|s| (s.name(), caps.grants(&s)))
        .collect()
}
