//! One landing at a time per repository: a lock in the git directory every worktree shares. A second caller waits.

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

pub(super) fn take(
    common_dir: &Path,
    what: &str,
    poll: Duration,
    waiting: &dyn Fn(&str),
) -> io::Result<File> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(common_dir.join("atlas-land.lock"))?;
    // Beside the lock: Windows does not let others read a locked file.
    let note = common_dir.join("atlas-land.holder");
    let mut said = false;
    while !atlas_core::sys::try_lock(&lock)? {
        if !said {
            waiting(&named(common_dir));
            said = true;
        }
        std::thread::sleep(poll);
    }
    // Renamed into place: a waiter never reads half of it.
    let draft = common_dir.join("atlas-land.holder.new");
    std::fs::write(
        &draft,
        format!(
            "pid {} landing {} since {}",
            std::process::id(),
            if what.is_empty() { "its branch" } else { what },
            atlas_core::time::utc_rfc3339_now()
        ),
    )?;
    std::fs::rename(draft, &note)?;
    Ok(lock)
}

/// Who holds the turn, for the one about to wait. The holder writes its name just after it takes the lock, so the
/// first look may be too early.
fn named(common_dir: &Path) -> String {
    for _ in 0..100 {
        if let Some(said) = holder(common_dir) {
            return said;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    "another landing".into()
}

/// What the holder wrote, when somebody holds the turn now.
pub(super) fn holder(common_dir: &Path) -> Option<String> {
    let lock = File::options()
        .write(true)
        .open(common_dir.join("atlas-land.lock"))
        .ok()?;
    if atlas_core::sys::try_lock(&lock).ok()? {
        return None;
    }
    std::fs::read_to_string(common_dir.join("atlas-land.holder")).ok()
}
