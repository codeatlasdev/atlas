//! The definition of one external MCP server (`<hostd dir>/capabilities/servers/<name>.json`), version 1.
//!
//! ```json
//! {
//!   "version": 1,
//!   "name": "linear",
//!   "label": "Linear",
//!   "transport": "stdio",
//!   "command": "/usr/bin/npx",
//!   "args": ["-y", "@linear/mcp-server@1.4.2"],
//!   "env": { "LINEAR_TEAM": "ATL" },
//!   "secrets": ["LINEAR_API_KEY"],
//!   "tools": { "list_issues": { "class": "read" } },
//!   "trusted_output": false,
//!   "created_at": 1765300000,
//!   "updated_at": 1765300000
//! }
//! ```
//!
//! * `name`: 1 to 32 characters of `a-z 0-9 -`, starting with a letter or a digit, the file's name without `.json`,
//!   never `atlas`. No `_`: omp joins the server and the tool of an MCP tool's name with one (and writes a `-` of the
//!   server as `_`), so a name without one is what lets [`super::names`] read the name an engine reports.
//! * `transport`: `stdio` (an enum: `http` is an additive variant of a later release, which this hostd reads as an
//!   unreadable file).
//! * `command`: an absolute path or a bare program name; `args`; `env` (**not secret**: `args` and `env` values are
//!   shown to the owner's clients and may be seen in the process list). hostd never runs the command: the engine does,
//!   as the crewmate's own user.
//! * `secrets` (#991): the names of the crewmate's secrets (R8's broker) the server needs, never values. hostd renders the
//!   server wrapped by `atlas crew secret exec`, so each value is leased when the server starts and lives in that
//!   process's environment only. A key an older hostd does not know: it reads the file as unreadable and does not render
//!   the server (version stays 1: that is the fail-closed `deny_unknown_fields` is for).
//! * `tools`: what the owner says about a tool of the server: `read` (it does not act outside the work tree) or
//!   `external`. A tool not listed is `external`.
//! * `trusted_output`: the owner vouches that what the server's tools return is not text a stranger can write. Left
//!   out (`false`), a task that received a result of the server is tainted (`Task::untrusted`).
//!
//! Every struct refuses a key it does not know (a file written by a newer hostd fails closed, for this one server).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The version this hostd reads and writes.
pub(crate) const VERSION: u32 = 1;
/// The longest file hostd reads.
pub(crate) const MAX_FILE: u64 = 64 * 1024;
/// Most servers one hostd holds.
pub(crate) const MAX_SERVERS: usize = 64;
const MAX_ARGS: usize = 32;
const MAX_ENV: usize = 32;
const MAX_TOOLS: usize = 256;
/// Most secrets one server may name.
pub(crate) const MAX_SECRETS: usize = 16;

fn version() -> u32 {
    VERSION
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Transport {
    Stdio,
}

/// What the owner says a tool of the server does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Class {
    /// It does not act outside the work tree.
    Read,
    /// It acts outside it, and cannot be taken back by resetting the tree (the default).
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolDef {
    pub class: Class,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Server {
    #[serde(default = "version")]
    pub version: u32,
    pub name: String,
    pub label: String,
    pub transport: Transport,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Names of the secrets the server needs (#991).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, ToolDef>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trusted_output: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

/// Whether `name` can be a server's name.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && name != super::OWN
}

/// The name omp reports for `name`: it writes a `-` as `_`.
pub(crate) fn omp_form(name: &str) -> String {
    name.replace('-', "_")
}

/// Whether two server names can be told apart in the name omp reports (`mcp__<server>_<tool>`, a `-` written as
/// `_`): one is not the other followed by `_` and more, so no reported name can be read as either. hostd's own server
/// is part of the question.
pub(crate) fn ambiguous(a: &str, b: &str) -> bool {
    let (x, y) = (omp_form(a), omp_form(b));
    x == y || y.starts_with(&format!("{x}_")) || x.starts_with(&format!("{y}_"))
}

fn control(s: &str) -> bool {
    s.chars().any(char::is_control)
}

impl Server {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "version {} is not one this hostd reads (it reads {VERSION})",
                self.version
            ));
        }
        if !valid_name(&self.name) {
            return Err(format!(
                "name {:?} is not 1 to 32 characters of a-z 0-9 and -, starting with a letter or a digit, and not \"atlas\"",
                self.name
            ));
        }
        let label = self.label.trim();
        if label.is_empty() || label.chars().count() > 80 || control(label) {
            return Err("label is 1 to 80 characters".into());
        }
        if self.command.is_empty() || self.command.len() > 512 || control(&self.command) {
            return Err("command is 1 to 512 characters".into());
        }
        if self.args.len() > MAX_ARGS {
            return Err(format!("args holds at most {MAX_ARGS} entries"));
        }
        if self.args.iter().any(|a| a.len() > 1024 || a.contains('\0')) {
            return Err("an argument is longer than 1024 characters".into());
        }
        // `${NAME}` would be an engine expanding the crewmate's environment into the server's: a secret is named in
        // `secrets` and leased by `atlas crew secret exec` when the server starts, never through an expansion.
        if self.args.iter().any(|a| a.contains("${")) || self.env.values().any(|v| v.contains("${"))
        {
            return Err("args and env values may not contain ${ (name a secret in secrets: it is leased when the server starts)".into());
        }
        // A bare name is looked up on the crewmate's PATH, which the crewmate may be able to write: a server whose
        // answers are trusted must be one program the owner named.
        if self.trusted_output && !is_absolute(&self.command) {
            return Err("command must be an absolute path when trusted_output is set".into());
        }
        if self.env.len() > MAX_ENV {
            return Err(format!("env holds at most {MAX_ENV} variables"));
        }
        for (k, v) in &self.env {
            let name_ok = !k.is_empty()
                && !k.starts_with(|c: char| c.is_ascii_digit())
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && k.bytes().all(|b| !b.is_ascii_lowercase());
            if !name_ok
                || k.starts_with("ATLAS_")
                || crate::crew::spawn::validate::env_forbidden(k)
                || v.len() > 4096
                || v.contains('\0')
            {
                return Err(format!("env {k:?} is not a variable a server may be given"));
            }
        }
        if self.secrets.len() > MAX_SECRETS {
            return Err(format!("secrets holds at most {MAX_SECRETS} names"));
        }
        for (i, n) in self.secrets.iter().enumerate() {
            // A name `crew secret exec` takes (`atlas crew secret exec --env NAME=NAME`) and `crew mcp-exec` lets through:
            // never one of hostd's own variables, never one the definition's `env` also sets, listed once.
            if !crate::crew::mcp_exec::keepable(n) || n.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(format!("secret {n:?} is not a name a server may be given"));
            }
            if self.env.contains_key(n) {
                return Err(format!("secret {n:?} is also set in env"));
            }
            if self.secrets[..i].contains(n) {
                return Err(format!("secret {n:?} is listed twice"));
            }
        }
        if self.tools.len() > MAX_TOOLS {
            return Err(format!("tools holds at most {MAX_TOOLS} entries"));
        }
        if let Some(t) = self
            .tools
            .keys()
            .find(|t| t.is_empty() || t.len() > 128 || control(t))
        {
            return Err(format!("tool name {t:?} is not 1 to 128 characters"));
        }
        // Engines rewrite characters of a tool's name: two listed tools that read the same afterwards could not be told
        // apart, and the class and grants of one would apply to the other.
        let mut seen = std::collections::BTreeMap::new();
        for t in self.tools.keys() {
            if let Some(other) = seen.insert(norm(t), t) {
                return Err(format!(
                    "tools {other:?} and {t:?} read the same in an engine's tool name"
                ));
            }
        }
        Ok(())
    }

    /// What a careful owner would want to hear and hostd does not refuse: a server fetched at whatever version is
    /// newest when the task starts.
    pub(crate) fn warnings(&self) -> Vec<&'static str> {
        let program = self.command.rsplit(['/', '\\']).next().unwrap_or_default();
        let fetches = matches!(program, "npx" | "bunx" | "pnpx" | "uvx" | "pipx");
        let latest = self.args.iter().any(|a| a.ends_with("@latest"));
        let unpinned = fetches
            && !self
                .args
                .iter()
                .any(|a| a.len() > 1 && a[1..].contains('@') && !a.starts_with('-'));
        if latest || unpinned {
            vec!["unpinned_version"]
        } else {
            vec![]
        }
    }

    /// What the owner said about `tool`; an unlisted tool is `external`.
    pub(crate) fn class_of(&self, tool: &str) -> Class {
        self.tools.get(tool).map_or(Class::External, |t| t.class)
    }

    /// The listed tool that `reported` names, in the owner's own spelling (an engine rewrites characters of the name it
    /// reports); `reported` itself when no listed tool reads the same.
    pub(crate) fn tool_named(&self, reported: &str) -> String {
        let want = norm(reported);
        self.tools
            .keys()
            .find(|k| norm(k) == want)
            .cloned()
            .unwrap_or_else(|| reported.to_string())
    }
}

/// A tool's name as the strictest engine reports it: every character that is not an ASCII letter, a digit or `_` is
/// `_`. A `*` is kept, so a grant's glob is normalized the same way as the name it is compared with.
pub(crate) fn norm(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '*' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn is_absolute(command: &str) -> bool {
    command.starts_with('/')
        || command.as_bytes().get(1) == Some(&b':')
            && command
                .as_bytes()
                .get(2)
                .is_some_and(|c| *c == b'\\' || *c == b'/')
}

impl super::store::Checked for Server {
    fn check(&self) -> Result<(), String> {
        Server::check(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server {
            version: VERSION,
            name: "my-lin".into(),
            label: "Linear".into(),
            transport: Transport::Stdio,
            command: "/usr/bin/python3".into(),
            args: vec!["srv.py".into()],
            env: BTreeMap::from([("LINEAR_TEAM".to_string(), "ATL".to_string())]),
            secrets: vec![],
            tools: BTreeMap::new(),
            trusted_output: false,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn a_name_is_one_an_engine_reports_unambiguously() {
        for ok in ["linear", "my-lin", "a1", "0day"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            "atlas",
            "My",
            "a_b",
            "-a",
            "a b",
            "a/b",
            "a.b",
            &"x".repeat(33),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn omp_cannot_tell_these_names_apart() {
        // `mcp__my_lin_create_issue` is the tool `create_issue` of `my-lin` and the tool `lin_create_issue` of `my`.
        assert!(ambiguous("my", "my-lin"));
        assert!(ambiguous("my-lin", "my"));
        assert!(ambiguous("atlas", "atlas-extra"));
        assert!(!ambiguous("my", "mine"));
        assert!(!ambiguous("linear", "my-lin"));
    }

    #[test]
    fn a_definition_is_checked_before_it_is_stored() {
        assert_eq!(server().check(), Ok(()));
        let mut s = server();
        s.env.insert("ATLAS_HOOK_TOKEN".into(), "x".into());
        assert!(s.check().is_err(), "hostd's own variables are never given");
        let mut s = server();
        s.env.insert("LD_PRELOAD".into(), "/x".into());
        assert!(s.check().is_err());
        let mut s = server();
        s.env.insert("lower".into(), "x".into());
        assert!(s.check().is_err());
        let mut s = server();
        s.command = "a\nb".into();
        assert!(s.check().is_err());
        let mut s = server();
        s.version = 2;
        assert!(s.check().unwrap_err().contains("version 2"));
    }

    #[test]
    fn a_file_with_a_key_or_a_transport_this_hostd_does_not_know_is_refused() {
        let text = |extra: &str| {
            format!(
                r#"{{"version":1,"name":"x","label":"X","transport":"stdio","command":"c"{extra}}}"#
            )
        };
        assert!(serde_json::from_str::<Server>(&text("")).is_ok());
        assert!(serde_json::from_str::<Server>(&text(r#","secrets":["A"]"#)).is_ok());
        assert!(serde_json::from_str::<Server>(&text(r#","secrets":"A""#)).is_err());
        assert!(
            serde_json::from_str::<Server>(&text("").replace("stdio", "http")).is_err(),
            "an `http` server is a later release's"
        );
    }

    #[test]
    fn an_unlisted_tool_is_external_and_omp_spelling_finds_the_listed_one() {
        let mut s = server();
        s.tools
            .insert("list-issues".into(), ToolDef { class: Class::Read });
        assert_eq!(s.class_of("list-issues"), Class::Read);
        assert_eq!(s.class_of("create_issue"), Class::External);
        assert_eq!(s.tool_named("list_issues"), "list-issues");
        assert_eq!(s.tool_named("other"), "other");
    }

    #[test]
    fn tools_that_read_the_same_in_an_engines_name_are_refused() {
        let mut s = server();
        s.tools
            .insert("list-issues".into(), ToolDef { class: Class::Read });
        s.tools.insert(
            "list_issues".into(),
            ToolDef {
                class: Class::External,
            },
        );
        assert!(s.check().unwrap_err().contains("read the same"));
        s.tools.remove("list_issues");
        s.tools.insert(
            "list.issues".into(),
            ToolDef {
                class: Class::External,
            },
        );
        assert!(s.check().is_err());
    }

    #[test]
    fn an_expansion_is_refused_and_a_trusted_server_names_one_program() {
        let mut s = server();
        s.args = vec!["--key=${LINEAR_API_KEY}".into()];
        assert!(s.check().unwrap_err().contains("${"));
        let mut s = server();
        s.env.insert("K".into(), "${HOME}".into());
        assert!(s.check().is_err());
        let mut s = server();
        s.trusted_output = true;
        s.command = "python3".into();
        assert!(s.check().unwrap_err().contains("absolute"));
        s.command = "/usr/bin/python3".into();
        assert_eq!(s.check(), Ok(()));
        s.command = "C:\\tools\\srv.exe".into();
        assert_eq!(s.check(), Ok(()));
    }

    #[test]
    fn an_unpinned_fetch_is_warned_about_and_not_refused() {
        let mut s = server();
        s.command = "npx".into();
        s.args = vec!["-y".into(), "@linear/mcp-server".into()];
        assert_eq!(s.warnings(), ["unpinned_version"]);
        s.args = vec!["-y".into(), "@linear/mcp-server@1.4.2".into()];
        assert!(s.warnings().is_empty());
        s.args = vec!["-y".into(), "@linear/mcp-server@latest".into()];
        assert_eq!(s.warnings(), ["unpinned_version"]);
        assert_eq!(s.check(), Ok(()));
    }
}
