//! Files on their way in, in pieces when too large for one request, into a folder of hostd's own: the folder of a chat
//! (`chat_picture_put`, `chat_file_put`) or of a terminal (`pane_file_put`). The caller keeps two pieces of one folder
//! from interleaving.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::chat::error::{self, fail};
use atlas_core::progress::Failure;

/// Unfinished uploads one chat holds at most.
const UNFINISHED: usize = 8;

fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    // Windows: a folder has no mode bits; its ACL is the user's.
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The unfinished uploads of a chat: (file, upload, the piece it waits for).
fn unfinished(chat_dir: &Path) -> Vec<(PathBuf, String, u32)> {
    std::fs::read_dir(chat_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (upload, next) = name.strip_prefix("upload-")?.split_once('.')?;
            Some((e.path(), upload.to_string(), next.parse().ok()?))
        })
        .collect()
}

/// Forget what was never finished: all of it, or the oldest past `keep`.
pub(crate) fn drop_unfinished(chat_dir: &Path, keep: usize) {
    let mut files = unfinished(chat_dir);
    files.sort_by_key(|(path, ..)| std::fs::metadata(path).and_then(|m| m.modified()).ok());
    let over = files.len().saturating_sub(keep);
    for (path, ..) in files.into_iter().take(over) {
        let _ = std::fs::remove_file(path);
    }
}

/// The pieces of a file too large for one request, in order from `seq` 0. The file's name holds the piece it waits for,
/// so one said twice is taken once. With `last`: the whole file, which the caller moves or removes, and its size; else
/// `Err` of the answer to this piece.
pub(crate) fn piece(
    folder: &Path,
    upload: &str,
    seq: u32,
    data: &str,
    last: bool,
    (max, too_big): (u64, &str),
) -> Result<Result<(PathBuf, u64), Value>, Failure> {
    let refused = |why: &str, expected: u32| {
        fail(
            error::BAD_UPLOAD,
            json!({ "upload": upload, "seq": expected }),
            "atlas chat send <conversation> <text> --image <file>",
            why.to_string(),
        )
    };
    if upload.is_empty()
        || !upload
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(refused("an upload is named by letters and digits", 0));
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| refused("not base64", seq))?;
    private_dir(folder).map_err(|e| refused(&e.to_string(), 0))?;
    let held = unfinished(folder)
        .into_iter()
        .find(|(_, id, _)| id == upload);
    let expected = held.as_ref().map_or(0, |(.., next)| *next);
    let path = match held {
        _ if seq == 0 => {
            if let Some((old, ..)) = held {
                let _ = std::fs::remove_file(old);
            }
            drop_unfinished(folder, UNFINISHED - 1);
            folder.join(format!("upload-{upload}.0"))
        }
        Some((path, ..)) if seq == expected => path,
        // Said again: it is already there.
        Some((path, ..)) if seq + 1 == expected && !last => {
            let size = std::fs::metadata(path).map_or(0, |m| m.len());
            return Ok(Err(json!({ "bytes": size })));
        }
        _ => return Err(refused("pieces go in order, from seq 0", expected)),
    };
    let size = atlas_core::sys::owner_only(
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(seq > 0)
            .truncate(seq == 0),
    )
    .open(&path)
    .and_then(|mut f| {
        std::io::Write::write_all(&mut f, &bytes)?;
        f.metadata()
    })
    .map_err(|e| refused(&e.to_string(), expected))?
    .len();
    if size > max {
        let _ = std::fs::remove_file(&path);
        return Err(refused(too_big, 0));
    }
    let next = folder.join(format!("upload-{upload}.{}", seq + 1));
    std::fs::rename(&path, &next).map_err(|e| refused(&e.to_string(), expected))?;
    Ok(if last {
        Ok((next, size))
    } else {
        Err(json!({ "bytes": size }))
    })
}

/// The most of a file.
pub(crate) const FILE_MAX: u64 = 50 * 1024 * 1024;

/// `name` as a file of one folder: its last part, nothing a path or a terminal reads otherwise.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| {
            if c.is_control() || r#":*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    // 200 bytes leaves room for ` (999)` under every file system's limit.
    let mut at = clean.len().min(200);
    while !clean.is_char_boundary(at) {
        at -= 1;
    }
    match &clean[..at] {
        "" => "file".into(),
        name => name.into(),
    }
}

/// One piece of a file; the last answers `{path, bytes}`: the file in `<folder>/files`, which never overwrites another.
pub(crate) fn file(
    folder: &Path,
    upload: &str,
    seq: u32,
    data: &str,
    last: bool,
    name: &str,
) -> Result<Value, Failure> {
    let limit = (FILE_MAX, "a file is at most 50 MB");
    let (whole, size) = match piece(folder, upload, seq, data, last, limit)? {
        Ok(whole) => whole,
        Err(answer) => return Ok(answer),
    };
    let dir = folder.join("files");
    let kept = (|| {
        private_dir(&dir)?;
        let name = safe_name(name);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
            _ => (name.clone(), String::new()),
        };
        let mut path = dir.join(&name);
        let mut i = 2;
        // A hard link fails where the name is taken, so two uploads never overwrite each other.
        loop {
            match std::fs::hard_link(&whole, &path) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    path = dir.join(format!("{stem} ({i}){ext}"));
                    i += 1;
                }
                done => break done.map(|()| path),
            }
        }
    })();
    let _ = std::fs::remove_file(&whole);
    let path: PathBuf = kept.map_err(|e: std::io::Error| {
        fail(
            error::BAD_FILE,
            json!({ "name": name }),
            "atlas doctor",
            format!("cannot keep the file: {e}"),
        )
    })?;
    Ok(json!({ "path": path, "bytes": size }))
}
