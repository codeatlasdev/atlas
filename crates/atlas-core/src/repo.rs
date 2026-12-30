//! The one name of a repository: `host/owner/repo`, the same for every spelling of it. Everything that asks "is this
//! the same project?" (the app's list, crew servers' policy, knowledge, groups and clones) compares these strings.

use std::path::Path;

/// The key of the repository a git remote `url` names: `github.com/codeatlasdev/ac`. `None` for a path on this disk and
/// for anything that does not read as `host/path` for certain.
///
/// No scheme, user, password, token, query, default port, `.git` or trailing slash; https, ssh, `git@host:path` and
/// git:// spellings are one key. The host is lower case; GitHub's names are not case sensitive, so its paths are lower
/// case too, and every other host keeps the case of the path. Non-ASCII in a path is percent-encoded (look-alike
/// letters never fold into each other) and a non-ASCII host has no key.
pub fn key(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let url = url.split(['?', '#']).next()?;
    let (host, port, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let default = match scheme.to_ascii_lowercase().as_str() {
                "https" => 443,
                "http" => 80,
                "ssh" | "git+ssh" | "ssh+git" => 22,
                "git" => 9418,
                "ftp" => 21,
                "ftps" => 990,
                _ => return None,
            };
            let (authority, path) = rest.split_once('/')?;
            let at = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            let (host, port) = match at.rsplit_once(':') {
                Some((h, p)) if !p.ends_with(']') => {
                    let port = match p {
                        "" => None,
                        p => Some(p.parse::<u16>().ok()?),
                    };
                    (h, port.filter(|&p| p != default))
                }
                _ => (at, None),
            };
            (host, port, path)
        }
        // `[user@]host:path`: a colon before the first slash. One letter is a Windows drive, `::` a remote helper.
        None => {
            let (head, path) = url.split_once(':')?;
            if head.contains('/') || path.starts_with(':') {
                return None;
            }
            let host = head.rsplit_once('@').map_or(head, |(_, h)| h);
            if host.len() < 2 {
                return None;
            }
            (host, None, path.strip_prefix('/').unwrap_or(path))
        }
    };
    let mut host = host.to_ascii_lowercase();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let v6 = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    let valid = match v6 {
        Some(h) => {
            !h.is_empty()
                && h.chars()
                    .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        }
        None => host.chars().all(plain) && host.starts_with(|c: char| c.is_ascii_alphanumeric()),
    };
    if !valid {
        return None;
    }
    // GitHub's SSH over the HTTPS port is the same server.
    let port = if host == "ssh.github.com" && matches!(port, None | Some(443)) {
        host = "github.com".into();
        None
    } else {
        port
    };

    let path = path.trim_end_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    let lower = path.to_ascii_lowercase();
    // A segment that could mean another path, or that still carries a user (`tok/en@host/..`), names nothing.
    if ["%2e", "%2f", "%5c", "%00"]
        .iter()
        .any(|e| lower.contains(e))
        || path
            .split('/')
            .any(|s| matches!(s, "" | "." | "..") || s.contains(['@', '\\']))
    {
        return None;
    }
    let github = host == "github.com" && port.is_none();
    let path = if github { &lower } else { path };

    let mut key = host;
    if let Some(p) = port {
        key.push(':');
        key.push_str(&p.to_string());
    }
    key.push('/');
    for b in path.bytes() {
        if b.is_ascii() {
            key.push(char::from(b));
        } else {
            key.push_str(&format!("%{b:02X}"));
        }
    }
    Some(key)
}

/// `url` as it may be shown or handed to the app: no user, password, query or fragment. A path on disk is itself.
/// `None` when what is left could still carry a secret (a password with a `/` in it reads as part of the path), and for
/// `user:password@host:path`: without a scheme git reads `user` as the host and the rest as the path, so there is no
/// part that is certainly the address.
pub fn without_credentials(url: &str) -> Option<String> {
    let url = url.trim();
    let shown = if let Some((scheme, rest)) = url.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return Some(url.to_string());
        }
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        format!("{scheme}://{host}{path}")
    } else {
        // `[user@]host:path`: a colon before the first slash, and not a Windows drive. Anything else is a path.
        let slash = url.find('/').unwrap_or(url.len());
        match url[..slash].find(':') {
            Some(colon) if colon > 1 => {
                if url[..slash].find('@').is_some_and(|at| at > colon) {
                    return None;
                }
                let at = url[..slash].rfind('@').map_or(0, |at| at + 1);
                url[at..].to_string()
            }
            _ => return Some(url.to_string()),
        }
    };
    (!shown.contains('@')).then_some(shown)
}

/// Whether two remote URLs name one repository. Two that name none (paths on disk) are one only when written the same.
pub fn same(a: &str, b: &str) -> bool {
    match (key(a), key(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// The `url` of every remote of the checkout at `root` (a linked worktree reads its main repository's config),
/// `origin` first, the others in the order of the file.
pub fn remote_urls(root: &Path) -> Vec<String> {
    let Some(config) =
        common_dir(root).and_then(|d| std::fs::read_to_string(d.join("config")).ok())
    else {
        return Vec::new();
    };
    let mut urls: Vec<String> = Vec::new();
    let (mut remote, mut origins) = (None, 0);
    for line in config.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            remote = l
                .strip_prefix("[remote \"")
                .and_then(|r| r.split_once('"'))
                .map(|(name, _)| name);
        } else if let Some(name) = remote
            && let Some(v) = l.strip_prefix("url")
            && let Some(v) = v.trim_start().strip_prefix('=')
        {
            let v = v.trim().trim_matches('"');
            if v.is_empty() {
                continue;
            }
            if name == "origin" {
                urls.insert(origins, v.to_string());
                origins += 1;
            } else {
                urls.push(v.to_string());
            }
        }
    }
    urls
}

/// The keys of the repositories the checkout at `root` has as remotes, `origin`'s first, each once.
pub fn keys_of(root: &Path) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for k in remote_urls(root).iter().filter_map(|u| key(u)) {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    keys
}

/// The git dir that holds the config of the checkout at `root`.
fn common_dir(root: &Path) -> Option<std::path::PathBuf> {
    let dot = root.join(".git");
    let git = if dot.is_dir() {
        dot
    } else {
        let text = std::fs::read_to_string(dot).ok()?;
        root.join(text.strip_prefix("gitdir:")?.trim())
    };
    Some(match std::fs::read_to_string(git.join("commondir")) {
        Ok(c) => git.join(c.trim()),
        Err(_) => git,
    })
}

#[cfg(test)]
mod tests {
    use super::{key, keys_of, remote_urls, same, without_credentials};

    #[test]
    fn every_spelling_of_one_repository_is_one_key() {
        for url in [
            "https://github.com/codeatlasdev/ac",
            "https://github.com/codeatlasdev/ac.git",
            "https://github.com/codeatlasdev/ac.git/",
            "https://github.com/CodeAtlasDev/AC/",
            "HTTPS://GitHub.COM/codeatlasdev/ac",
            "http://github.com/codeatlasdev/ac",
            "https://github.com:443/codeatlasdev/ac",
            "https://user@github.com/codeatlasdev/ac",
            "https://x-access-token:ghp_SECRET@github.com/codeatlasdev/ac.git",
            "https://github.com/codeatlasdev/ac?token=ghp_SECRET",
            "git@github.com:codeatlasdev/ac.git",
            "git@github.com:/CodeAtlasDev/AC",
            "github.com:codeatlasdev/ac",
            "ssh://git@github.com/codeatlasdev/ac.git",
            "ssh://git@github.com:22/codeatlasdev/ac",
            "git+ssh://git@github.com/codeatlasdev/ac",
            "ssh://git@ssh.github.com:443/codeatlasdev/ac.git",
            "git://github.com/codeatlasdev/ac.git",
            "git://github.com:9418/codeatlasdev/ac",
            "  git@github.com:codeatlasdev/ac.git\n",
        ] {
            assert_eq!(
                key(url).as_deref(),
                Some("github.com/codeatlasdev/ac"),
                "{url}"
            );
        }
    }

    #[test]
    fn look_alikes_are_other_repositories() {
        let ac = key("https://github.com/codeatlasdev/ac").unwrap();
        for url in [
            "https://gitlab.com/codeatlasdev/ac",
            "https://www.github.com/codeatlasdev/ac",
            "https://github.com.evil.example/codeatlasdev/ac",
            "https://evil.example/github.com/codeatlasdev/ac",
            "https://github.com:8443/codeatlasdev/ac",
            "ssh://git@github.com:2222/codeatlasdev/ac",
            "https://github.com/codeatlas/ac",
            "https://github.com/codeatlasdev/ac2",
            "https://github.com/codeatlasdev/ac/tree",
            "https://github.com/codeatlasdev/ac.wiki",
            "https://github.com/codeatlasdev/%61c",
            // Cyrillic `а`, and the Kelvin sign, which Unicode lower-cases to `k`.
            "https://github.com/code\u{430}tlasdev/ac",
            "https://github.com/codeatlasdev/a\u{441}",
        ] {
            assert_ne!(key(url).as_deref(), Some(ac.as_str()), "{url}");
        }
        assert_ne!(
            key("https://github.com/o/k"),
            key("https://github.com/o/\u{212A}")
        );
        assert_eq!(
            key("https://gitlab.com/G/\u{fc}").as_deref(),
            Some("gitlab.com/G/%C3%BC")
        );
    }

    #[test]
    fn hosts_other_than_github_keep_the_case_of_the_path() {
        assert_eq!(
            key("git@GitLab.example:Group/Sub/Repo.git").as_deref(),
            Some("gitlab.example/Group/Sub/Repo")
        );
        assert_ne!(
            key("https://gitlab.com/o/Repo"),
            key("https://gitlab.com/o/repo")
        );
        assert_eq!(
            key("ssh://git@[::1]:2222/o/r").as_deref(),
            Some("[::1]:2222/o/r")
        );
        assert_eq!(
            key("https://git.example.com/solo.git").as_deref(),
            Some("git.example.com/solo")
        );
    }

    #[test]
    fn what_names_no_repository_has_no_key() {
        for url in [
            "",
            "/Users/m/code/ac",
            "../ac",
            "./ac",
            "file:///srv/git/ac.git",
            r"C:\code\ac",
            "C:/code/ac",
            "hg::https://example.com/o/r",
            "codecommit::us-east-1://repo",
            "https://github.com",
            "https://github.com/",
            "https://github.com//o/r",
            "https://github.com/o/../r",
            "https://github.com/o/%2e%2E/r",
            "https://github.com/o%2Fr",
            "https://github.com/o/r\\x",
            "https://g\u{456}thub.com/o/r",
            "https://git%68ub.com/o/r",
            "git@github.com:o/my repo",
            "git@-oProxyCommand=x:o/r",
            // A secret that would otherwise end up in the path or the host.
            "https://x-access-token:ghp/SECRET@github.com/o/r",
            "https://ghp/SECRET@github.com/o/r",
            "https://u:12/SECRET@github.com/o/r",
            "https://u:SECRET?x@github.com/o/r",
            "x-access-token:ghp_SECRET@github.com:o/r",
        ] {
            assert_eq!(key(url), None, "{url}");
        }
    }

    #[test]
    fn what_is_shown_of_a_remote_never_carries_its_user_or_token() {
        for (url, shown) in [
            (
                "https://x-access-token:ghp_SECRET@github.com/o/r.git",
                Some("https://github.com/o/r.git"),
            ),
            (
                "https://ghp_SECRET@github.com/o/r?token=ghp_SECRET",
                Some("https://github.com/o/r"),
            ),
            (
                "ssh://git@github.com:2222/o/r",
                Some("ssh://github.com:2222/o/r"),
            ),
            ("git@github.com:o/r.git", Some("github.com:o/r.git")),
            // To git this is the host `x-access-token`, not github.com: cutting at the `@` would show a remote that
            // nothing uses, and `key` names no repository here either.
            ("x-access-token:ghp_SECRET@github.com:o/r", None),
            ("https://ghp/SECRET@github.com/o/r", None),
            ("/srv/git/r.git", Some("/srv/git/r.git")),
            (r"C:\code\r", Some(r"C:\code\r")),
        ] {
            assert_eq!(without_credentials(url).as_deref(), shown, "{url}");
        }
    }

    #[test]
    fn two_paths_on_disk_are_one_only_when_written_the_same() {
        assert!(same("git@github.com:o/r.git", "https://github.com/O/R"));
        assert!(same("/srv/r", "/srv/r"));
        assert!(!same("/srv/r", "/srv/R"));
        assert!(!same("/srv/r", "https://github.com/o/r"));
    }

    #[test]
    fn a_checkout_lists_every_remote_with_origin_first_and_so_does_its_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        std::fs::create_dir_all(main.join(".git/worktrees/wt")).unwrap();
        std::fs::write(
            main.join(".git/config"),
            "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://github.com/up/r\n\
             [remote \"origin\"]\n\turl = git@github.com:Me/R.git\n\tfetch = x\n\
             [branch \"main\"]\n\turl = https://github.com/not/aremote\n\
             [remote \"same\"]\n\turl = https://github.com/me/r\n",
        )
        .unwrap();
        std::fs::write(main.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(
            wt.join(".git"),
            format!("gitdir: {}\n", main.join(".git/worktrees/wt").display()),
        )
        .unwrap();
        for root in [&main, &wt] {
            assert_eq!(remote_urls(root)[0], "git@github.com:Me/R.git");
            assert_eq!(keys_of(root), ["github.com/me/r", "github.com/up/r"]);
        }
        assert!(keys_of(dir.path()).is_empty());
    }
}
