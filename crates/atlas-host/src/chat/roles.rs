//! Roles of helpers, kept with the repository: `.atlas/agents/<name>.md`, front matter (`engine`, `model`, `effort`,
//! `mode`, `description`) and then the instructions. A role never gives a helper more than the agent that starts it has.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::driver::{BYPASS, MANUAL};

/// Where a repository keeps its roles.
pub const DIR: &str = ".atlas/agents";

#[derive(Debug, Default, Serialize)]
pub struct Role {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `ask`, `edits` or `bypass`, the words of a crewmate's mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip)]
    pub instructions: String,
}

impl Role {
    /// The permission mode the role asks for, as a chat names it.
    pub(super) fn chat_mode(&self) -> Option<&'static str> {
        match self.mode.as_deref()? {
            "bypass" => Some(BYPASS),
            "edits" => Some("acceptEdits"),
            _ => Some(MANUAL),
        }
    }
}

/// The folder of the roles of the checkout `cwd` is in.
fn dir_of(cwd: &Path) -> PathBuf {
    crate::agents::place::checkout(cwd)
        .unwrap_or_else(|| cwd.to_path_buf())
        .join(DIR)
}

fn parse(name: &str, text: &str) -> Result<Role, String> {
    let mut role = Role {
        name: name.into(),
        ..Role::default()
    };
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Err(format!("{name}.md must begin with a --- line"));
    }
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!("{name}.md: not a `key: value` line: {line}"));
        };
        let value = value.trim().trim_matches(['"', '\'']).to_string();
        let value = (!value.is_empty()).then_some(value);
        match key.trim() {
            "engine" => role.engine = value,
            "model" => role.model = value,
            "effort" => role.effort = value,
            "mode" => role.mode = value,
            "description" => role.description = value,
            other => {
                return Err(format!(
                    "{name}.md: unknown key {other} (engine, model, effort, mode, description)"
                ));
            }
        }
    }
    if !closed {
        return Err(format!(
            "{name}.md: the front matter has no closing --- line"
        ));
    }
    if role
        .mode
        .as_deref()
        .is_some_and(|m| !matches!(m, "ask" | "edits" | "bypass"))
    {
        return Err(format!("{name}.md: mode is ask, edits or bypass"));
    }
    role.instructions = lines.collect::<Vec<_>>().join("\n").trim().to_string();
    Ok(role)
}

/// The role `name` of the checkout `cwd` is in.
pub fn load(cwd: &Path, name: &str) -> Result<Role, String> {
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    let file = dir_of(cwd).join(format!("{name}.md"));
    let text = plain
        .then(|| std::fs::read_to_string(&file).ok())
        .flatten()
        .ok_or_else(|| format!("there is no role {name}: write {}", file.display()))?;
    parse(name, &text)
}

/// Every role of the checkout `cwd` is in, by name; one that cannot be read says why.
pub fn list(cwd: &Path) -> Vec<Result<Role, (String, String)>> {
    let mut names: Vec<String> = std::fs::read_dir(dir_of(cwd))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().into_string().ok()?;
            file.strip_suffix(".md").map(String::from)
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| load(cwd, &name).map_err(|why| (name, why)))
        .collect()
}
