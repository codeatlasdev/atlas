//! The file of a plan an engine asks to carry out. Its card shows it whole only when it is a file of the
//! conversation's folder; else the client is told it holds the beginning alone.

use std::io::Read;
use std::path::Path;

use serde_json::Value;

/// The most of a plan a card carries.
const MAX_BYTES: u64 = 256 * 1024;

/// Reads the card's `plan_file` into its `plan`, or says `plan_partial`.
pub(crate) fn fill(cwd: &Path, card: &mut Value) {
    let Some(path) = card["plan_file"].as_str() else {
        return;
    };
    match read(cwd, Path::new(path)) {
        Some(whole) => card["plan"] = whole.into(),
        None => card["plan_partial"] = true.into(),
    }
}

fn read(cwd: &Path, path: &Path) -> Option<String> {
    // The path is the engine's word: what it really points at has to be inside the folder.
    let path = path.canonicalize().ok()?;
    if !path.starts_with(cwd.canonicalize().ok()?) {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    let file = atlas_core::sys::non_blocking(options.read(true))
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_BYTES && !text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn filled(cwd: &Path, file: &Path) -> Value {
        let mut card = json!({"plan": "the beginning", "plan_file": file});
        fill(cwd, &mut card);
        card
    }

    #[test]
    fn a_plan_of_the_folder_is_shown_whole_and_any_other_is_said_to_be_the_beginning() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("shop");
        std::fs::create_dir(&cwd).unwrap();
        let inside = cwd.join("plan.md");
        std::fs::write(&inside, "# All of it").unwrap();
        let card = filled(&cwd, &inside);
        assert_eq!(card["plan"], "# All of it");
        assert!(card["plan_partial"].is_null());

        let outside = root.path().join("plan.md");
        std::fs::write(&outside, "secret").unwrap();
        let huge = cwd.join("huge.md");
        std::fs::write(&huge, "a".repeat(MAX_BYTES as usize + 1)).unwrap();
        #[cfg(unix)]
        let link = {
            let link = cwd.join("link.md");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            link
        };
        #[cfg(not(unix))]
        let link = cwd.join("gone.md");
        for file in [
            outside.clone(),
            cwd.join("../plan.md"),
            link,
            huge,
            cwd.join("none.md"),
        ] {
            let card = filled(&cwd, &file);
            assert_eq!(card["plan"], "the beginning", "{file:?}");
            assert_eq!(card["plan_partial"], true, "{file:?}");
        }
    }
}
