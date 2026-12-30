//! The folder of a repository's shared clone, `<hostd dir>/projects/<name>/`.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use super::git_run;

/// Where the shared clone of `url` lives. Every spelling of one repository over one transport and login is one folder,
/// named by a hash of its key. A clone made under the older name (the URL in base64, cut at 64 characters, so two
/// long URLs could share it) is used where it is when its `origin` is this repository; none is moved or removed.
pub(super) async fn shared_clone(base_dir: &Path, url: &str) -> PathBuf {
    let projects = base_dir.join("projects");
    let hash = hex::encode(Sha256::digest(clone_identity(url).as_bytes()));
    let new = projects.join(format!("r-{}", &hash[..32]));
    let old = projects.join(git_slug(url));
    // tree-access: hostd-owned (the crew store's shared clones), never a crewmate's tree
    if new.exists() || !old.exists() {
        return new;
    }
    match git_run(&["config", "--get", "remote.origin.url"], Some(&old)).await {
        Ok(origin) if clone_identity(&origin) != clone_identity(url) => new,
        _ => old,
    }
}

/// What two URLs must share to share a clone: the repository, and how git signs in to reach it.
fn clone_identity(url: &str) -> String {
    let Some(key) = atlas_core::repo::key(url) else {
        return url.to_string();
    };
    let (transport, rest) = url
        .trim()
        .split_once("://")
        .map_or(("ssh", url.trim()), |(s, r)| (s, r));
    let login = rest
        .split('/')
        .next()
        .and_then(|a| a.rsplit_once('@'))
        .map_or("", |(user, _)| user);
    format!("{} {login} {key}", transport.to_ascii_lowercase())
}

fn git_slug(url: &str) -> String {
    let encoded = URL_SAFE_NO_PAD.encode(url.as_bytes());
    if encoded.len() > 64 {
        encoded[..64].to_string()
    } else {
        encoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_slug_stable() {
        let url = "https://github.com/codeatlasdev/atlas";
        let slug = git_slug(url);
        assert!(!slug.is_empty());
        assert!(slug.len() <= 64);
        // Deterministic
        assert_eq!(slug, git_slug(url));
    }

    #[test]
    fn git_slug_truncates_at_64() {
        let long_url = "https://github.com/".to_string() + &"x".repeat(200);
        assert!(git_slug(&long_url).len() <= 64);
    }

    /// A clone made under the older folder name is used where it is; one that only shares its cut-off name is not.
    #[tokio::test]
    async fn an_older_clone_is_found_again_and_a_name_collision_is_not_taken_for_it() {
        let base = tempfile::tempdir().unwrap();
        let prefix = "https://gitlab.com/a-group-with-a-long-name/a-repository-with-a-long-name";
        let (mine, other) = (format!("{prefix}-one.git"), format!("{prefix}-two.git"));
        assert_eq!(git_slug(&mine), git_slug(&other), "the old names collide");

        let fresh = shared_clone(base.path(), &mine).await;
        assert_ne!(fresh, shared_clone(base.path(), &other).await);
        // Spellings of one repository over one transport share a folder; another transport signs in differently.
        assert_eq!(
            fresh,
            shared_clone(base.path(), &format!("{prefix}-one/")).await
        );
        let ssh = mine.replace("https://gitlab.com/", "git@gitlab.com:");
        assert_ne!(fresh, shared_clone(base.path(), &ssh).await);

        let old = base.path().join("projects").join(git_slug(&mine));
        std::fs::create_dir_all(&old).unwrap();
        for args in [&["init", "-q"][..], &["remote", "add", "origin", &mine][..]] {
            git_run(args, Some(&old)).await.unwrap();
        }
        assert_eq!(shared_clone(base.path(), &mine).await, old);
        assert_ne!(shared_clone(base.path(), &other).await, old);
    }
}
