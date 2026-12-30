//! The `origin` of a checkout, read from its git config, and the form of it that may be shown or sent: never the URL
//! itself, which can carry a token.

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

/// `git@github.com:org/Repo.git`, `https://github.com/org/repo/` → `github.com/org/repo`.
pub fn normalize_remote(url: &str) -> String {
    let u = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let u = u.split_once("://").map_or(u, |(_, rest)| rest);
    let u = u.rsplit_once('@').map_or(u, |(_, rest)| rest);
    u.replacen(':', "/", 1).to_lowercase()
}

/// The `host/owner/repo` of a network remote, with no user, token or query; `None` for a path on disk, which says
/// nothing about where the code lives.
pub fn public_origin(url: &str) -> Option<String> {
    let url = url.trim();
    let url = url.split(['?', '#']).next()?;
    let network = match url.split_once("://") {
        Some((scheme, _)) => scheme != "file",
        // `user@host:owner/repo`: a colon before the first slash, and not a Windows drive.
        None => url
            .split('/')
            .next()
            .is_some_and(|h| h.split_once(':').is_some_and(|(h, _)| h.len() > 1)),
    };
    if !network {
        return None;
    }
    let n = normalize_remote(url);
    (n.split('/').count() >= 3 && !n.contains('@')).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::public_origin;

    #[test]
    fn what_is_shown_of_a_remote_never_carries_its_token() {
        for url in [
            "git@github.com:Org/Repo.git",
            "https://github.com/org/repo/",
            "https://x-access-token:ghp_SECRET@GitHub.com/org/repo.git",
            "https://ghp_SECRET@github.com/org/repo?token=ghp_SECRET",
            "ssh://git@github.com/org/repo",
        ] {
            assert_eq!(
                public_origin(url).as_deref(),
                Some("github.com/org/repo"),
                "{url}"
            );
        }
        for url in [
            "/srv/git/repo.git",
            "file:///srv/a/b/repo",
            "../repo",
            r"C:\code\repo",
        ] {
            assert_eq!(public_origin(url), None, "{url}");
        }
    }
}
