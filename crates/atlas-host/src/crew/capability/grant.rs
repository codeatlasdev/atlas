//! A grants file (`crew.json`, `projects/<key>.json`, `teams/<team id>.json`, `crewmates/<id>.json`) and how the
//! files of a crewmate are read together.
//!
//! ```json
//! {
//!   "version": 1,
//!   "grants": [
//!     { "id": "linear-read", "effect": "allow", "server": "linear", "tools": ["list_*", "get_*"], "reason": "triage" },
//!     { "id": "no-ui", "effect": "deny", "tools": ["capture", "ui_gate", "set_ui"] }
//!   ]
//! }
//! ```
//!
//! * `effect`: `allow` or `deny`.
//! * `server`: an external server's name. Left out, the entry is about hostd's own tools (`tools` names them).
//! * `tools`: exact names or globs (`*` is any run of characters), case sensitive. Left out with a `server`: every
//!   tool of it.
//! * `reason`: what the crewmate is told when the entry refuses a call.
//!
//! # Reading the files together
//!
//! Crew, project, team, crewmate, in that order (the order of [`crate::crew::policy`]'s files). **The most
//! restrictive entry wins**: any `deny` that matches refuses, whichever scope it is in, and a narrower scope cannot
//! lift it. Otherwise an `allow` grants an external server's tool; hostd's own tools are granted unless a `deny`
//! names them, and an external server's tool nobody allows is refused. A file that exists and cannot be used refuses
//! every optional tool and every external server for the crewmates it covers (fail closed); the core tools
//! ([`super::CORE`]) are never refused.

use serde::{Deserialize, Serialize};

use super::store::{Checked, Loaded};

pub(crate) const VERSION: u32 = 1;
/// Most entries in one file.
pub(crate) const MAX_ENTRIES: usize = 64;

fn version() -> u32 {
    VERSION
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Effect {
    Allow,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub id: String,
    pub effect: Effect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct File {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub grants: Vec<Entry>,
}

impl Default for File {
    fn default() -> Self {
        Self {
            version: VERSION,
            grants: vec![],
        }
    }
}

/// What a grant is asked about.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target<'a> {
    /// One of hostd's own tools.
    Builtin(&'a str),
    /// A tool of an external server; `tool` is `None` for the server as a whole (is it granted at all).
    External {
        server: &'a str,
        tool: Option<&'a str>,
    },
}

/// What the files make of a [`Target`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Granted; the scope of the narrowest `allow` that says so, `None` for hostd's own tools nobody named.
    Granted { scope: Option<&'static str> },
    /// A `deny` refuses it: the scope, the entry's id and its reason.
    Denied {
        scope: &'static str,
        id: String,
        reason: Option<String>,
    },
    /// An external server nobody allowed.
    NotGranted,
    /// A file cannot be used.
    Unreadable(String),
}

/// `*` matches any run of characters (also none); everything else matches itself.
pub(crate) fn glob(pattern: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pattern.chars().collect(), s.chars().collect());
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if pi < p.len() && p[pi] == s[si] {
            pi += 1;
            si += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

impl Entry {
    /// Whether `pattern` names `name`. An `allow` is exact (a glob over the spelling the owner knows). A `deny` also
    /// matches the spelling an engine reports, which rewrites characters of a name (`delete-issue` is `delete_issue`,
    /// `files.delete` is `files_delete`): it only ever fails closed.
    fn names(&self, pattern: &str, name: &str) -> bool {
        glob(pattern, name)
            || self.effect == Effect::Deny
                && glob(&super::server::norm(pattern), &super::server::norm(name))
    }

    fn matches(&self, target: Target) -> bool {
        match target {
            Target::Builtin(name) => {
                self.server.is_none() && self.tools.iter().any(|t| self.names(t, name))
            }
            Target::External { server, tool } => {
                self.server.as_deref() == Some(server)
                    && match tool {
                        // The server as a whole: an entry that names tools only decides those tools.
                        None => self.effect == Effect::Allow || self.covers_all(),
                        Some(tool) => {
                            self.tools.is_empty() || self.tools.iter().any(|t| self.names(t, tool))
                        }
                    }
            }
        }
    }

    /// Names no tool, or names `*`: every tool of its server.
    fn covers_all(&self) -> bool {
        self.tools.is_empty() || self.tools.iter().any(|t| t == "*")
    }
}

/// What `files` (crew, project, team, crewmate, in that order, each with its scope name) make of `target`.
pub(crate) fn decide(files: &[(&'static str, Loaded<File>)], target: Target) -> Decision {
    let mut granted = None;
    for (scope, loaded) in files {
        match loaded {
            Loaded::Unreadable(e) => return Decision::Unreadable(e.clone()),
            Loaded::Missing => {}
            Loaded::Ok(f) => {
                for e in f.grants.iter().filter(|e| e.matches(target)) {
                    match e.effect {
                        Effect::Deny => {
                            return Decision::Denied {
                                scope,
                                id: e.id.clone(),
                                reason: e.reason.clone(),
                            };
                        }
                        Effect::Allow => granted = Some(*scope),
                    }
                }
            }
        }
    }
    // A later file's deny beats an earlier file's allow: look again for one the loop returned before reaching.
    match (granted, target) {
        (Some(scope), _) => Decision::Granted { scope: Some(scope) },
        (None, Target::Builtin(_)) => Decision::Granted { scope: None },
        (None, Target::External { .. }) => Decision::NotGranted,
    }
}

impl File {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "version {} is not one this hostd reads (it reads {VERSION})",
                self.version
            ));
        }
        if self.grants.len() > MAX_ENTRIES {
            return Err(format!("grants holds at most {MAX_ENTRIES} entries"));
        }
        let mut seen = std::collections::HashSet::new();
        for e in &self.grants {
            let id_ok = (1..=64).contains(&e.id.len())
                && e.id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
            if !id_ok {
                return Err(format!(
                    "grant id {:?} is 1 to 64 characters of A-Z a-z 0-9 . _ : -",
                    e.id
                ));
            }
            if !seen.insert(e.id.as_str()) {
                return Err(format!("grant id {:?} is used twice", e.id));
            }
            if let Some(s) = &e.server
                && !super::server::valid_name(s)
            {
                return Err(format!("grant {:?}: {s:?} is not a server name", e.id));
            }
            if e.server.is_none() && e.tools.is_empty() {
                return Err(format!(
                    "grant {:?} names no server and no tool: it would be about nothing",
                    e.id
                ));
            }
            if e.tools.len() > 64 {
                return Err(format!("grant {:?}: at most 64 tools", e.id));
            }
            for t in &e.tools {
                if t.is_empty()
                    || t.len() > 128
                    || t.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    return Err(format!(
                        "grant {:?}: tool {t:?} is not a name or a glob",
                        e.id
                    ));
                }
                if e.server.is_none() && super::CORE.contains(&t.as_str()) {
                    return Err(format!(
                        "grant {:?}: {t} is a core tool and cannot be granted or revoked",
                        e.id
                    ));
                }
            }
            if e.reason
                .as_deref()
                .is_some_and(|r| r.len() > 500 || r.chars().any(char::is_control))
            {
                return Err(format!(
                    "grant {:?}: reason is at most 500 characters on one line",
                    e.id
                ));
            }
        }
        Ok(())
    }

    /// `entries` merged in by id (a new id is added, an existing one replaced) and `remove`d ids dropped.
    pub(crate) fn merged(&self, set: Vec<Entry>, remove: &[String]) -> File {
        let mut grants = self.grants.clone();
        grants.retain(|e| !remove.contains(&e.id));
        for e in set {
            match grants.iter_mut().find(|g| g.id == e.id) {
                Some(slot) => *slot = e,
                None => grants.push(e),
            }
        }
        File {
            version: VERSION,
            grants,
        }
    }
}

impl Checked for File {
    fn check(&self) -> Result<(), String> {
        // tree-access: not a path: the grants file's own validation (a type named File)
        File::check(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, effect: Effect, server: Option<&str>, tools: &[&str]) -> Entry {
        Entry {
            id: id.into(),
            effect,
            server: server.map(str::to_string),
            tools: tools.iter().map(|t| t.to_string()).collect(),
            reason: None,
        }
    }

    fn file(entries: Vec<Entry>) -> Loaded<File> {
        Loaded::Ok(File {
            version: VERSION,
            grants: entries,
        })
    }

    #[test]
    fn a_glob_is_any_run_of_characters() {
        assert!(glob("list_*", "list_issues"));
        assert!(glob("*", "anything"));
        assert!(glob("a*c*e", "abcde"));
        assert!(glob("exact", "exact"));
        assert!(!glob("list_*", "get_issue"));
        assert!(!glob("exact", "exactly"));
        assert!(!glob("a*c", "abd"));
    }

    #[test]
    fn a_deny_matches_the_spelling_an_engine_reports_and_an_allow_stays_exact() {
        let ext = |tool| Target::External {
            server: "linear",
            tool,
        };
        let files = vec![(
            "crew",
            file(vec![
                entry("a", Effect::Allow, Some("linear"), &["read.*"]),
                entry(
                    "d",
                    Effect::Deny,
                    Some("linear"),
                    &["delete-issue", "files.*"],
                ),
            ]),
        )];
        // omp reports `delete-issue` as `delete_issue`, and `files.delete` as `files_delete`.
        for t in [
            "delete-issue",
            "delete_issue",
            "files.delete",
            "files_delete",
        ] {
            assert!(
                matches!(decide(&files, ext(Some(t))), Decision::Denied { .. }),
                "{t}"
            );
        }
        // An allow is not widened the same way: `read_x` is not `read.x`, so it stays not granted (fail closed).
        assert_eq!(
            decide(&files, ext(Some("read.x"))),
            Decision::Granted {
                scope: Some("crew")
            }
        );
        assert_eq!(decide(&files, ext(Some("read_x"))), Decision::NotGranted);
    }

    #[test]
    fn hostds_own_tools_are_granted_unless_a_deny_names_them() {
        let none: Vec<(&'static str, Loaded<File>)> = vec![];
        assert_eq!(
            decide(&none, Target::Builtin("capture")),
            Decision::Granted { scope: None }
        );
        let files = vec![(
            "crew",
            file(vec![entry(
                "no-ui",
                Effect::Deny,
                None,
                &["capture", "ui_*"],
            )]),
        )];
        for t in ["capture", "ui_gate"] {
            assert!(matches!(
                decide(&files, Target::Builtin(t)),
                Decision::Denied { scope: "crew", .. }
            ));
        }
        assert_eq!(
            decide(&files, Target::Builtin("locate")),
            Decision::Granted { scope: None }
        );
    }

    #[test]
    fn an_external_tool_needs_an_allow_and_a_deny_anywhere_beats_it() {
        let allow = entry("a", Effect::Allow, Some("linear"), &[]);
        let deny = entry("d", Effect::Deny, Some("linear"), &["delete_*"]);
        let ext = |tool| Target::External {
            server: "linear",
            tool,
        };
        assert_eq!(decide(&[], ext(Some("list"))), Decision::NotGranted);
        // Allowed at the crew, denied for one tool at the crewmate: the deny of a narrower scope refuses that tool only.
        let files = vec![
            ("crew", file(vec![allow.clone()])),
            ("crewmate", file(vec![deny.clone()])),
        ];
        assert_eq!(
            decide(&files, ext(Some("list"))),
            Decision::Granted {
                scope: Some("crew")
            }
        );
        assert!(matches!(
            decide(&files, ext(Some("delete_issue"))),
            Decision::Denied {
                scope: "crewmate",
                ..
            }
        ));
        // Denied at the crew, allowed for the crewmate: the wider deny stands.
        let files = vec![
            ("crew", file(vec![deny.clone()])),
            ("crewmate", file(vec![allow])),
        ];
        assert!(matches!(
            decide(&files, ext(Some("delete_issue"))),
            Decision::Denied { scope: "crew", .. }
        ));
        // The server as a whole is granted while a deny names only some of its tools.
        assert!(matches!(
            decide(&files, ext(None)),
            Decision::Granted { .. }
        ));
    }

    #[test]
    fn a_deny_of_every_tool_refuses_the_server() {
        let files = vec![
            (
                "crew",
                file(vec![entry("a", Effect::Allow, Some("linear"), &[])]),
            ),
            (
                "crewmate",
                file(vec![entry("d", Effect::Deny, Some("linear"), &[])]),
            ),
        ];
        assert!(matches!(
            decide(
                &files,
                Target::External {
                    server: "linear",
                    tool: None
                }
            ),
            Decision::Denied {
                scope: "crewmate",
                ..
            }
        ));
    }

    #[test]
    fn an_unreadable_file_refuses_everything_it_could_have_decided() {
        let files = vec![("project", Loaded::Unreadable("not json".into()))];
        assert_eq!(
            decide(&files, Target::Builtin("capture")),
            Decision::Unreadable("not json".into())
        );
        assert!(matches!(
            decide(
                &files,
                Target::External {
                    server: "x",
                    tool: Some("y")
                }
            ),
            Decision::Unreadable(_)
        ));
    }

    #[test]
    fn a_file_is_checked_before_it_is_stored() {
        let ok = File {
            version: 1,
            grants: vec![entry("a", Effect::Allow, Some("linear"), &[])],
        };
        assert_eq!(ok.check(), Ok(()));
        let bad = |g: Vec<Entry>| {
            File {
                version: 1,
                grants: g,
            }
            .check()
            .unwrap_err()
        };
        assert!(bad(vec![entry("a", Effect::Deny, None, &[])]).contains("about nothing"));
        assert!(bad(vec![entry("a", Effect::Deny, None, &["ask_user"])]).contains("core"));
        assert!(
            bad(vec![
                entry("a", Effect::Deny, None, &["x"]),
                entry("a", Effect::Deny, None, &["y"])
            ])
            .contains("twice")
        );
        assert!(bad(vec![entry("a b", Effect::Deny, None, &["x"])]).contains("id"));
        assert!(bad(vec![entry("a", Effect::Allow, Some("At_las"), &[])]).contains("server name"));
        assert!(
            File {
                version: 2,
                grants: vec![]
            }
            .check()
            .unwrap_err()
            .contains("version 2")
        );
        // A core tool named under a server is an external tool that happens to share a name: allowed.
        assert_eq!(
            File {
                version: 1,
                grants: vec![entry("a", Effect::Deny, Some("linear"), &["ask_user"])]
            }
            .check(),
            Ok(())
        );
    }

    #[test]
    fn a_merge_replaces_by_id_and_removes() {
        let base = File {
            version: 1,
            grants: vec![
                entry("a", Effect::Allow, Some("x"), &[]),
                entry("b", Effect::Deny, None, &["capture"]),
            ],
        };
        let out = base.merged(
            vec![
                entry("a", Effect::Deny, Some("x"), &[]),
                entry("c", Effect::Deny, None, &["locate"]),
            ],
            &["b".to_string()],
        );
        let ids: Vec<_> = out
            .grants
            .iter()
            .map(|g| (g.id.as_str(), g.effect))
            .collect();
        assert_eq!(ids, [("a", Effect::Deny), ("c", Effect::Deny)]);
    }
}
