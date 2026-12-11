//! Which grants files cover a crewmate, in order: the crew's, its project's, its team's, its own.
//!
//! **The team comes from R1 (#698) through [`CrewStore::try_team_of`] and nowhere else in the registry:** the same call
//! the policy and R3's authorization make, so a team's file applies to a member exactly while R1 says it is one (a team
//! deleted or a crewmate moved leaves the file as it is and it applies to nobody; R1 decision 5). A crewmate's
//! `org.json`, membership or team file that cannot be read cannot say "no team", because a `deny` in that team's file
//! would be skipped: [`files`] reports the team's slot as unreadable, which refuses every optional tool and external
//! server of the crewmate until the file is repaired.

use super::store::{CapabilityStore, Loaded, Scope};
use crate::crew::store::{CrewStore, Crewmate};

fn chain(c: &Crewmate, team: Option<String>) -> Vec<Scope> {
    let mut scopes = vec![Scope::Crew];
    if let Some(key) = crate::crew::approval::project_key_of(c) {
        scopes.push(Scope::Project(key));
    }
    if let Some(team) = team {
        scopes.push(Scope::Team(team));
    }
    scopes.push(Scope::Crewmate(c.id.clone()));
    scopes
}

/// The grants scopes that cover `c`, widest first.
pub(crate) fn of(store: &CrewStore, c: &Crewmate) -> Vec<Scope> {
    chain(c, store.team_of(&c.id))
}

/// The files of those scopes, each with its scope's name, as [`super::grant::decide`] reads them.
pub(crate) fn files(
    caps: &CapabilityStore,
    store: &CrewStore,
    c: &Crewmate,
) -> Vec<(&'static str, Loaded<super::grant::File>)> {
    // A crewmate id names a file: one that is not an id names none.
    let id_ok = crate::crew::store::groups::valid_id(&c.id);
    let team = store.try_team_of(&c.id);
    let mut files: Vec<_> = chain(c, team.clone().ok().flatten())
        .into_iter()
        .filter(|s| id_ok || !matches!(s, Scope::Crewmate(_)))
        .map(|s| (s.name(), caps.grants(&s)))
        .collect();
    if let Err(e) = team {
        let before_crewmate = files.len() - usize::from(id_ok);
        files.insert(before_crewmate, ("team", Loaded::Unreadable(e)));
    }
    files
}
