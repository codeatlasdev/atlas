//! Who holds a git worktree lock (`git worktree lock --reason`), as one rule for everything in Atlas that
//! creates or removes a worktree.
//!
//! A lock reason starts with `owner=<owner>`, optionally followed by a space and free text. `<owner>` is
//! `session:<id>` (an agent session) or `app:atlas` (Atlas itself: the desktop and hostd create their
//! worktrees with `--lock --reason "owner=app:atlas <name>"`). A reason without a known owner (a person's
//! lock) belongs to nobody Atlas knows. Atlas unlocks only its own locks; any other holder is refused with
//! [`locked`]. The TypeScript side of the same grammar is `lockOwner` in `scripts/lib/agent-guard/locks.ts`;
//! both are tested against `testdata/worktree-lock-reasons.json`.

use std::path::Path;

use serde_json::json;

use crate::progress::Coded;

/// The owner of every worktree Atlas creates.
pub const APP_OWNER: &str = "app:atlas";

/// The stable code of a removal refused because another owner holds the lock.
pub const LOCKED: &str = "worktree.locked";

/// The lock reason of a worktree Atlas creates: `owner=app:atlas <name>`.
pub fn reason_for_app(name: &str) -> String {
    match name.trim() {
        "" => format!("owner={APP_OWNER}"),
        n => format!("owner={APP_OWNER} {}", n.replace(['\n', '\r'], " ")),
    }
}

/// The owner a reason names (`session:<id>` or `app:atlas`), or `None` for a reason with no known owner.
pub fn owner_of(reason: &str) -> Option<&str> {
    let token = reason
        .strip_prefix("owner=")?
        .split(char::is_whitespace)
        .next()?;
    let known = token == APP_OWNER
        || token
            .strip_prefix("session:")
            .is_some_and(|id| !id.is_empty());
    known.then_some(token)
}

/// Who holds a worktree's lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lock {
    Free,
    /// Atlas's own lock (carries the reason, to put it back if the removal fails).
    App(String),
    /// Anyone else's, with the reason as git stores it (empty when the lock has none).
    Other(String),
}

impl Lock {
    pub fn of(reason: Option<&str>) -> Lock {
        match reason {
            None => Lock::Free,
            Some(r) if owner_of(r) == Some(APP_OWNER) => Lock::App(r.to_string()),
            Some(r) => Lock::Other(r.to_string()),
        }
    }
}

/// The lock reason of the worktree at `path` in `git worktree list --porcelain` output: `None` when it is not
/// locked, `Some("")` when it is locked without a reason. A worktree the output does not list is not locked.
pub fn reason_in(porcelain: &str, path: &str) -> Option<String> {
    let want = norm(path);
    let mut here = false;
    for line in porcelain.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            here = norm(p) == want;
        } else if here && line == "locked" {
            return Some(String::new());
        } else if here && let Some(r) = line.strip_prefix("locked ") {
            return Some(unquote(r));
        }
    }
    None
}

/// One spelling of a folder: git's and the caller's differ by slashes, by a Windows 8.3 short name or `\\?\` prefix, by a
/// symlinked temp dir. The worktree itself may be gone, so the nearest folder that exists is resolved and the rest appended.
pub fn norm(p: &str) -> String {
    let path = Path::new(p);
    let resolved = path
        .ancestors()
        .find_map(|a| {
            Some(
                crate::paths::canonical(a)
                    .ok()?
                    .join(path.strip_prefix(a).ok()?),
            )
        })
        .unwrap_or_else(|| path.to_path_buf());
    let p = resolved.to_string_lossy().replace('\\', "/");
    p.trim_end_matches('/').to_string()
}

/// git quotes a reason with special characters like a C string (`"two\nlines"`).
fn unquote(r: &str) -> String {
    let Some(inner) = r.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return r.to_string();
    };
    let mut out = String::new();
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// The refusal of removing `path`, locked by somebody Atlas does not act for. `args`: `path`, `reason` (as the lock
/// has it, possibly empty) and `owner` (`session:<id>`; absent when the reason names none).
pub fn locked(path: &str, reason: &str) -> Coded {
    let owner = owner_of(reason);
    let held = match (owner, reason) {
        (Some(o), _) => format!("held by {o} ({reason})"),
        (None, "") => "locked, with no reason".to_string(),
        (None, r) => format!("locked: {r}"),
    };
    let mut args = json!({"path": path, "reason": reason});
    if let Some(o) = owner {
        args["owner"] = json!(o);
    }
    Coded::new(
        LOCKED,
        args,
        format!(
            "{path} is {held}. Whoever holds the lock lets it go (git worktree unlock); Atlas never removes a worktree it did not lock."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Vec<(String, Option<String>)> {
        let raw = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../testdata/worktree-lock-reasons.json"),
        )
        .unwrap();
        serde_json::from_str::<Vec<serde_json::Value>>(&raw)
            .unwrap()
            .into_iter()
            .map(|e| {
                (
                    e["reason"].as_str().unwrap().to_string(),
                    e["owner"].as_str().map(str::to_string),
                )
            })
            .collect()
    }

    #[test]
    fn the_owner_of_every_reason_of_the_shared_table() {
        let t = table();
        assert!(t.len() >= 9, "the table is the contract with the TS guard");
        for (reason, owner) in t {
            assert_eq!(owner_of(&reason).map(str::to_string), owner, "{reason:?}");
        }
    }

    #[test]
    fn atlas_reasons_name_atlas_and_the_tree() {
        assert_eq!(reason_for_app("feat-x"), "owner=app:atlas feat-x");
        assert_eq!(reason_for_app("  "), "owner=app:atlas");
        assert_eq!(owner_of(&reason_for_app("a\nb")), Some(APP_OWNER));
        assert!(!reason_for_app("a\nb").contains('\n'));
    }

    #[test]
    fn only_atlas_locks_may_be_released_by_atlas() {
        assert_eq!(Lock::of(None), Lock::Free);
        assert_eq!(
            Lock::of(Some("owner=app:atlas x")),
            Lock::App("owner=app:atlas x".into())
        );
        for other in ["owner=session:abc", "", "a person's lock", "owner=robot:x"] {
            assert_eq!(
                Lock::of(Some(other)),
                Lock::Other(other.into()),
                "{other:?}"
            );
        }
    }

    #[test]
    fn the_reason_of_one_worktree_in_porcelain_output() {
        let out = "worktree /r\nHEAD aaa\nbranch refs/heads/main\n\n\
                   worktree /w/a\nHEAD bbb\nbranch refs/heads/a\nlocked owner=app:atlas a\n\n\
                   worktree /w/b\nHEAD ccc\ndetached\nlocked\n\n\
                   worktree /w/c\nHEAD ddd\ndetached\nlocked \"two\\nlines\"\n\n\
                   worktree /w/d\nHEAD eee\ndetached\n";
        assert_eq!(reason_in(out, "/w/a").as_deref(), Some("owner=app:atlas a"));
        assert_eq!(reason_in(out, "/w/b/").as_deref(), Some(""));
        assert_eq!(reason_in(out, "/w/c").as_deref(), Some("two\nlines"));
        assert_eq!(reason_in(out, "/w/d"), None);
        assert_eq!(reason_in(out, "/r"), None);
        assert_eq!(reason_in(out, "/w/gone"), None);
        assert_eq!(
            reason_in("worktree C:/w/a\nlocked x\n", "C:\\w\\a").as_deref(),
            Some("x")
        );
    }

    // git prints its own spelling of a folder: on Windows the long name (`RUNNER~1` in the caller's) and no `\\?\` (which
    // hostd's registry has), on macOS `/private/var` for `/var`. A gone worktree is still the one git lists.
    #[cfg(unix)]
    #[test]
    fn a_gone_worktree_is_matched_through_another_spelling_of_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let out = format!(
            "worktree {}/gone\nlocked owner=app:atlas gone\n",
            real.display()
        );
        assert_eq!(
            reason_in(&out, &link.join("gone").to_string_lossy()).as_deref(),
            Some("owner=app:atlas gone")
        );
        assert_eq!(reason_in(&out, &link.join("other").to_string_lossy()), None);
    }

    #[test]
    fn the_refusal_names_the_holder_and_the_reason() {
        let c = locked("/w/a", "owner=session:abc guard");
        assert_eq!(c.code, "worktree.locked");
        assert_eq!(c.args["owner"], "session:abc");
        assert_eq!(c.args["reason"], "owner=session:abc guard");
        assert!(c.message.contains("session:abc") && c.message.contains("/w/a"));
        let human = locked("/w/a", "mine, do not touch");
        assert!(human.args.get("owner").is_none());
        assert!(human.message.contains("mine, do not touch"));
        assert!(locked("/w/a", "").message.contains("no reason"));
    }
}
