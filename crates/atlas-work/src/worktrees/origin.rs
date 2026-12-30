//! The `origin` of a checkout, read from its git config. The URL can carry a token: what is shown or sent is its key or
//! `atlas_core::repo::without_credentials` of it.

use std::path::{Path, PathBuf};

/// The git dir of `root` (a linked worktree's `.git` is a file that points at it).
pub fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let rel = text.trim().strip_prefix("gitdir:")?.trim();
    let p = Path::new(rel);
    Some(if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    })
}

/// `url` of `[remote "origin"]` from the git config (worktrees share the main repo's config).
pub fn git_remote(root: &Path) -> Option<String> {
    let gd = git_dir(root)?;
    let common = std::fs::read_to_string(gd.join("commondir"))
        .ok()
        .map(|c| gd.join(c.trim()))
        .unwrap_or(gd);
    let text = std::fs::read_to_string(common.join("config")).ok()?;
    let mut in_origin = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_origin = l.replace(' ', "") == r#"[remote"origin"]"#;
        } else if in_origin && let Some(v) = l.strip_prefix("url") {
            let v = v.trim_start().strip_prefix('=')?.trim();
            return (!v.is_empty()).then(|| v.to_string());
        }
    }
    None
}
