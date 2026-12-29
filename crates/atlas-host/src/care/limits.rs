//! A bound on each file hostd reads whole that someone else can make as big as they like.

use std::io::Read;
use std::path::Path;

use atlas_core::progress::Coded;
use serde_json::json;

/// Starts the message of a file over its limit, for whoever reads the log.
pub const TOO_LARGE: &str = crate::protocol::FILE_TOO_LARGE;

/// The coded refusal of a file over its limit. The text starts with the code, for the paths that only carry text
/// (a hook's answer, a task's error).
pub fn over(path: &Path, max: u64) -> Coded {
    Coded::new(
        TOO_LARGE,
        json!({"file": path.display().to_string(), "max": max}),
        // i18n-ignore: protocol message (clients show the code's sentence)
        format!(
            "{TOO_LARGE}: {} is over the limit of {max} bytes",
            path.display()
        ),
    )
}

/// The file at `path` whole, refused when it is over `max` bytes.
pub fn read(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut out = Vec::new();
    // One byte more tells a file at the limit from one over it, also while it grows.
    file.take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            over(path, max),
        ));
    }
    Ok(out)
}

/// [`read`] as text.
pub fn read_text(path: &Path, max: u64) -> std::io::Result<String> {
    String::from_utf8(read(path, max)?).map_err(std::io::Error::other)
}

/// [`read`], saying in the log why a file that is there was not read: for a reader that goes on without it.
pub fn read_or_say(path: &Path, max: u64) -> Option<Vec<u8>> {
    read(path, max)
        .inspect_err(|e| {
            if e.kind() != std::io::ErrorKind::NotFound {
                // i18n-ignore: log
                eprintln!("atlas hostd: {e}");
            }
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_at_its_limit_is_read_and_one_byte_more_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        std::fs::write(&p, "12345678").unwrap();
        assert_eq!(read(&p, 8).unwrap().len(), 8);
        let e = read(&p, 7).unwrap_err().to_string();
        assert!(e.starts_with(TOO_LARGE) && e.contains("7 bytes"), "{e}");
        assert!(read_or_say(&d.path().join("none"), 8).is_none());
    }
}
