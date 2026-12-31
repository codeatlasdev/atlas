//! Scopes: who may read what. A crewmate's scopes are computed here from facts hostd holds (its group, its repository,
//! its id); it never names a scope it is not in, and one it asks for that it is not in is answered as one that does not
//! exist.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::crew::store::groups::{normalize_repo_url, valid_id};
use crate::crew::store::{CrewStore, Crewmate};
use crate::server::Hub;

/// What a scope is about. Also the key of the write policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Crew,
    Team,
    Project,
    Crewmate,
}

impl Kind {
    pub(crate) const ALL: [Kind; 4] = [Kind::Crew, Kind::Team, Kind::Project, Kind::Crewmate];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Crew => "crew",
            Self::Team => "team",
            Self::Project => "project",
            Self::Crewmate => "crewmate",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == s)
    }

    /// Higher is closer to the crewmate: a more specific record is chosen first for a prompt.
    pub(crate) fn specificity(self) -> u8 {
        match self {
            Self::Crew => 0,
            Self::Team => 1,
            Self::Project => 2,
            Self::Crewmate => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scope {
    Crew,
    /// An R1 team (`CrewStore::team_of`, #698), by its id. Never a group: a record stored under a group's id before
    /// teams were the scope (#1086) belongs to no team and is read by nobody.
    Team(String),
    /// A normalized repository URL (`store::groups::normalize_repo_url`).
    Project(String),
    Crewmate(String),
}

impl Scope {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Crew => Kind::Crew,
            Self::Team(_) => Kind::Team,
            Self::Project(_) => Kind::Project,
            Self::Crewmate(_) => Kind::Crewmate,
        }
    }

    /// The string the wire and the records carry: `crew`, `team:<id>`, `project:<url>`, `crewmate:<id>`.
    pub(crate) fn name_key(&self) -> String {
        match self {
            Self::Crew => "crew".into(),
            Self::Team(id) => format!("team:{id}"),
            Self::Project(url) => format!("project:{url}"),
            Self::Crewmate(id) => format!("crewmate:{id}"),
        }
    }

    /// The file under `knowledge/`: a name made of an id or a hash, never of text a caller chose.
    pub(crate) fn file(&self) -> String {
        match self {
            Self::Crew => "crew.jsonl".into(),
            Self::Team(id) => format!("team-{id}.jsonl"),
            Self::Project(url) => format!(
                "project-{}.jsonl",
                &hex::encode(Sha256::digest(url.as_bytes()))[..16]
            ),
            Self::Crewmate(id) => format!("crewmate-{id}.jsonl"),
        }
    }

    /// A scope from its key. Only the form is checked: whether the group or the crewmate exists is the caller's
    /// ([`Scope::exists`]).
    pub(crate) fn parse(key: &str) -> Result<Self, String> {
        let key = key.trim();
        if key == "crew" {
            return Ok(Self::Crew);
        }
        let (kind, rest) = key
            .split_once(':')
            .ok_or_else(|| format!("{key:?} is not a scope"))?;
        match Kind::parse(kind) {
            Some(Kind::Team) if valid_id(rest) => Ok(Self::Team(rest.into())),
            Some(Kind::Crewmate) if valid_id(rest) => Ok(Self::Crewmate(rest.into())),
            Some(Kind::Project) => {
                normalize_repo_url(rest).map(|url| Self::Project(canonical(url)))
            }
            _ => Err(format!("{key:?} is not a scope")),
        }
    }

    /// Whether what the scope names is on this server: the team, the crewmate. A project is a URL; any is.
    pub(crate) fn exists(&self, store: &CrewStore) -> bool {
        match self {
            Self::Crew | Self::Project(_) => true,
            Self::Team(id) => store.find_team(id).is_some(),
            Self::Crewmate(id) => store.load_crewmate(id).is_ok(),
        }
    }
}

/// `https://<key>`: the one spelling of a repository in a scope, however its URL was typed.
fn canonical(url: String) -> String {
    atlas_core::repo::key(&url).map_or(url, |k| format!("https://{k}"))
}

/// The scopes `crewmate` belongs to, widest first: the crew, its team, its repository, itself. A record scoped to
/// team T is readable by C exactly when `team_of(C) == Some(T)`: a crewmate in no team (or in another team of its
/// group) has no such scope. **The one place that says who is in which scope.**
pub(crate) fn scopes_of(store: &CrewStore, crewmate: &Crewmate) -> Vec<Scope> {
    let mut v = vec![Scope::Crew];
    if let Some(t) = store.team_of(&crewmate.id) {
        v.push(Scope::Team(t));
    }
    if let Some(key) = crate::crew::approval::project_key_of(crewmate) {
        v.push(Scope::Project(format!("https://{key}")));
    }
    v.push(Scope::Crewmate(crewmate.id.clone()));
    v
}

/// What a task may read: a task a stranger's text started reads its own scope only, and a crewmate that somebody of some
/// projects reaches does not read what the whole crew knows, which is of the other projects too.
pub(crate) fn readable_by(hub: &Hub, crewmate: &Crewmate, tainted: bool) -> Vec<Scope> {
    if tainted {
        return vec![Scope::Crewmate(crewmate.id.clone())];
    }
    let mut all = scopes_of(&hub.crew.store, crewmate);
    if crate::crew::members::has_guests(hub, &crewmate.id) {
        all.retain(|s| *s != Scope::Crew);
    }
    all
}

/// The scope an agent means by `name`: a kind (`team`, the caller's own) or a full key, which must be one of `allowed`.
/// A scope that is not one of them, whether it exists or not, is the same answer.
pub(crate) fn resolve(allowed: &[Scope], name: &str) -> Result<Scope, String> {
    let name = name.trim();
    let found = match Kind::parse(name) {
        Some(kind) => allowed.iter().find(|s| s.kind() == kind),
        None => Scope::parse(name)
            .ok()
            .and_then(|s| allowed.iter().find(|a| **a == s)),
    };
    found.cloned().ok_or_else(|| {
        let shown: String = name.chars().take(100).collect();
        let yours: Vec<&str> = allowed.iter().map(|s| s.kind().name()).collect();
        format!("unknown scope {shown:?}; your scopes: {}", yours.join(", "))
    })
}

/// Every scope the owner can write to, with the name a person reads (`null` for the crew): the crew, each team, each
/// repository of a group or a crewmate, each crewmate, then any other scope that holds records.
pub(crate) fn offered(store: &CrewStore, with_records: &[String]) -> Vec<Value> {
    let mut out: Vec<(Scope, Option<String>)> = vec![(Scope::Crew, None)];
    let groups = store.list_groups();
    for g in &groups {
        for t in store.list_teams(&g.id) {
            out.push((Scope::Team(t.id), Some(t.name)));
        }
    }
    let crewmates = store.list_crewmates();
    let mut projects: Vec<String> = groups
        .iter()
        .flat_map(|g| g.projects.clone())
        .map(canonical)
        .collect();
    projects.extend(
        crewmates
            .iter()
            .filter_map(crate::crew::approval::project_key_of)
            .map(|k| format!("https://{k}")),
    );
    projects.sort();
    projects.dedup();
    out.extend(
        projects
            .into_iter()
            .map(|u| (Scope::Project(u.clone()), Some(u))),
    );
    for c in &crewmates {
        out.push((Scope::Crewmate(c.id.clone()), Some(c.name.clone())));
    }
    for key in with_records {
        if let Ok(s) = Scope::parse(key)
            && !out.iter().any(|(o, _)| *o == s)
        {
            let label = match &s {
                Scope::Project(u) => Some(u.clone()),
                _ => None,
            };
            out.push((s, label));
        }
    }
    out.into_iter()
        .map(|(s, label)| json!({"scope": s.name_key(), "kind": s.kind().name(), "label": label}))
        .collect()
}

/// A scope as a sentence of hostd's names it: ids and names it cleaned, never an agent's words.
pub(crate) fn label(store: &CrewStore, scope: &Scope) -> String {
    use crate::crew::delegation::text::clean_name;
    match scope {
        Scope::Crew => "the whole crew".into(),
        Scope::Team(id) => match store.find_team(id) {
            Some((_, t)) => format!("team \"{}\"", clean_name(&t.name)),
            None => format!("team {id}"),
        },
        Scope::Project(url) => format!("project {}", clean_name(url)),
        Scope::Crewmate(_) => "this crewmate".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_round_trips_and_a_file_name_is_never_text_the_caller_chose() {
        for key in [
            "crew",
            "team:3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b",
            "project:https://github.com/acme/api",
            "crewmate:3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b",
        ] {
            let s = Scope::parse(key).unwrap();
            assert_eq!(s.name_key(), key);
            let f = s.file();
            assert!(
                f.ends_with(".jsonl") && !f.contains('/') && !f.contains(".."),
                "{f}"
            );
        }
        // The repository is normalized: the same repository is one scope however it is typed.
        assert_eq!(
            Scope::parse("project:https://GitHub.com/acme/api.git/").unwrap(),
            Scope::parse("project:https://github.com/acme/api").unwrap()
        );
        for bad in [
            "",
            "team",
            "team:",
            "team:../x",
            "crewmate:a/b",
            "project:ftp://x/y",
            "project:https://h",
            "global:x",
        ] {
            assert!(Scope::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_scope_that_is_not_the_callers_is_the_same_answer_whether_it_exists_or_not() {
        let mine = vec![Scope::Crew, Scope::Crewmate("a".into())];
        assert_eq!(
            resolve(&mine, "team")
                .unwrap_err()
                .split(';')
                .next()
                .unwrap(),
            "unknown scope \"team\""
        );
        assert_eq!(
            resolve(&mine, "crewmate").unwrap(),
            Scope::Crewmate("a".into())
        );
        assert_eq!(
            resolve(&mine, "crewmate:a").unwrap(),
            Scope::Crewmate("a".into())
        );
        let theirs = resolve(&mine, "crewmate:b").unwrap_err();
        let nowhere = resolve(&mine, "crewmate:zzz").unwrap_err();
        assert_eq!(theirs.replace(":b", ":zzz"), nowhere);
        assert!(
            resolve(&mine, &"x".repeat(5000)).unwrap_err().len() < 300,
            "the name is shown capped"
        );
    }
}
