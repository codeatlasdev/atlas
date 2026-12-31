//! The JSON and key files hostd reads when it starts. One that is truncated or full of garbage is moved aside with
//! its date and the last good copy takes its place, before anything reads it. Every writer of these replaces the file
//! whole (`atlas_core::fs::write_atomic`); this is for what a disk, a person or another program did.
//!
//! The good copy is `<file>.good`, taken at each start and every few minutes while hostd runs.

use std::path::{Path, PathBuf};

use atlas_core::fs::{Mode, write_atomic};
use serde::{Deserialize, Serialize};

/// A file that could not be read, as `atlas hostd --check --json` says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Damaged {
    /// Where hostd reads it.
    pub file: PathBuf,
    /// Where the unreadable bytes were kept.
    pub kept_as: PathBuf,
    /// Unix milliseconds.
    pub at_ms: u64,
    /// A file is at `file` again (the last good copy).
    pub restored: bool,
}

#[derive(Clone, Copy)]
enum Shape {
    Json,
    /// The token: printable, one word.
    Token,
    /// The phone's identity: 32 bytes. Copied aside and never removed: a missing one is a new identity.
    Key,
    /// Its owner sets it aside or refuses to write over it (`paths::read_json_or_aside`, the crew's members): only
    /// what it kept is reported.
    Theirs,
}

/// Files whose readers answer for them.
const THEIRS: [&str; 7] = [
    "members.json",
    "project-members.json",
    "secrets.json",
    "vault.json",
    "secret-meta.json",
    "telegram.json",
    "tokens.json",
];

/// A bigger file is not state: it is left alone.
const MOST: u64 = 64 << 20;
/// No second copy: an old list of who may get in would let them in again.
const NO_COPY: [&str; 2] = ["invites.json", "project-invites.json"];

/// Check every state file under `dir` (and the desktop's list of crew servers under `registry`), and say which
/// were ever unreadable and are still kept.
pub fn sweep(dir: &Path, registry: &Path, now_ms: u64) -> Vec<Damaged> {
    let mut found = Vec::new();
    for (folder, files) in places(dir, registry) {
        for (name, shape) in files {
            check(&folder.join(name), shape, Some(now_ms));
        }
        found.extend(kept(&folder));
    }
    found.sort_by(|a, b| (a.at_ms, &a.file).cmp(&(b.at_ms, &b.file)));
    found
}

/// Refresh the good copies, while hostd runs: nothing is moved, since someone may be writing.
pub fn copy_good(dir: &Path, registry: &Path) {
    for (folder, files) in places(dir, registry) {
        for (name, shape) in files {
            check(&folder.join(name), shape, None);
        }
    }
}

type Files = Vec<(String, Shape)>;

fn json_in(folder: PathBuf) -> (PathBuf, Files) {
    let files = entries(&folder, false)
        .filter(|n| n.ends_with(".json"))
        .map(|n| (n, Shape::Json))
        .collect();
    (folder, files)
}

fn named(folder: PathBuf, files: &[(&str, Shape)]) -> (PathBuf, Files) {
    (
        folder,
        files.iter().map(|(n, s)| ((*n).to_string(), *s)).collect(),
    )
}

/// The names of the folders, or of the plain files, directly in `folder`. A link is neither.
fn entries(folder: &Path, folders: bool) -> impl Iterator<Item = String> + use<> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(move |e| {
            e.file_type()
                .is_ok_and(|t| if folders { t.is_dir() } else { t.is_file() })
        })
        .filter_map(|e| e.file_name().into_string().ok())
}

fn places(dir: &Path, registry: &Path) -> Vec<(PathBuf, Files)> {
    use Shape::{Json, Key, Token};
    let mut at = vec![
        named(
            dir.to_path_buf(),
            &[
                ("hostd.token", Token),
                ("crew.json", Json),
                ("resources.json", Json),
                ("plan-usage.json", Json),
                ("telegram.json", Shape::Theirs),
            ],
        ),
        named(
            dir.join("mobile"),
            &[("key", Key), ("devices.json", Json), ("invites.json", Json)],
        ),
        json_in(dir.join("members")),
        json_in(dir.join("push")),
        json_in(dir.join("engine-accounts")),
        json_in(dir.join("hostd")),
        json_in(dir.join("hostd").join("scrollback")),
        json_in(dir.join("crew").join("policy")),
        json_in(dir.join("crew").join("policy").join("teams")),
        json_in(dir.join("groups")),
        named(registry.join("desktop"), &[("crew-servers.json", Json)]),
    ];
    let groups = dir.join("groups");
    at.extend(entries(&groups, true).map(|g| json_in(groups.join(g).join("teams"))));
    let crew = dir.join("crew");
    at.extend(
        entries(&crew, true)
            .filter(|n| n != "policy")
            .map(|id| json_in(crew.join(id))),
    );
    let chat = dir.join("chat");
    at.extend(entries(&chat, true).map(|id| named(chat.join(id), &[("record.json", Json)])));
    at
}

fn suffixed(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

fn reads(bytes: &[u8], shape: Shape) -> bool {
    match shape {
        Shape::Json => serde_json::from_slice::<serde::de::IgnoredAny>(bytes).is_ok(),
        Shape::Token => {
            let t = bytes.trim_ascii();
            !t.is_empty() && t.iter().all(u8::is_ascii_graphic)
        }
        Shape::Key => bytes.len() == 32,
        Shape::Theirs => true,
    }
}

/// `mend`: the time to date a damaged file with; `None` only copies.
fn check(file: &Path, shape: Shape, mend: Option<u64>) {
    let is = |names: &[&str]| {
        file.file_name()
            .is_some_and(|n| names.iter().any(|s| n == *s))
    };
    if matches!(shape, Shape::Theirs) || is(&THEIRS) {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(file) else {
        return;
    };
    if !meta.is_file() || meta.len() > MOST {
        return;
    }
    // Unreadable by permission or I/O is not damage: the loader says so itself.
    let Ok(bytes) = std::fs::read(file) else {
        return;
    };
    let good = suffixed(file, ".good");
    let no_copy = is(&NO_COPY)
        || matches!(shape, Shape::Token)
        // A terminal's description is deleted with it and read without it: a copy would only pile up.
        || file
            .parent()
            .is_some_and(|d| d.ends_with("hostd/scrollback"));
    if reads(&bytes, shape) {
        let stale = std::fs::metadata(&good)
            .and_then(|g| g.modified())
            .ok()
            .zip(meta.modified().ok())
            .is_none_or(|(copy, now)| copy < now);
        if !no_copy && stale {
            let _ = write_atomic(&good, &bytes, Mode::OwnerOnly);
        }
        return;
    }
    let Some(now_ms) = mend else { return };
    let copy = std::fs::read(&good).ok().filter(|g| reads(g, shape));
    let aside = suffixed(file, &format!(".corrupt-{now_ms}"));
    let moved = match shape {
        // Once: a key that stays broken is not copied again at every start.
        Shape::Key if copy.is_none() => {
            let known = kept(file.parent().unwrap_or(file))
                .any(|d| std::fs::read(d.kept_as).is_ok_and(|b| b == bytes));
            known || write_atomic(&aside, &bytes, Mode::OwnerOnly).is_ok()
        }
        _ => std::fs::rename(file, &aside).is_ok(),
    };
    let restored = moved
        && copy
            .as_ref()
            .is_some_and(|c| write_atomic(file, c, Mode::OwnerOnly).is_ok());
    // i18n-ignore: log
    eprintln!(
        "atlas hostd: {} is unreadable; kept as {}{}",
        file.display(),
        aside.display(),
        if restored {
            ", the last good copy is used"
        } else {
            ""
        }
    );
}

/// The unreadable files `folder` still keeps.
fn kept(folder: &Path) -> impl Iterator<Item = Damaged> {
    let names: Vec<String> = entries(folder, false).collect();
    let folder = folder.to_path_buf();
    names.into_iter().filter_map(move |name| {
        let (file, stamp) = name.rsplit_once(".corrupt-")?;
        let at_ms = stamp.parse().ok()?;
        let file = folder.join(file);
        Some(Damaged {
            restored: file.exists(),
            kept_as: folder.join(&name),
            file,
            at_ms,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(p: &Path, data: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    const FILES: [&str; 8] = [
        "crew.json",
        "mobile/devices.json",
        "crew/policy/crew.json",
        "engine-accounts/index.json",
        "crew/c1/crewmate.json",
        "crew/c1/session.json",
        "groups/g1.json",
        "hostd/other.json",
    ];

    #[test]
    fn a_truncated_or_garbage_file_is_kept_aside_and_the_last_good_one_comes_back() {
        let d = tempfile::tempdir().unwrap();
        let good = br#"{"id":"c1","n":[1,2,3]}"#;
        for f in FILES {
            put(&d.path().join(f), good);
        }
        assert_eq!(sweep(d.path(), d.path(), 1), []);
        for (n, f) in FILES.iter().enumerate() {
            let bad: &[u8] = if n % 2 == 0 {
                &good[..9]
            } else {
                b"\0\0garbage"
            };
            put(&d.path().join(f), bad);
        }
        let damaged = sweep(d.path(), d.path(), 2);
        assert_eq!(damaged.len(), FILES.len(), "{damaged:?}");
        for f in FILES {
            assert_eq!(std::fs::read(d.path().join(f)).unwrap(), good, "{f}");
        }
        assert!(
            damaged
                .iter()
                .all(|x| x.restored && x.at_ms == 2 && x.kept_as.exists())
        );
    }

    #[test]
    fn with_no_good_copy_the_path_is_left_free_and_a_broken_key_is_never_replaced_by_nothing() {
        let d = tempfile::tempdir().unwrap();
        put(&d.path().join("crew.json"), b"{");
        put(&d.path().join("mobile/key"), b"short");
        put(&d.path().join("hostd.token"), b"\x01\x02");
        let damaged = sweep(d.path(), d.path(), 5);
        assert_eq!(damaged.len(), 3, "{damaged:?}");
        assert!(!d.path().join("crew.json").exists());
        assert!(!d.path().join("hostd.token").exists(), "a new one is made");
        assert_eq!(
            std::fs::read(d.path().join("mobile/key")).unwrap(),
            b"short"
        );
        assert_eq!(sweep(d.path(), d.path(), 6).len(), 3, "not copied again");
    }

    #[test]
    fn a_secret_gets_no_second_copy() {
        let d = tempfile::tempdir().unwrap();
        put(&d.path().join("crew/c1/secrets.json"), b"{\"a\":\"b\"}");
        sweep(d.path(), d.path(), 1);
        assert!(!d.path().join("crew/c1/secrets.json.good").exists());
    }
}
