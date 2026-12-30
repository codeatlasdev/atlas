//! `land:` — how `atlas work land` ends a change that was proven.
//!
//! ```yaml
//! land:
//!   how: merge                       # ready (default) | push | merge
//!   merge: gh pr merge {pr} --squash --match-head-commit {head}
//!   generated:                       # files a command rewrites: their conflicts are not a person's to solve
//!     'i18n/**/lock.json': bun run i18n:fix
//! ```

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LandHow {
    /// Push the proven branch and leave it for a person.
    #[default]
    Ready,
    /// A repository without pull requests: fast-forward the base. Never a force.
    Push,
    /// Run `merge`.
    Merge,
}

/// The `land:` block. Read from the base branch, so a change cannot decide how it lands itself.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct LandConfig {
    #[serde(default)]
    pub how: LandHow,
    /// The merge command of `how: merge`, with `{pr}`, `{branch}` and `{head}`. Its refusal is the landing's.
    #[serde(default)]
    pub merge: Option<String>,
    /// Glob of generated files -> the command that writes them again after a merge of the base.
    #[serde(default)]
    pub generated: BTreeMap<String, String>,
}
