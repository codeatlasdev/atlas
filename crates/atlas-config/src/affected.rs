//! `affected:` — the project's declared graph of what a change affects, read by the MCP tool
//! `atlas_affected`.
//!
//! ```yaml
//! affected:
//!   command: bun scripts/affected.ts --json   # changed files on stdin, {tasks,tests,routes,builds} on stdout
//!   rules:                                    # or declare it here: files matching → what they affect
//!     - match: ['crates/atlas-core/**']
//!       tasks: [Run checks]                   # action labels
//!       tests: ['cargo test -p atlas-core']
//!       routes: [/docs]
//!       builds: [site]
//!   checks:                                   # what `atlas work check` runs
//!     - id: unit
//!       run: bun test
//!       match: ['src/**', 'package.json']
//!   ignore: ['**/*.md']                       # paths no check reads
//! ```
//!
//! `command` wins over `rules`, and `rules` over `checks`; without any, `atlas_affected` falls back to the actions whose
//! `cache.inputs` match the changed files.

use schemars::JsonSchema;
use serde::Deserialize;

/// The `affected:` block.
#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct AffectedConfig {
    /// Shell command run in the project root. It receives the changed files on stdin (one per
    /// line, relative to the project root) and prints JSON `{tasks, tests, routes, builds}` (every
    /// key optional, each a list of strings). Wins over `rules`.
    #[serde(default)]
    pub command: Option<String>,
    /// Declared graph: when a changed file matches `match`, the rule's tasks, tests, routes and
    /// builds are affected. Used when there is no `command`.
    #[serde(default)]
    pub rules: Vec<AffectedRule>,
    /// The project's checks, run by `atlas work check`. A changed path that no check matches and `ignore`
    /// does not name runs all of them.
    #[serde(default)]
    pub checks: Vec<AffectedCheck>,
    /// Globs of the paths no check reads (docs, metadata): changing them runs nothing.
    #[serde(default)]
    pub ignore: Vec<String>,
}

/// One check of `atlas work check`.
#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct AffectedCheck {
    /// Name, unique: letters, digits, `.`, `_` and `-`.
    pub id: String,
    /// Shell command, run in the project root. Exit 0 passes.
    pub run: String,
    /// Globs relative to the project root: a changed file matching one reaches the check.
    #[serde(rename = "match", default)]
    pub matches: Vec<String>,
    /// Builds or runs a big suite: it waits its turn in the machine-wide heavy queue.
    #[serde(default)]
    pub heavy: bool,
    /// Its result can change with the tree unchanged (network, clock): it is never resumed.
    #[serde(default)]
    pub volatile: bool,
    /// Seconds it may take, the wait for the queue aside. Over it the run says so and names the slowest tests; it does not fail.
    #[serde(default)]
    pub budget: Option<u64>,
    /// Paths that must exist to run it (`node_modules`). One missing: it cannot run here.
    #[serde(default)]
    pub needs: Vec<String>,
    /// The command that makes this machine able to run it (`bun install`).
    #[serde(default)]
    pub setup: Option<String>,
    /// It changes files of the tree while it runs: it starts when every other check is done, and alone.
    #[serde(default)]
    pub writes: bool,
}

/// A check `affected.command` chose, with why it did.
pub type AnsweredCheck = (AffectedCheck, Vec<String>);

/// The `checks` an `affected.command` printed, each with its `why`: the shape and the rules of the configuration's,
/// without `match` (the command already chose). `None`: the answer has no `checks`. `Err`: what is wrong with them.
pub fn answered_checks(answer: &serde_json::Value) -> Result<Option<Vec<AnsweredCheck>>, String> {
    let Some(checks) = answer.get("checks") else {
        return Ok(None);
    };
    let list = checks.as_array().ok_or("checks: must be a list")?;
    let mut out = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        let bad = |e: serde_json::Error| format!("checks[{i}]: {e}");
        let mut v = v.clone();
        let why = v.as_object_mut().and_then(|o| o.remove("why"));
        let why = why
            .map_or_else(|| Ok(Vec::new()), serde_json::from_value)
            .map_err(bad)?;
        out.push((serde_json::from_value(v).map_err(bad)?, why));
    }
    let checks: Vec<&AffectedCheck> = out.iter().map(|(c, _)| c).collect();
    match crate::validate::check_problems(&checks, false).first() {
        Some(p) => Err(format!(
            "{}: {}",
            p.path.trim_start_matches("affected."),
            p.message
        )),
        None => Ok(Some(out)),
    }
}

/// One line of the declared graph.
#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct AffectedRule {
    /// Globs relative to the project root (`**` crosses folders). Any changed file matching one
    /// selects the rule.
    #[serde(rename = "match", default)]
    pub matches: Vec<String>,
    /// Action labels to run (see `actions:`).
    #[serde(default)]
    pub tasks: Vec<String>,
    /// Test commands or names.
    #[serde(default)]
    pub tests: Vec<String>,
    /// Routes (pages, endpoints) whose output can change.
    #[serde(default)]
    pub routes: Vec<String>,
    /// Builds (packages, sites, artifacts) to rebuild.
    #[serde(default)]
    pub builds: Vec<String>,
}

impl AffectedConfig {
    /// The core view of this block.
    pub fn declared(&self) -> atlas_core::affected::Declared {
        atlas_core::affected::Declared {
            command: self.command.clone(),
            rules: self
                .rules
                .iter()
                .map(|r| atlas_core::affected::Rule {
                    matches: r.matches.clone(),
                    tasks: r.tasks.clone(),
                    tests: r.tests.clone(),
                    routes: r.routes.clone(),
                    builds: r.builds.clone(),
                })
                .collect(),
            checks: self
                .checks
                .iter()
                .map(|c| atlas_core::affected::CheckRule {
                    id: c.id.clone(),
                    run: c.run.clone(),
                    matches: c.matches.clone(),
                })
                .collect(),
            ignore: self.ignore.clone(),
        }
    }
}
