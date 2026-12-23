//! What Atlas installed earlier and no longer ships. A leftover is removed only when every file in
//! it is a version Atlas shipped; anything edited or written by the user is kept and reported.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

use crate::embedded;
use crate::manifest::SkillsManifest;

/// Retired files, relative to a skills directory, with the SHA-256 (LF line endings) of every
/// version ever shipped. Skills retired from now on are also recognised by the hashes the manifest
/// records at install time; this table covers installs older than that.
const RETIRED: &[(&str, &[&str])] = &[
    (
        "atlas-infra/SKILL.md",
        &[
            "48e2866138aa438c37cd34f83cdf414e336591de21c0013dec50fd61ae0cc08f",
            "55a2cebd34f01e6cde844c69394c9a3c66a9d32d555e51a9e8242bc46ccf29c0",
        ],
    ),
    (
        "warp/SKILL.md",
        &[
            "12e7b0ab7b39a0d5e0b2fd9228fc55bfa6939134db920151d40d851062ab784e",
            "70f79c4937d07160d050008d27363de4eb793778f45863b8b0742db95b70de01",
        ],
    ),
    // Flat files of the pre-package layout.
    (
        "atlas-infra.md",
        &["119ce19ac5ceb502cf4edf306cb4ba44d3492df7689e692303b0df3aa95f0b66"],
    ),
    (
        "warp-access.md",
        &["c77c357c02d2715d829f5698e6b2434b08417a5667f1397cb0094910895b60d7"],
    ),
    (
        "atlas-install.md",
        &["a6c38e05a773c144c94c0bf833f0b2c0b67171f836c86bee533cc76a021044bf"],
    ),
];

/// Something on disk that this binary no longer ships.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// Skill (or file) name.
    pub name: String,
    pub path: PathBuf,
    /// Every file is one Atlas shipped: safe to delete. Otherwise it is only reported.
    pub removable: bool,
    /// Every file that goes when removed.
    files: Vec<PathBuf>,
}

/// SHA-256 of `content` with CRLF read as LF, as lowercase hex.
pub fn hash(content: &[u8]) -> String {
    let mut h = Sha256::new();
    let mut rest = content;
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        h.update(&rest[..i]);
        rest = &rest[i + 1..];
    }
    h.update(rest);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_matches(path: &Path, known: &[&str]) -> bool {
    std::fs::read(path).is_ok_and(|c| known.contains(&hash(&c).as_str()))
}

/// A retired single file at `path`: `None` when nothing is there.
pub fn file(path: &Path, known: &[&str]) -> Option<Leftover> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let removable = meta.is_file() && hash_matches(path, known);
    Some(Leftover {
        name: path.file_name()?.to_string_lossy().into_owned(),
        path: path.to_path_buf(),
        removable,
        files: vec![path.to_path_buf()],
    })
}

/// Every retired skill found in the skills directory `dir`, sorted by name. Only names Atlas once
/// installed (the retired table and the manifest) are looked at: other skills are none of its business.
pub fn leftovers(dir: &Path, manifest_path: &Path) -> Result<Vec<Leftover>> {
    let manifest = SkillsManifest::load_from(manifest_path)?;
    let shipped = embedded::all();
    let top = |rel: &str| rel.split('/').next().unwrap_or(rel).to_string();
    let names: BTreeSet<String> = RETIRED
        .iter()
        .map(|(rel, _)| top(rel))
        .chain(manifest.skills.iter().map(|s| s.name.clone()))
        .filter(|n| {
            // A manifest is a file on disk: a name in it never reaches outside `dir`.
            let mut parts = Path::new(n).components();
            matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
        })
        .filter(|n| !shipped.iter().any(|s| &s.name == n))
        .collect();

    let mut out = Vec::new();
    for name in names {
        let path = dir.join(&name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let known = |rel: &str| -> Vec<&str> {
            let key = if meta.is_dir() {
                format!("{name}/{rel}")
            } else {
                name.clone()
            };
            let mut known: Vec<&str> = RETIRED
                .iter()
                .filter(|(r, _)| *r == key)
                .flat_map(|(_, h)| h.iter().copied())
                .collect();
            if let Some(h) = manifest.get(&name).and_then(|m| m.hashes.get(rel)) {
                known.push(h);
            }
            known
        };
        if meta.is_file() {
            out.extend(file(&path, &known("")));
        } else if meta.is_dir() {
            let mut files = Vec::new();
            walk(&path, &mut files)?;
            let ignored = |f: &PathBuf| f.file_name().is_some_and(|n| n == ".DS_Store");
            if files.iter().all(ignored) {
                continue;
            }
            let removable = files.iter().filter(|f| !ignored(f)).all(|f| {
                let rel = f
                    .strip_prefix(&path)
                    .unwrap_or(f)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                std::fs::symlink_metadata(f).is_ok_and(|m| m.is_file())
                    && hash_matches(f, &known(&rel))
            });
            out.push(Leftover {
                name,
                path,
                removable,
                files,
            });
        } else {
            // A symlink is the user's doing.
            out.push(Leftover {
                name,
                path,
                removable: false,
                files: Vec::new(),
            });
        }
    }
    Ok(out)
}

/// Every non-directory under `dir` (symlinks are listed, not followed).
fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| dir.display().to_string())? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            walk(&entry.path(), out)?;
        } else {
            out.push(entry.path());
        }
    }
    Ok(())
}

/// Delete a removable leftover; a kept one is left alone. A directory only goes once empty.
pub fn remove(leftover: &Leftover) -> Result<()> {
    if !leftover.removable {
        return Ok(());
    }
    for f in &leftover.files {
        std::fs::remove_file(f).with_context(|| f.display().to_string())?;
    }
    if leftover.path.is_dir() {
        remove_empty_dirs(&leftover.path)?;
    }
    Ok(())
}

fn remove_empty_dirs(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        if entry.file_type()?.is_dir() {
            remove_empty_dirs(&entry.path())?;
        }
    }
    // Not empty means something appeared since the scan: it stays.
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A skill retired after this version is in no table: the hashes recorded at install are what
    // tells Atlas's copy from an edited one.
    #[test]
    fn a_skill_retired_later_is_recognised_by_the_manifest_hashes() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, manifest) = (tmp.path().join("skills"), tmp.path().join("m.json"));
        for name in ["gone", "edited", "old-manifest"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("SKILL.md"), "v1\r\n").unwrap();
        }
        std::fs::write(dir.join("edited/SKILL.md"), "mine\n").unwrap();
        let entry = |name: &str, hashes: serde_json::Value| {
            serde_json::json!({"name": name, "version": "1", "description": "", "file": "f",
                "installed_at": "2026-01-01T00:00:00Z", "hashes": hashes})
        };
        let v1 = serde_json::json!({"SKILL.md": hash(b"v1\n")});
        let json = serde_json::json!({"skills": [
            entry("gone", v1.clone()),
            entry("edited", v1),
            entry("old-manifest", serde_json::json!({})),
            entry("..", serde_json::json!({})),
        ]});
        std::fs::write(&manifest, json.to_string()).unwrap();

        let found = leftovers(&dir, &manifest).unwrap();
        let removable: Vec<_> = found
            .iter()
            .map(|l| (l.name.as_str(), l.removable))
            .collect();
        assert_eq!(
            removable,
            [("edited", false), ("gone", true), ("old-manifest", false)]
        );
        for l in &found {
            remove(l).unwrap();
        }
        assert!(!dir.join("gone").exists());
        assert!(dir.join("edited/SKILL.md").exists() && dir.join("old-manifest/SKILL.md").exists());
    }
}
