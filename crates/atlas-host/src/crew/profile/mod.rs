//! Project profiles (#686, A2): what a crew must know about one repository.
//!
//! A profile has two halves, and they do not trust each other the same way.
//!
//! * **Authority** is hostd's own: a policy file per project (`crew/policy/projects/<key>.json`, see
//!   [`super::policy`]), made from a [`templates`] template when the owner first gives a crewmate the repository
//!   ([`templates::apply`]). The repository cannot change it: a pull request that loosened it would loosen it
//!   for the crewmate that wrote the pull request.
//! * **Description** is the repository's: `.atlas/crew.yaml`, read from the task's work tree when each task
//!   starts (`runner::profile`), so a change merged to the base branch is in force from the next task on. It states
//!   the gate, what done means, the services and tools the work needs, and may *add* `deny` and `hold` rules of
//!   the same shape as a policy rule. It can only restrict: an `allow`, in the `allow` list or as the `effect` of
//!   a rule, is ignored and recorded ([`Ignored`], audited as `profile_rule_ignored`).
//!
//! # The file
//!
//! ```yaml
//! version: 1                      # optional; the only version is 1
//! gate: bun run check             # the command whose exit code says the work is good
//! checks_changed: bun run check-types
//! done:                           # what a finished task shows, one line each
//!   - bun run check is clean
//! services: [redis, server]       # names from atlas.yaml
//! toolchain: [go version, air -v] # programs that must be installed; see below
//! branch_prefix: [feat/, fix/]    # one value or a list
//! changelog: CHANGELOG.md         # where a change is written down
//! language: pt-BR                 # the language of product text
//! deny:                           # policy rules, without `effect` (the list says it)
//!   - id: repo.no-deploy
//!     match: { argv_prefix: [bun, run, deploy] }
//!     reason: a person deploys
//! hold: []
//! allow: []                       # ignored: a repository cannot loosen what its owner holds
//! ```
//!
//! Every field is optional; a key hostd does not know makes the file invalid, so a typo is never a silent default.
//! A file that is there and cannot be used (not YAML, an unknown key, a field of the wrong kind, a rule that does
//! not compile, larger than 64 KiB, a link) is **not** read as an empty profile: the task waits on a card that
//! names the error (`runner::profile`).
//!
//! `toolchain` entries are command lines (`air -v`); hostd never runs them. It checks that the program, the first
//! word, is installed where the crewmate's agent looks for programs ([`toolchain`]): running text a pull request
//! wrote, as hostd, would be a way around every rule. Reading a version is the agent's job, under policy.
//!
//! What a profile adds to a task: [`Profile::section`] is the project section of its prompt; its rules are the
//! task's `repo` rules ([`super::policy::PolicyStore::set_repo_rules`]); [`evidence`] lists a change to the file
//! made by the task itself.

pub(crate) mod evidence;
pub(crate) mod templates;
#[cfg(test)]
mod tests;
pub(crate) mod toolchain;

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::policy::rule::{self, Effect, Rule};
use super::spawn::layout;

/// Where the profile is, relative to the work tree.
pub(crate) const PATH: &str = ".atlas/crew.yaml";
/// The longest profile hostd reads.
const MAX_FILE: u64 = 64 * 1024;
/// The longest list of a field, and the longest text of a line.
const MAX_LIST: usize = 50;
const MAX_LINE: usize = 500;

/// A repository rule hostd did not take: an `allow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ignored {
    /// The list it was in: `allow`, or `deny` / `hold` for a rule that says `effect: allow`.
    pub list: &'static str,
    /// Its id, or its position (`#2`) when it has none.
    pub id: String,
}

/// A profile that was read and checked.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub gate: Option<String>,
    pub checks_changed: Option<String>,
    pub done: Vec<String>,
    pub services: Vec<String>,
    pub toolchain: Vec<String>,
    pub branch_prefix: Vec<String>,
    pub changelog: Option<String>,
    pub language: Option<String>,
    /// The `deny` and `hold` rules, checked together like a policy file.
    pub rules: Vec<Rule>,
    pub ignored: Vec<Ignored>,
}

/// The file as it is written. Rules stay JSON until [`parse`] gives each its effect.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    gate: Option<String>,
    #[serde(default)]
    checks_changed: Option<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    done: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    services: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    toolchain: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    branch_prefix: Vec<String>,
    #[serde(default)]
    changelog: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    deny: Vec<Value>,
    #[serde(default)]
    hold: Vec<Value>,
    #[serde(default)]
    allow: Vec<Value>,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(v) => vec![v],
        OneOrMany::Many(v) => v,
    })
}

/// Read `.atlas/crew.yaml` of the tree at `work`: `Ok(None)` when the repository has none (no file, or no folder to
/// hold it). Only a file that is there and cannot be used is an error. The file is the
/// crewmate's to write, so it is opened without following a link anywhere on the way ([`layout::read_beneath`]).
pub(crate) fn read(work: &Path) -> Result<Option<Profile>, String> {
    // tree-access: the crewmate's own file, read beneath its work tree with no link followed
    let text = match layout::read_beneath(work, PATH, MAX_FILE) {
        Ok(t) => t,
        // A component of the path that is not a directory (a `.atlas` that is a file) holds no file either.
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(format!("cannot read it: {e}")),
    };
    parse(&text).map(Some)
}

/// Check a profile's text.
pub(crate) fn parse(text: &str) -> Result<Profile, String> {
    // An empty file, or one of comments, is a profile that says nothing.
    let raw = serde_norway::from_str::<Option<Raw>>(text)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if raw.version.is_some_and(|v| v != 1) {
        return Err(format!(
            "version {} is not one this hostd reads (it reads 1)",
            raw.version.unwrap_or_default()
        ));
    }
    let mut p = Profile {
        gate: line("gate", raw.gate)?,
        checks_changed: line("checks_changed", raw.checks_changed)?,
        changelog: line("changelog", raw.changelog)?,
        language: line("language", raw.language)?,
        done: lines("done", raw.done)?,
        services: names("services", raw.services, false)?,
        toolchain: lines("toolchain", raw.toolchain)?,
        branch_prefix: names("branch_prefix", raw.branch_prefix, true)?,
        ..Profile::default()
    };
    if let Some(l) = &p.language
        && (l.len() > 16 || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return Err(format!(
            "language {l:?} is a language tag such as en or pt-BR"
        ));
    }
    for entry in &p.toolchain {
        if toolchain::program_of(entry).is_none() {
            return Err(format!(
                "toolchain entry {entry:?} must start with the name of a program (letters, digits and . _ + -)"
            ));
        }
    }
    p.rules = rules(
        [
            ("deny", Effect::Deny, raw.deny),
            ("hold", Effect::Hold, raw.hold),
            ("allow", Effect::Allow, raw.allow),
        ],
        &mut p.ignored,
    )?;
    Ok(p)
}

/// The rules of the three lists: deny and hold ones, checked as one file; an allow is only noted.
fn rules(
    lists: [(&'static str, Effect, Vec<Value>); 3],
    ignored: &mut Vec<Ignored>,
) -> Result<Vec<Rule>, String> {
    let mut rules = vec![];
    for (list, effect, entries) in lists {
        if entries.len() > MAX_LIST {
            return Err(format!("{list} holds at most {MAX_LIST} rules"));
        }
        for (i, mut entry) in entries.into_iter().enumerate() {
            let id = entry["id"]
                .as_str()
                .map_or_else(|| format!("#{}", i + 1), str::to_string);
            let Some(obj) = entry.as_object_mut() else {
                // An allow is not read at all: it is ignored whatever it says.
                if effect == Effect::Allow {
                    ignored.push(Ignored { list, id });
                    continue;
                }
                return Err(format!("{list} rule {} is not a mapping", i + 1));
            };
            // The list says what a rule does; a rule may say it too, but never something else.
            let said = match obj.remove("effect") {
                None => effect,
                Some(v) => serde_json::from_value::<Effect>(v)
                    .map_err(|e| format!("{list} rule {id:?}: effect: {e}"))?,
            };
            if effect == Effect::Allow || said == Effect::Allow {
                ignored.push(Ignored { list, id });
                continue;
            }
            if said != effect {
                return Err(format!(
                    "{list} rule {id:?} says effect {}: it is in the {list} list",
                    said.name()
                ));
            }
            obj.insert(
                "effect".into(),
                serde_json::to_value(effect).unwrap_or_default(),
            );
            let rule: Rule =
                serde_json::from_value(entry).map_err(|e| format!("{list} rule {id:?}: {e}"))?;
            if !rule.conditions.is_empty() {
                return Err(format!(
                    "{list} rule {id:?}: conditions are the owner's (a repository's rules only restrict, a pull request could loosen its own)"
                ));
            }
            rules.push(rule);
        }
    }
    // tree-access: builds the in-memory policy file value to check its rules; nothing is opened
    rule::File::new(rules.clone()).check(false)?;
    Ok(rules)
}

fn line(field: &str, value: Option<String>) -> Result<Option<String>, String> {
    let Some(v) = value else { return Ok(None) };
    let v = v.trim().to_string();
    one_line(field, &v)?;
    Ok(Some(v))
}

fn lines(field: &str, values: Vec<String>) -> Result<Vec<String>, String> {
    if values.len() > MAX_LIST {
        return Err(format!("{field} holds at most {MAX_LIST} entries"));
    }
    values
        .into_iter()
        .map(|v| {
            let v = v.trim().to_string();
            one_line(field, &v)?;
            Ok(v)
        })
        .collect()
}

/// A list of short names (up to 64 characters of letters, digits and `. _ -`, and `/` when `slash`).
fn names(field: &str, values: Vec<String>, slash: bool) -> Result<Vec<String>, String> {
    let values = lines(field, values)?;
    for v in &values {
        let ok = |c: char| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') || (slash && c == '/')
        };
        if v.len() > 64 || !v.chars().all(ok) {
            return Err(format!(
                "{field} entry {v:?}: a name of up to 64 characters made of letters, digits and . _ -{}",
                if slash { " /" } else { "" }
            ));
        }
    }
    Ok(values)
}

fn one_line(field: &str, v: &str) -> Result<(), String> {
    if v.is_empty() {
        return Err(format!("{field} has an empty entry"));
    }
    if v.chars().count() > MAX_LINE {
        return Err(format!(
            "{field} has a line longer than {MAX_LINE} characters"
        ));
    }
    if v.chars().any(char::is_control) {
        return Err(format!("{field} is one line of plain text"));
    }
    Ok(())
}

impl Profile {
    /// The project section of the task's prompt: what the repository says about itself, and that it cannot
    /// widen what the agent may do. Empty for a profile that says nothing.
    pub(crate) fn section(&self) -> String {
        let mut out = String::new();
        let mut add = |label: &str, text: String| out.push_str(&format!("- {label}: {text}\n"));
        let ticks = |v: &[String]| {
            v.iter()
                .map(|x| format!("`{x}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(g) = &self.gate {
            add(
                "Gate",
                format!(
                    "`{g}`. Run it with the `gate` tool before you call the work done (the server runs it through its \
                     heavy queue and records the exit code on your task's review; a gate that takes longer than a tool call \
                     may wait answers a run_id, and you poll it with `gate_status` until it finishes), and report its exit code"
                ),
            );
        }
        if let Some(c) = &self.checks_changed {
            add("Checks for what you changed", format!("`{c}`"));
        }
        if !self.done.is_empty() {
            add("Done means", self.done.join("; "));
        }
        if !self.services.is_empty() {
            add(
                "Services the work needs (names in atlas.yaml; you may start only these, with atlas_start_service, \
                 on ports of your task's own)",
                ticks(&self.services),
            );
        }
        if !self.toolchain.is_empty() {
            add(
                "Tools hostd found before this task started",
                ticks(&self.toolchain),
            );
        }
        if !self.branch_prefix.is_empty() {
            add(
                "Branches you push start with",
                self.branch_prefix.join(" or "),
            );
        }
        if let Some(c) = &self.changelog {
            add("Changes are written down in", format!("`{c}`"));
        }
        if let Some(l) = &self.language {
            add("Language of product text", format!("`{l}`"));
        }
        if !self.rules.is_empty() {
            add(
                "Rules this repository adds",
                format!(
                    "{} (ids: {}); a call one of them forbids is refused with its reason",
                    self.rules.len(),
                    self.rules
                        .iter()
                        .map(|r| r.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        if out.is_empty() {
            return out;
        }
        format!(
            "Project profile, from {PATH} of this repository. It describes how the repository works; it cannot \
             widen what you may do, and a rule it adds can only restrict you:\n{out}"
        )
    }
}
