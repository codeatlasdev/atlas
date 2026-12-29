//! The folder a process starts in when it is not its work tree (`START_IN`).

use std::collections::BTreeMap;

/// The variable that says a process starts in an empty folder and not in its `cwd`, which it is told by argument. Its
/// value is the folder for a crewmate that is not isolated; the spawn helper has one of its own for an isolated one.
pub(crate) const START_IN: &str = "ATLAS_START_IN";

/// What a person reads when the server's spawn helper does not know [`START_IN`].
pub(crate) const HELPER_OUTDATED: &str = "this server's helper is older than Atlas and cannot start omp in its own folder; run on your computer: atlas crew update <your server>";

/// omp starts in an empty folder, `<dir>/launch`, and is told the project's with `--cwd`.
/// The folder is kept and only its contents go, so a start never takes it from under one still running. `dir` is hostd's
/// own engine folder of the crewmate (`crew-runtime` under isolation, which the crewmate cannot write); a crewmate that
/// is not isolated is hostd's own user, and a link found in the folder's place is removed, never followed.
pub(crate) fn start_outside(
    env: &mut BTreeMap<String, String>,
    dir: &std::path::Path,
) -> Result<(), String> {
    let empty = dir.join("launch");
    empty_out(&empty).map_err(|e| {
        format!(
            "cannot prepare the folder the engine starts in, {}: {e}",
            empty.display()
        )
    })?;
    env.insert(START_IN.into(), empty.to_string_lossy().into_owned());
    Ok(())
}

fn empty_out(dir: &std::path::Path) -> std::io::Result<()> {
    // Another start may remove the same leftover first.
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    };
    // tree-access: hostd's own engine folder (see `start_outside`); a link is seen as a link, not followed
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {
            // tree-access: the same folder, a real directory
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                // tree-access: an entry of that folder; a link is seen as a link, and of one only the link goes
                gone(match entry.file_type() {
                    // tree-access: a real directory inside it; links in it are not followed
                    Ok(t) if t.is_dir() => std::fs::remove_dir_all(path),
                    // tree-access: a file or a link itself
                    Ok(_) => std::fs::remove_file(path),
                    Err(e) => Err(e),
                })?;
            }
            return Ok(());
        }
        // tree-access: something else stands in its place: the thing itself goes
        Ok(_) => gone(std::fs::remove_file(dir))?,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    // tree-access: makes hostd's own engine folder
    std::fs::create_dir_all(dir)
}

/// Where a process of `cwd` starts. A `cwd` that is gone is kept: the spawn fails as it should.
pub(crate) fn start_dir<'a>(env: &'a BTreeMap<String, String>, cwd: &'a str) -> &'a str {
    env.get(START_IN)
        // tree-access: only asks whether the folder is there, for a crewmate that is not isolated (the helper does its own)
        .filter(|_| std::path::Path::new(cwd).is_dir())
        .map_or(cwd, String::as_str)
}
