//! The files of the registry (`<hostd dir>/capabilities/`): where each is, how it is read (a size cap, a version, a
//! check, fail closed) and how it is written (0600 in 0700 folders, atomically, one writer at a time).

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::grant;
use super::server::{self, Server};

/// What a file holds, once parsed.
pub(crate) trait Checked: DeserializeOwned + Serialize {
    fn check(&self) -> Result<(), String>;
}

/// A file as it is on disk.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Loaded<T> {
    Missing,
    Ok(T),
    /// Exists, cannot be used: why.
    Unreadable(String),
}

/// Which grants file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scope {
    Crew,
    Project(String),
    Team(String),
    Crewmate(String),
}

impl Scope {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Scope::Crew => "crew",
            Scope::Project(_) => "project",
            Scope::Team(_) => "team",
            Scope::Crewmate(_) => "crewmate",
        }
    }

    pub(crate) fn id(&self) -> Option<&str> {
        match self {
            Scope::Crew => None,
            Scope::Project(k) | Scope::Team(k) | Scope::Crewmate(k) => Some(k),
        }
    }
}

pub(crate) struct CapabilityStore {
    root: PathBuf,
    /// One writer at a time, so two edits of one file (or a revoke and a delete) never interleave.
    writer: Mutex<()>,
    /// The (task, server, code) lines the audit already has: one per task and server.
    reported: Mutex<HashSet<(String, String, String)>>,
}

/// `dir` and its parents, made 0700 where they did not exist (a crewmate's user cannot read or change what binds it;
/// on Windows the folder's per-user ACL is all there is).
fn private_dir(dir: &Path) -> std::io::Result<()> {
    crate::crew::policy::private_dir(dir)
}

fn escape(key: &str) -> String {
    key.replace('%', "%25").replace('/', "%2F")
}

fn unescape(name: &str) -> String {
    name.replace("%2F", "/").replace("%25", "%")
}

impl CapabilityStore {
    pub(crate) fn new(hostd_dir: &Path) -> Self {
        Self {
            root: hostd_dir.join(super::DIR),
            writer: Mutex::new(()),
            reported: Mutex::new(HashSet::new()),
        }
    }

    pub(crate) fn lock(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.writer.lock()
    }

    /// Whether the audit has `(task, server, code)` already: `true` the first time it is asked.
    pub(crate) fn first_report(&self, task: &str, server: &str, code: &str) -> bool {
        let mut seen = self.reported.lock();
        if seen.len() > 4096 {
            seen.clear();
        }
        seen.insert((task.to_string(), server.to_string(), code.to_string()))
    }

    fn server_path(&self, name: &str) -> PathBuf {
        self.root.join("servers").join(format!("{name}.json"))
    }

    fn scope_path(&self, scope: &Scope) -> PathBuf {
        match scope {
            Scope::Crew => self.root.join("crew.json"),
            Scope::Project(k) => self
                .root
                .join("projects")
                .join(format!("{}.json", escape(k))),
            Scope::Team(id) => self.root.join("teams").join(format!("{id}.json")),
            Scope::Crewmate(id) => self.root.join("crewmates").join(format!("{id}.json")),
        }
    }

    fn read<T: Checked>(path: &Path, max: u64) -> Loaded<T> {
        // tree-access: hostd's own registry files under the hostd dir, never a crewmate's tree
        let file = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
            Err(e) => return Loaded::Unreadable(format!("{}: {e}", path.display())),
        };
        let mut bytes = vec![];
        if let Err(e) = file.take(max + 1).read_to_end(&mut bytes) {
            return Loaded::Unreadable(format!("{}: {e}", path.display()));
        }
        if bytes.len() as u64 > max {
            return Loaded::Unreadable(format!(
                "{}: larger than {} KiB",
                path.display(),
                max / 1024
            ));
        }
        match serde_json::from_slice::<T>(&bytes) {
            Ok(v) => match v.check() {
                Ok(()) => Loaded::Ok(v),
                Err(e) => Loaded::Unreadable(format!("{}: {e}", path.display())),
            },
            Err(e) => Loaded::Unreadable(format!("{}: {e}", path.display())),
        }
    }

    fn write<T: Checked>(path: &Path, value: &T) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        let data = serde_json::to_vec_pretty(value)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::paths::write_private(path, &data)
    }

    /// One server's definition. A name that is not one (the agent's own text reaches here) names no file.
    pub(crate) fn server(&self, name: &str) -> Loaded<Server> {
        if !server::valid_name(name) {
            return Loaded::Missing;
        }
        match Self::read::<Server>(&self.server_path(name), server::MAX_FILE) {
            Loaded::Ok(s) if s.name != name => {
                Loaded::Unreadable(format!("{name}.json names another server ({})", s.name))
            }
            // The names an engine reports (omp writes a `-` as `_`) must tell the servers apart, hostd's own included:
            // a file written by hand can break that, and then neither of the pair is used.
            Loaded::Ok(s) => match self.ambiguous_with(name) {
                Some(other) => Loaded::Unreadable(format!(
                    "{name} cannot be told apart from {other} in the tool names an engine reports"
                )),
                None => Loaded::Ok(s),
            },
            other => other,
        }
    }

    /// Another server on disk (or `atlas`) whose engine-reported name could be `name`'s.
    fn ambiguous_with(&self, name: &str) -> Option<String> {
        std::iter::once(super::OWN.to_string())
            .chain(self.server_names())
            .find(|n| n != name && server::ambiguous(n, name))
    }

    /// Every definition on disk, by name, with the ones that cannot be used.
    pub(crate) fn servers(&self) -> Vec<(String, Loaded<Server>)> {
        let mut out: Vec<(String, Loaded<Server>)> = self
            .stems("servers")
            .into_iter()
            .map(|n| {
                let loaded = self.server(&n);
                (n, loaded)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The names of the servers on disk (usable or not).
    pub(crate) fn server_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .stems("servers")
            .into_iter()
            .filter(|n| server::valid_name(n))
            .collect();
        names.sort();
        names
    }

    fn stems(&self, sub: &str) -> Vec<String> {
        // tree-access: hostd's own registry folder under the hostd dir
        let Ok(rd) = std::fs::read_dir(self.root.join(sub)) else {
            return vec![];
        };
        rd.filter_map(|e| {
            let name = e.ok()?.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json").map(unescape)
        })
        .collect()
    }

    pub(crate) fn save_server(&self, s: &Server) -> std::io::Result<()> {
        Self::write(&self.server_path(&s.name), s)
    }

    /// `true` when there was a definition to delete.
    pub(crate) fn delete_server(&self, name: &str) -> std::io::Result<bool> {
        if !server::valid_name(name) {
            return Ok(false);
        }
        // tree-access: hostd's own registry file under the hostd dir
        match std::fs::remove_file(self.server_path(name)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn grants(&self, scope: &Scope) -> Loaded<grant::File> {
        Self::read(&self.scope_path(scope), server::MAX_FILE)
    }

    /// Keep a copy of a grants file that cannot be read before it is replaced; the name of the copy.
    pub(crate) fn back_up_grants(
        &self,
        scope: &Scope,
        now: u64,
    ) -> std::io::Result<Option<String>> {
        let path = self.scope_path(scope);
        let backup = path.with_extension(format!("json.bak-{now}"));
        // tree-access: hostd's own registry file under the hostd dir
        match std::fs::copy(&path, &backup) {
            Ok(_) => Ok(backup.file_name().map(|n| n.to_string_lossy().into_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn save_grants(&self, scope: &Scope, file: &grant::File) -> std::io::Result<()> {
        let path = self.scope_path(scope);
        if file.grants.is_empty() {
            // Nothing left to say: no file.
            // tree-access: hostd's own registry file under the hostd dir
            return match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
        }
        Self::write(&path, file)
    }

    /// Every grants file that exists, in the order crew, projects, teams, crewmates, with the ones that cannot be used.
    pub(crate) fn all_grants(&self) -> Vec<(Scope, Loaded<grant::File>)> {
        let mut out = vec![];
        if !matches!(self.grants(&Scope::Crew), Loaded::Missing) {
            out.push((Scope::Crew, self.grants(&Scope::Crew)));
        }
        for (sub, make) in [
            ("projects", Scope::Project as fn(String) -> Scope),
            ("teams", Scope::Team),
            ("crewmates", Scope::Crewmate),
        ] {
            let mut ids = self.stems(sub);
            ids.sort();
            for id in ids {
                let scope = make(id);
                let loaded = self.grants(&scope);
                out.push((scope, loaded));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::capability::grant::{Effect, Entry, File};

    fn file() -> File {
        File {
            version: 1,
            grants: vec![Entry {
                id: "a".into(),
                effect: Effect::Deny,
                server: None,
                tools: vec!["capture".into()],
                reason: None,
            }],
        }
    }

    #[test]
    fn a_grants_file_round_trips_and_an_empty_one_is_no_file() {
        let t = tempfile::tempdir().unwrap();
        let s = CapabilityStore::new(t.path());
        let scope = Scope::Project("github.com/o/r".into());
        assert_eq!(s.grants(&scope), Loaded::Missing);
        s.save_grants(&scope, &file()).unwrap();
        assert_eq!(s.grants(&scope), Loaded::Ok(file()));
        assert!(
            t.path()
                .join("capabilities/projects/github.com%2Fo%2Fr.json")
                .exists(),
            "a project key's / is written %2F"
        );
        s.save_grants(&scope, &File::default()).unwrap();
        assert_eq!(s.grants(&scope), Loaded::Missing);
    }

    #[test]
    fn a_file_that_cannot_be_used_is_unreadable_and_says_why() {
        let t = tempfile::tempdir().unwrap();
        let s = CapabilityStore::new(t.path());
        let dir = t.path().join("capabilities/crewmates");
        std::fs::create_dir_all(&dir).unwrap();
        let scope = Scope::Crewmate("c1".into());
        for (text, why) in [
            ("not json", "expected"),
            (r#"{"version":2,"grants":[]}"#, "version 2"),
            (r#"{"version":1,"grants":[],"extra":1}"#, "unknown field"),
            (
                r#"{"version":1,"grants":[{"id":"a","effect":"deny"}]}"#,
                "about nothing",
            ),
        ] {
            std::fs::write(dir.join("c1.json"), text).unwrap();
            match s.grants(&scope) {
                Loaded::Unreadable(e) => assert!(e.contains(why), "{text}: {e}"),
                other => panic!("{text}: {other:?}"),
            }
        }
        std::fs::write(dir.join("c1.json"), vec![b' '; 70 * 1024]).unwrap();
        assert!(matches!(s.grants(&scope), Loaded::Unreadable(e) if e.contains("larger")));
    }

    #[cfg(unix)]
    #[test]
    fn the_folders_and_files_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let s = CapabilityStore::new(t.path());
        s.save_grants(&Scope::Crew, &file()).unwrap();
        let mode = |p: &str| {
            std::fs::metadata(t.path().join(p))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("capabilities"), 0o700);
        assert_eq!(mode("capabilities/crew.json"), 0o600);
    }

    #[test]
    fn two_servers_an_engine_could_confuse_are_both_unreadable_and_so_is_one_that_could_be_atlas() {
        let t = tempfile::tempdir().unwrap();
        let s = CapabilityStore::new(t.path());
        let dir = t.path().join("capabilities/servers");
        std::fs::create_dir_all(&dir).unwrap();
        let def = |n: &str| {
            format!(r#"{{"version":1,"name":"{n}","label":"X","transport":"stdio","command":"c"}}"#)
        };
        for n in ["my", "my-lin", "atlas-x", "fine"] {
            std::fs::write(dir.join(format!("{n}.json")), def(n)).unwrap();
        }
        for n in ["my", "my-lin", "atlas-x"] {
            assert!(
                matches!(s.server(n), Loaded::Unreadable(e) if e.contains("told apart")),
                "{n}"
            );
        }
        assert!(matches!(s.server("fine"), Loaded::Ok(_)));
    }

    #[test]
    fn a_name_an_agent_made_up_names_no_file() {
        let t = tempfile::tempdir().unwrap();
        let s = CapabilityStore::new(t.path());
        for bad in ["../crew", "a/b", "", "A", "atlas"] {
            assert_eq!(s.server(bad), Loaded::Missing, "{bad:?}");
        }
    }

    #[test]
    fn a_definition_whose_name_is_not_its_file_is_not_that_server() {
        let t = tempfile::tempdir().unwrap();
        let s = CapabilityStore::new(t.path());
        let dir = t.path().join("capabilities/servers");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("one.json"),
            r#"{"version":1,"name":"two","label":"T","transport":"stdio","command":"c"}"#,
        )
        .unwrap();
        assert!(matches!(s.server("one"), Loaded::Unreadable(e) if e.contains("another server")));
        assert_eq!(s.server_names(), ["one"]);
    }
}
