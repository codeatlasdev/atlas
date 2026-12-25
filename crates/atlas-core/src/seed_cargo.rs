//! What makes a cloned Cargo `target/` safe: the build units of the worktree's own code are
//! removed from the copy, so cargo compiles them again from the worktree's sources.
//!
//! Cargo names a unit the same in two checkouts at different paths and then trusts modification
//! times (cargo#12516): a clone of a `target/` built after the worktree was created looks fresh,
//! and the worktree runs the main checkout's code. Registry and git units are immutable per
//! hash, so they are kept.
//!
//! Only build folders inside a profile directory (one with a cargo lock file) are removed, in the
//! two layouts below. Anything else there, and a layout not listed, is left alone or refused.
//!
//! | cargo | a unit of package `p` |
//! |---|---|
//! | < 1.100 | `.fingerprint/p-<hash>`, `build/p-<hash>`, `deps/*-<hash>*`, `examples/*-<hash>*` |
//! | >= 1.100 | `build/p/<hash>/` |

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use crate::sys::CommandExt as _;

/// Why a cloned build directory cannot be made safe.
pub(crate) enum Refused {
    UnknownLayout,
    Failed(String),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Refused::Failed(e.to_string())
    }
}

/// Whether cloning `dir` would carry cargo build units: cargo's own markers, or a `target/`
/// beside a `Cargo.toml`.
pub(crate) fn is_build_dir(dir: &Path) -> bool {
    dir.join(".rustc_info.json").is_file()
        || fs::read_to_string(dir.join("CACHEDIR.TAG")).is_ok_and(|t| t.contains("cargo"))
        || is_profile(dir)
        || (dir.file_name().is_some_and(|n| n == "target")
            && dir.parent().is_some_and(|p| p.join("Cargo.toml").is_file()))
}

/// The standard output of a toolchain command run in the checkout, so its pinned toolchain
/// applies.
fn tool(program: &str, args: &[&str], dir: &Path) -> Result<String, Refused> {
    let mut cmd = Command::new(program);
    crate::login_env::apply(&mut cmd)
        .args(args)
        .current_dir(dir)
        .no_window();
    let failed = |why: String| Refused::Failed(format!("{program} {}: {why}", args[0]));
    let out = cmd.output().map_err(|e| failed(e.to_string()))?;
    if !out.status.success() {
        return Err(failed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| failed(e.to_string()))
}

/// The names of every package built from a local path: workspace members and path
/// dependencies, also outside the workspace and through `[patch]`.
///
/// Never uses the network and never changes the checkout: a lock file that would need a change
/// is an error, and one cargo had to create is removed again.
pub(crate) fn local_packages(manifest_dir: &Path) -> Result<HashSet<String>, Refused> {
    let root = tool(
        "cargo",
        &["locate-project", "--workspace", "--message-format", "plain"],
        manifest_dir,
    )?;
    let lock = Path::new(root.trim()).with_file_name("Cargo.lock");
    let had_lock = lock.symlink_metadata().is_ok();
    let names = metadata_names(manifest_dir, &lock, had_lock);
    if !had_lock {
        match fs::remove_file(&lock) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    names
}

fn metadata_names(dir: &Path, lock: &Path, locked: bool) -> Result<HashSet<String>, Refused> {
    // Without a platform filter cargo wants the sources of every platform's dependencies,
    // which a machine that never built for them does not have.
    let version = tool("rustc", &["-vV"], dir)?;
    let host = version
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .ok_or(Refused::UnknownLayout)?;
    let mut args = vec!["metadata", "--format-version", "1", "--offline"];
    args.extend(["--filter-platform", host]);
    if locked {
        args.push("--locked");
    }
    let v: serde_json::Value = serde_json::from_str(&tool("cargo", &args, dir)?)
        .map_err(|e| Refused::Failed(format!("cargo metadata: {e}")))?;
    let packages = v["packages"].as_array().ok_or(Refused::UnknownLayout)?;
    let mut names: HashSet<String> = packages
        .iter()
        .filter(|p| p["source"].is_null())
        .filter_map(|p| p["name"].as_str().map(str::to_string))
        .collect();
    // The filter hides a path dependency of another platform, which `target/<triple>/` may
    // hold. The lock lists all of them: the packages with no `source`.
    for block in fs::read_to_string(lock)?.split("[[package]]").skip(1) {
        let field = |key: &str| block.lines().find_map(|l| l.strip_prefix(key));
        if field("source = ").is_none()
            && let Some(name) = field("name = ")
        {
            names.insert(name.trim_matches('"').to_string());
        }
    }
    Ok(names)
}

/// Remove from the cloned build directory every unit and final artifact of the `local`
/// packages, and `incremental/`. Fails when no layout it knows is there.
pub(crate) fn strip(dir: &Path, local: &HashSet<String>) -> Result<(), Refused> {
    let mut profiles = Vec::new();
    // `<target>/<tool dir>/<triple>/<profile>` is as deep as cargo nests them.
    find_profiles(dir, 4, &mut profiles)?;
    let mut found_units = false;
    for profile in profiles {
        found_units |= strip_profile(&profile, local)?;
    }
    if found_units {
        Ok(())
    } else {
        Err(Refused::UnknownLayout)
    }
}

fn is_profile(dir: &Path) -> bool {
    [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"]
        .iter()
        .any(|lock| dir.join(lock).is_file())
}

fn find_profiles(dir: &Path, depth: u8, out: &mut Vec<std::path::PathBuf>) -> Result<(), Refused> {
    if is_profile(dir) {
        out.push(dir.to_path_buf());
    } else if depth > 0 {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            // A linked profile would stay shared with the main checkout, uncleaned.
            if kind.is_symlink() && is_profile(&entry.path()) {
                return Err(Refused::UnknownLayout);
            }
            if kind.is_dir() && entry.file_name() != "doc" {
                find_profiles(&entry.path(), depth - 1, out)?;
            }
        }
    }
    Ok(())
}

/// Entry names of `dir` with whether each is a directory; nothing when `dir` is not there.
/// A linked `dir` is refused: removing through it would delete in the main checkout.
fn entries(dir: &Path) -> io::Result<Vec<(String, bool)>> {
    if dir.is_symlink() {
        return Err(io::Error::other(format!("{} is a link", dir.display())));
    }
    let read = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read?,
    };
    read.map(|entry| {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        Ok((name, entry.file_type()?.is_dir()))
    })
    .collect()
}

fn is_hash(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `<package>-<16 hex>`.
fn split_hash(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('-').filter(|(_, hash)| is_hash(hash))
}

/// Returns whether the profile holds build units (a final-artifact directory has none).
fn strip_profile(profile: &Path, local: &HashSet<String>) -> Result<bool, Refused> {
    let (fingerprint, build) = (profile.join(".fingerprint"), profile.join("build"));
    let found = fingerprint.is_dir() || build.is_dir();
    if profile.join("incremental").is_dir() {
        fs::remove_dir_all(profile.join("incremental"))?;
    }
    // Unit hashes of the local packages in the old layout, to find their files in deps/.
    let mut hashes = HashSet::new();
    for (name, is_dir) in entries(&fingerprint)? {
        if !is_dir {
            continue;
        }
        let (package, hash) = split_hash(&name).ok_or(Refused::UnknownLayout)?;
        if local.contains(package) {
            fs::remove_dir_all(fingerprint.join(&name))?;
            hashes.insert(hash.to_string());
        }
    }
    for (name, is_dir) in entries(&build)? {
        if !is_dir {
            continue;
        }
        let package = match split_hash(&name) {
            Some((package, _)) => package,
            None => {
                let units = entries(&build.join(&name))?;
                if units.iter().any(|(unit, is_dir)| *is_dir && !is_hash(unit)) {
                    return Err(Refused::UnknownLayout);
                }
                &name
            }
        };
        if local.contains(package) {
            fs::remove_dir_all(build.join(&name))?;
        }
    }
    for sub in ["deps", "examples"] {
        let sub = profile.join(sub);
        for (name, is_dir) in entries(&sub)? {
            let stem = name.split('.').next().unwrap_or_default();
            if split_hash(stem).is_some_and(|(_, hash)| hashes.contains(hash)) {
                remove(&sub.join(&name), is_dir)?;
            }
        }
    }
    remove_final_artifacts(profile)?;
    remove_final_artifacts(&profile.join("examples"))?;
    Ok(found)
}

fn remove(path: &Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// The copies cargo puts where people run them (`debug/app`, `examples/ex`): until the next
/// build they are the main checkout's. Cargo writes a dep-info `<stem>.d` beside each, whose
/// target is that artifact; a `.d` that is not one (a D source, a note) stays.
fn remove_final_artifacts(dir: &Path) -> io::Result<()> {
    let all = entries(dir)?;
    for (name, _) in &all {
        let Some(stem) = name.strip_suffix(".d") else {
            continue;
        };
        let Ok(text) = fs::read_to_string(dir.join(name)) else {
            continue;
        };
        let is_dep_info = text.split_once(": ").is_some_and(|(artifact, _)| {
            Path::new(artifact).file_stem().is_some_and(|s| s == stem)
        });
        if !is_dep_info {
            continue;
        }
        // Windows names the debug file of `my-app.exe` `my_app.pdb`.
        let pdb = format!("{}.pdb", stem.replace('-', "_"));
        for (other, is_dir) in &all {
            let ours = *other == pdb
                || other.strip_prefix(stem).is_some_and(|ext| {
                    matches!(
                        ext,
                        "" | ".d"
                            | ".exe"
                            | ".pdb"
                            | ".dSYM"
                            | ".rlib"
                            | ".rmeta"
                            | ".a"
                            | ".so"
                            | ".dylib"
                            | ".dll"
                            | ".dll.lib"
                            | ".dll.exp"
                            | ".lib"
                            | ".wasm"
                    )
                });
            let path = dir.join(other);
            // Two dep-infos can share artifacts (`app` and `app.exe`): already gone is fine.
            if ours && path.symlink_metadata().is_ok() {
                remove(&path, *is_dir)?;
            }
        }
    }
    Ok(())
}
