//! Names, folders and port offsets for new worktrees.

use std::path::{Path, PathBuf};

use super::registry::{self, Entry};

const SEA_NAMES: [&str; 48] = [
    "anchovy",
    "barracuda",
    "beluga",
    "blenny",
    "clownfish",
    "cod",
    "coral",
    "cuttlefish",
    "dolphin",
    "dugong",
    "eel",
    "flounder",
    "goby",
    "grouper",
    "haddock",
    "halibut",
    "herring",
    "jellyfish",
    "krill",
    "lamprey",
    "limpet",
    "lobster",
    "mackerel",
    "manatee",
    "marlin",
    "minnow",
    "narwhal",
    "nautilus",
    "octopus",
    "orca",
    "oyster",
    "pufferfish",
    "remora",
    "salmon",
    "sardine",
    "scallop",
    "seahorse",
    "shrimp",
    "snapper",
    "squid",
    "starfish",
    "stingray",
    "sturgeon",
    "swordfish",
    "tuna",
    "turbot",
    "urchin",
    "walrus",
];

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    let out = out
        .chars()
        .take(40)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string();
    if windows_reserved(&out) {
        format!("wt-{out}")
    } else {
        out
    }
}

/// A name Windows keeps for a device, whatever its extension.
fn windows_reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || matches!(
            stem.as_bytes(),
            [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
        )
}

/// The least free space a new checkout may start with.
pub const MIN_FREE: u64 = 1 << 30;

/// Refuses a volume without room for a checkout; `free` is unknown (`None`) on a filesystem that does not say.
pub fn room(dir: &Path, free: Option<u64>) -> Result<(), String> {
    match free {
        Some(f) if f < MIN_FREE => Err(format!(
            "{} MB free on the volume of {}: a checkout needs {} MB; free some first",
            f >> 20,
            dir.display(),
            MIN_FREE >> 20
        )),
        _ => Ok(()),
    }
}

/// Tells apart two repositories with the same folder name; `git_dir` is the real path of the repository's `.git`.
fn repository_id(git_dir: &Path) -> String {
    registry::id_for(git_dir)[..8].to_string()
}

fn real(path: PathBuf) -> PathBuf {
    atlas_core::paths::canonical(&path).unwrap_or(path)
}

/// The `.git` of the repository the linked worktree at `dir` belongs to.
fn repository_of(dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dir.join(".git")).ok()?;
    let git_dir = dir.join(text.strip_prefix("gitdir:")?.trim());
    Some(real(git_dir.parent()?.parent()?.to_path_buf()))
}

/// `<workspace>/<repo>`, the folder for the worktrees of the checkout `root`, or `<repo>-<id>` when that one holds
/// the worktrees of another repository of the same name. `scripts/lib/worktrees.ts` is the same rule; both read
/// `testdata/worktree-home.json`.
pub fn repo_folder(workspace: &Path, root: &Path) -> PathBuf {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = workspace.join(&name);
    let ours = real(root.join(".git"));
    let held: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map(|d| {
            d.flatten()
                .filter_map(|e| repository_of(&e.path()))
                .collect()
        })
        .unwrap_or_default();
    if held.is_empty() || held.contains(&ours) {
        folder
    } else {
        workspace.join(format!("{name}-{}", repository_id(&ours)))
    }
}

pub fn random_sea_name() -> String {
    let n = atlas_core::sys::random_hex(2)
        .ok()
        .and_then(|h| usize::from_str_radix(&h, 16).ok())
        .unwrap_or(0);
    SEA_NAMES[n % SEA_NAMES.len()].to_string()
}

/// Smallest free multiple of 100 among the repo's worktrees.
pub fn free_offset(entries: &[Entry], repo: &str) -> u16 {
    (1..100)
        .map(|k| k * 100)
        .find(|o| {
            !entries
                .iter()
                .any(|e| e.parent.as_deref() == Some(repo) && e.port_offset == *o)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases `scripts/wt.test.ts` reads too: the two resolvers name the same folders.
    #[test]
    fn folder_ids_and_windows_names_match_the_scripts() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../../testdata/worktree-home.json")).unwrap();
        for case in v["repositoryIds"].as_array().unwrap() {
            let git_dir = case["gitDir"].as_str().unwrap();
            assert_eq!(repository_id(Path::new(git_dir)), case["id"], "{git_dir}");
        }
        for name in v["windowsReserved"]["reserved"].as_array().unwrap() {
            assert!(windows_reserved(name.as_str().unwrap()), "{name}");
        }
        for name in v["windowsReserved"]["usable"].as_array().unwrap() {
            assert!(!windows_reserved(name.as_str().unwrap()), "{name}");
        }
        assert_eq!(slug("CON"), "wt-con");
    }

    #[test]
    fn a_volume_without_room_is_refused() {
        let why = room(Path::new("/w/x"), Some(100 << 20)).unwrap_err();
        assert!(why.contains("100 MB free"), "{why}");
        assert!(room(Path::new("/w/x"), Some(MIN_FREE)).is_ok());
        assert!(room(Path::new("/w/x"), None).is_ok());
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Fix: Login bug!!"), "fix-login-bug");
        assert_eq!(slug("  --  "), "");
        assert_eq!(slug(&"a".repeat(60)).len(), 40);
    }

    #[test]
    fn offsets_skip_used_slots_per_repo() {
        let e = |parent: &str, o| Entry {
            id: String::new(),
            root: String::new(),
            pinned: false,
            added: String::new(),
            parent: Some(parent.into()),
            port_offset: o,
            branch: None,
            host: None,
            identity: None,
            project: false,
            order: None,
        };
        assert_eq!(free_offset(&[], "r"), 100);
        assert_eq!(
            free_offset(&[e("r", 100), e("r", 300), e("x", 200)], "r"),
            200
        );
    }
}
