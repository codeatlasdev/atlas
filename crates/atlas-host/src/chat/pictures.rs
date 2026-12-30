//! The pictures of a chat, as files beside its record named by their SHA-256 (the same picture is one file), with one
//! thumbnail made off the caller's thread (decoding takes long and callers hold the chat's lock). An event carries only the reference; the bytes are asked for (`chat_picture`).
//! Private like the record, bounded per conversation, deleted with it.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use parking_lot::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::{ImageFormat, ImageReader};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::record;
use super::session::{Inner, map};
use crate::engine_events::RunEvent;
use crate::server::Hub;

/// Past either a picture is only named: it is not kept.
const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_PIXELS: u64 = 40_000_000;
/// The longest side of a thumbnail.
const THUMB: u32 = 480;
/// The full pictures of one conversation, together: the oldest go first, their thumbnails stay.
const STORE_MAX: u64 = 500 * 1024 * 1024;
/// The thumbnails of one conversation, together.
const THUMBS_MAX: u64 = 64 * 1024 * 1024;
/// The full pictures of every conversation of the host, together.
const TOTAL_MAX: u64 = 2 * 1024 * 1024 * 1024;

/// One picture is decoded at a time: each may take 160 MB.
static DECODE: Mutex<()> = Mutex::new(());

fn folder(chat: &Path) -> PathBuf {
    chat.join("pictures")
}

fn refused(state: &str, origin: &str, alt: &str, bytes: usize) -> Value {
    json!({"state": state, "origin": origin, "alt": alt, "bytes": bytes})
}

/// Keep the picture of `source`, `{data, mime}` as an engine or a client sends it, or `{path}` of a file the engine
/// looked at. Answers its reference. `None`: there is nothing there to show.
pub(crate) fn keep(chat: &Path, source: &Value, origin: &str) -> Option<Value> {
    let alt = source["path"].as_str().unwrap_or_default();
    let bytes = if let Some(data) = source["data"].as_str() {
        if data.len() / 4 * 3 > MAX_BYTES + 2 {
            return Some(refused("too_big", origin, alt, data.len() / 4 * 3));
        }
        STANDARD.decode(data).ok()?
    } else {
        let mut options = std::fs::OpenOptions::new();
        // The path is the engine's word: opening a named pipe nobody writes to would never return.
        let file = atlas_core::sys::non_blocking(options.read(true))
            .open(alt)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return Some(refused("failed", origin, alt, 0));
        }
        if meta.len() > MAX_BYTES as u64 {
            return Some(refused("too_big", origin, alt, meta.len() as usize));
        }
        let mut bytes = Vec::new();
        // It may have grown since.
        file.take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > MAX_BYTES {
            return Some(refused("too_big", origin, alt, bytes.len()));
        }
        bytes
    };
    Some(keep_bytes(chat, &bytes, origin, alt))
}

/// Is the picture of `hash` kept?
pub(crate) fn has(chat: &Path, hash: &str) -> bool {
    named(hash) && folder(chat).join(hash).is_file()
}

/// A hash is the client's word, and names a file.
fn named(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn keep_bytes(chat: &Path, bytes: &[u8], origin: &str, alt: &str) -> Value {
    // What the bytes are, not what they are said to be.
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let Ok(Some(format)) = reader.as_ref().map(ImageReader::format) else {
        return refused("failed", origin, alt, bytes.len());
    };
    let Ok((width, height)) = reader
        .map_err(Into::into)
        .and_then(ImageReader::into_dimensions)
    else {
        return refused("failed", origin, alt, bytes.len());
    };
    if bytes.len() > MAX_BYTES || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return refused("too_big", origin, alt, bytes.len());
    }
    let hash: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = folder(chat);
    let full = dir.join(&hash);
    if !full.is_file() {
        let written = atlas_core::fs::write_atomic(&full, bytes, atlas_core::fs::Mode::OwnerOnly);
        if written.is_err() {
            return refused("failed", origin, alt, bytes.len());
        }
        let (chat, hash) = (chat.to_path_buf(), hash.clone());
        std::thread::spawn(move || {
            thumbnail(&chat, &hash);
            tidy(&chat, &hash);
        });
    }
    json!({
        "state": "ready", "hash": hash, "media": format.to_mime_type(), "width": width, "height": height,
        "bytes": bytes.len(), "origin": origin, "alt": alt,
    })
}

/// Make the thumbnail of `hash`, if its picture is there and it has none.
fn thumbnail(chat: &Path, hash: &str) {
    let dir = folder(chat);
    let thumb = dir.join(format!("{hash}.thumb"));
    let _one = DECODE.lock();
    if thumb.is_file() {
        return;
    }
    let Ok(bytes) = std::fs::read(dir.join(hash)) else {
        return;
    };
    let made = image::load_from_memory(&bytes).and_then(|picture| {
        let small = if picture.width().max(picture.height()) > THUMB {
            picture.thumbnail(THUMB, THUMB)
        } else {
            picture
        };
        let mut out = Cursor::new(Vec::new());
        // PNG keeps transparency; a photograph is far smaller as JPEG.
        if small.color().has_alpha() {
            small.write_to(&mut out, ImageFormat::Png)?;
        } else {
            small.into_rgb8().write_to(&mut out, ImageFormat::Jpeg)?;
        }
        Ok(out.into_inner())
    });
    if let Ok(made) = made {
        // Not `write_atomic`, which makes missing folders: a chat deleted meanwhile stays deleted.
        let part = dir.join(format!("{hash}.thumb.part"));
        let written = atlas_core::sys::owner_only(
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true),
        )
        .open(&part)
        .and_then(|mut f| std::io::Write::write_all(&mut f, &made))
        .and_then(|()| std::fs::rename(&part, &thumb));
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }
}

/// The pictures a message still to be sent (queued, drafted, running) names: none of them is evicted.
fn awaited(chat: &Path) -> Vec<String> {
    let Some(record) = std::fs::read(chat.join("record.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return Vec::new();
    };
    let queued = record["queue"].as_array().into_iter().flatten();
    queued
        .chain([&record["draft"], &record["sending"]])
        .flat_map(|m| m["images"].as_array().into_iter().flatten())
        .filter_map(|i| Some(i["hash"].as_str()?.to_string()))
        .collect()
}

/// Hold the chat and the host to their bounds after `keep` arrived. The oldest go first.
fn tidy(chat: &Path, keep: &str) {
    let mine = folder(chat);
    let mut kept = awaited(chat);
    kept.push(keep.into());
    bound(std::slice::from_ref(&mine), false, STORE_MAX, &kept);
    bound(std::slice::from_ref(&mine), true, THUMBS_MAX, &kept);
    let chats: Vec<PathBuf> = chat
        .parent()
        .and_then(|root| std::fs::read_dir(root).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    kept.extend(chats.iter().flat_map(|c| awaited(c)));
    let every: Vec<PathBuf> = chats.iter().map(|c| folder(c)).collect();
    bound(&every, false, TOTAL_MAX, &kept);
}

/// Drop the oldest full pictures (`thumbs`: thumbnails) of `dirs` until they hold `max` bytes at most; `keep` stay.
fn bound(dirs: &[PathBuf], thumbs: bool, max: u64, keep: &[String]) {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if thumbs {
                name.ends_with(".thumb")
            } else {
                !name.contains('.')
            }
        })
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, path) in files {
        if total <= max {
            break;
        }
        let kept = path
            .file_stem()
            .and_then(|n| n.to_str())
            .is_some_and(|n| keep.iter().any(|k| k == n));
        if !kept && std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// The bytes of `hash`, or of its thumbnail: `{state: "ready", media, data}`, `{state: "removed"}` when it is not kept.
pub(crate) fn read(chat: &Path, hash: &str, thumb: bool) -> Value {
    let removed = json!({"state": "removed"});
    if !named(hash) {
        return removed;
    }
    let name = if thumb {
        // Asked for before it was made.
        thumbnail(chat, hash);
        format!("{hash}.thumb")
    } else {
        hash.to_string()
    };
    let Ok(bytes) = std::fs::read(folder(chat).join(name)) else {
        return removed;
    };
    let media =
        image::guess_format(&bytes).map_or("application/octet-stream", |f| f.to_mime_type());
    json!({"state": "ready", "media": media, "data": STANDARD.encode(bytes)})
}

impl Inner {
    /// The event of a call with its output; the pictures of the result become files and references.
    pub(super) fn emit_call(
        &mut self,
        hub: &Hub,
        event: RunEvent,
        detail: Value,
        pictures: &[Value],
    ) {
        let origin = match &event {
            RunEvent::ToolEnded { tool, .. } => tool.as_str(),
            _ => "",
        };
        let kept = self.keep(hub, pictures, origin);
        let mut extra = map("detail", detail);
        if !kept.is_empty() {
            extra.insert("pictures".into(), kept.into());
        }
        self.emit(hub, event, extra);
    }

    pub(super) fn keep(&self, hub: &Hub, sources: &[Value], origin: &str) -> Vec<Value> {
        let Some(chat) = record::dir(&hub.dir, &self.record.conversation) else {
            return Vec::new();
        };
        sources
            .iter()
            .filter_map(|source| keep(&chat, source, origin))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, shade: u8) -> Value {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb([shade, 0, 0]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        json!({"data": STANDARD.encode(out.into_inner()), "mime": "image/jpeg"})
    }

    #[test]
    fn a_picture_is_one_file_by_its_bytes_with_a_bounded_thumbnail_and_its_real_size() {
        let chat = tempfile::tempdir().unwrap();
        let first = keep(chat.path(), &png(1200, 600, 9), "Read").unwrap();
        assert_eq!(
            (first["width"].as_u64(), first["height"].as_u64()),
            (Some(1200), Some(600))
        );
        assert_eq!(
            first["media"], "image/png",
            "what the bytes are, not what was said"
        );
        let again = keep(chat.path(), &png(1200, 600, 9), "Read").unwrap();
        assert_eq!(again["hash"], first["hash"]);
        let hash = first["hash"].as_str().unwrap();
        let thumb = read(chat.path(), hash, true);
        assert_eq!(std::fs::read_dir(folder(chat.path())).unwrap().count(), 2);
        let small =
            image::load_from_memory(&STANDARD.decode(thumb["data"].as_str().unwrap()).unwrap())
                .unwrap();
        assert_eq!((small.width(), small.height()), (480, 240));
        assert_eq!(
            read(chat.path(), "../record.json", false)["state"],
            "removed"
        );
    }

    #[test]
    fn what_is_no_picture_is_said_and_the_oldest_full_files_go_first() {
        let chat = tempfile::tempdir().unwrap();
        let text = json!({"data": STANDARD.encode("not a picture"), "mime": "image/png"});
        assert_eq!(keep(chat.path(), &text, "Read").unwrap()["state"], "failed");
        let old = keep(chat.path(), &png(4, 4, 1), "Read").unwrap();
        let new = keep(chat.path(), &png(4, 4, 2), "Read").unwrap();
        let (old, new) = (old["hash"].as_str().unwrap(), new["hash"].as_str().unwrap());
        assert_eq!(read(chat.path(), old, true)["state"], "ready");
        bound(&[folder(chat.path())], false, 1, &[new.to_string()]);
        assert_eq!(read(chat.path(), old, false)["state"], "removed");
        assert_eq!(
            read(chat.path(), old, true)["state"],
            "ready",
            "the thumbnail stays"
        );
        assert_eq!(read(chat.path(), new, false)["state"], "ready");
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_and_an_endless_device_are_refused_at_once() {
        let chat = tempfile::tempdir().unwrap();
        let pipe = chat.path().join("pipe.png");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        for path in [pipe, PathBuf::from("/dev/zero")] {
            let (tx, rx) = std::sync::mpsc::channel();
            let dir = chat.path().to_path_buf();
            let source = json!({ "path": path });
            std::thread::spawn(move || tx.send(keep(&dir, &source, "Read")));
            // A hang detector: before, the pipe blocked and the device never ended.
            let kept = rx.recv_timeout(std::time::Duration::from_secs(5));
            assert_eq!(kept.unwrap().unwrap()["state"], "failed", "{path:?}");
        }
    }

    #[test]
    fn the_largest_picture_is_taken_without_decoding_it_on_the_callers_thread() {
        let chat = tempfile::tempdir().unwrap();
        let big = png(8000, 5000, 3);
        let started = std::time::Instant::now();
        let kept = keep(chat.path(), &big, "Read").unwrap();
        let took = started.elapsed();
        let hash = kept["hash"].as_str().unwrap();
        let thumb = folder(chat.path()).join(format!("{hash}.thumb"));
        assert!(
            !thumb.exists(),
            "keep returned with the picture decoded: a chat's lock was held for it"
        );
        let started = std::time::Instant::now();
        assert_eq!(read(chat.path(), hash, true)["state"], "ready");
        eprintln!(
            "40 MP: keep {took:?}, thumbnail {:?} later",
            started.elapsed()
        );
    }
}
