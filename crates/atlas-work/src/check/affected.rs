//! `atlas work affected` and the MCP tool `atlas_affected`: one answer.

use std::path::{Component, Path, PathBuf};

use atlas_core::affected::{self, ActionInputs};
use serde_json::{Value, json};

/// A path a caller passed, as a project-relative `/` path: an absolute path inside `root` is made relative, one that
/// leaves the project is an error.
fn relative(root: &Path, f: &str) -> Result<String, String> {
    let p = Path::new(f);
    let outside = || format!("'{f}' is outside the project ({})", root.display());
    let rel: PathBuf = if p.is_absolute() {
        p.strip_prefix(root).map_err(|_| outside())?.to_path_buf()
    } else {
        p.to_path_buf()
    };
    if rel.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(outside());
    }
    Ok(rel
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/"))
}

/// What the change in the project at `root` affects. `files`: the change, else git's against `base`.
pub fn affected(
    root: &Path,
    files: Option<Vec<String>>,
    base: Option<&str>,
) -> Result<Value, String> {
    let (files, files_from) = match files {
        Some(f) => (
            f.iter()
                .map(|f| relative(root, f))
                .collect::<Result<Vec<_>, _>>()?,
            "args",
        ),
        None => (affected::changed_files(root, base)?, "git"),
    };
    // Machine output: English.
    let (cfg, _) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| format!("{e:#}"))?;
    let actions: Vec<ActionInputs> = cfg
        .actions
        .iter()
        .filter_map(|a| {
            a.cache.as_ref().map(|c| ActionInputs {
                label: a.label.clone(),
                inputs: c.inputs.clone(),
            })
        })
        .collect();
    let declared = cfg.affected.as_ref().map(|a| a.declared());
    let (source, impact) = affected::resolve(declared.as_ref(), &actions, root, &files)?;
    Ok(json!({
        "source": source,
        "base": base,
        "files_from": files_from,
        "files": files,
        "tasks": impact.tasks,
        "tests": impact.tests,
        "routes": impact.routes,
        "builds": impact.builds,
    }))
}
