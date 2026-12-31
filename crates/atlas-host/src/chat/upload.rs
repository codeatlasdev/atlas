//! Pictures on their way in: in pieces when too large for one request, kept at once as files of the chat.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::commands::chat;
use super::driver::Message;
use super::error::{self, fail};
use super::session::Inner;
use super::{pictures, record};
use crate::server::Hub;
use atlas_core::progress::Failure;

/// The largest picture that can be sent.
const UPLOAD_MAX: u64 = 20 * 1024 * 1024;

type Answered = Result<Value, Failure>;

/// Unfinished uploads one chat holds at most.
const UNFINISHED: usize = 8;

fn gone(hash: &str) -> Failure {
    fail(
        error::PICTURE_GONE,
        json!({ "hash": hash }),
        "atlas chat send <conversation> <text> --image <file>",
        "that picture is not kept here any more: send it again",
    )
}

/// Each picture of `message` as a file of the chat, named by its hash: no bytes stay in the record.
pub(super) fn kept(hub: &Hub, inner: &Inner, message: &mut Message) -> Result<(), Failure> {
    let dir = record::dir(&hub.dir, &inner.record.conversation).unwrap_or_default();
    for image in &mut message.images {
        if !image.data.is_empty() {
            let kept = pictures::keep(&dir, &json!({"data": image.data}), "person");
            let Some(hash) = kept.as_ref().and_then(|k| k["hash"].as_str()) else {
                return Err(error::unsupported(&inner.record.agent, "take that picture"));
            };
            image.hash = Some(hash.into());
            image.data.clear();
        }
    }
    present(hub, inner, message)
}

/// Every picture `message` names is still there.
pub(super) fn present(hub: &Hub, inner: &Inner, message: &Message) -> Result<(), Failure> {
    let dir = record::dir(&hub.dir, &inner.record.conversation).unwrap_or_default();
    for image in &message.images {
        let hash = image.hash.as_deref().unwrap_or_default();
        if image.data.is_empty() && !pictures::has(&dir, hash) {
            return Err(gone(hash));
        }
    }
    Ok(())
}

/// The message as hostd keeps it, for an engine that takes what it holds.
pub(super) fn stored(hub: &Hub, inner: &Inner, mut message: Message) -> Result<Message, Failure> {
    if !message.images.is_empty() && !inner.adapter.capabilities().images {
        return Err(error::unsupported(&inner.record.agent, "take pictures"));
    }
    kept(hub, inner, &mut message)?;
    Ok(message)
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
pub(super) fn drop_unfinished(chat_dir: &Path, keep: usize) {
    let mut files = unfinished(chat_dir);
    files.sort_by_key(|(path, ..)| std::fs::metadata(path).and_then(|m| m.modified()).ok());
    let over = files.len().saturating_sub(keep);
    for (path, ..) in files.into_iter().take(over) {
        let _ = std::fs::remove_file(path);
    }
}

/// One piece of a picture too large for one request, in order from `seq` 0; the last answers its reference. The file's
/// name holds the piece it waits for, so one said twice is taken once.
pub(super) fn put(
    hub: &Arc<Hub>,
    conversation: &str,
    upload: &str,
    seq: u32,
    data: &str,
    last: bool,
) -> Answered {
    let refused = |why: &str, expected: u32| {
        fail(
            error::BAD_UPLOAD,
            json!({ "upload": upload, "seq": expected }),
            "atlas chat send <conversation> <text> --image <file>",
            why.to_string(),
        )
    };
    let chat = chat(hub, conversation)?;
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
    let chat_dir = record::dir(&hub.dir, conversation).unwrap_or_default();
    // Two pieces of one upload never interleave.
    let _held = chat.inner.lock();
    let held = unfinished(&chat_dir)
        .into_iter()
        .find(|(_, id, _)| id == upload);
    let expected = held.as_ref().map_or(0, |(.., next)| *next);
    let path = match held {
        _ if seq == 0 => {
            if let Some((old, ..)) = held {
                let _ = std::fs::remove_file(old);
            }
            drop_unfinished(&chat_dir, UNFINISHED - 1);
            chat_dir.join(format!("upload-{upload}.0"))
        }
        Some((path, ..)) if seq == expected => path,
        // Said again: it is already there.
        Some((path, ..)) if seq + 1 == expected && !last => {
            let size = std::fs::metadata(path).map_or(0, |m| m.len());
            return Ok(json!({ "bytes": size }));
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
    if size > UPLOAD_MAX {
        let _ = std::fs::remove_file(&path);
        return Err(refused("a picture is at most 20 MB", 0));
    }
    let next = chat_dir.join(format!("upload-{upload}.{}", seq + 1));
    std::fs::rename(&path, &next).map_err(|e| refused(&e.to_string(), expected))?;
    if !last {
        return Ok(json!({ "bytes": size }));
    }
    let all = std::fs::read(&next).map_err(|e| refused(&e.to_string(), 0))?;
    let _ = std::fs::remove_file(&next);
    let mut kept = pictures::keep_bytes(&chat_dir, &all, "person", "");
    if !kept["hash"].is_string() {
        return Err(refused("that is not a picture that can be kept", 0));
    }
    kept["bytes"] = size.into();
    Ok(kept)
}

/// Keep what is typed and not sent.
pub(super) fn draft(
    hub: &Arc<Hub>,
    conversation: &str,
    text: String,
    images: Vec<super::Image>,
) -> Answered {
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        let mut draft = (!text.is_empty() || !images.is_empty()).then(|| Message {
            client_id: String::new(),
            text,
            images,
            about: None,
        });
        if let Some(draft) = &mut draft {
            kept(cx.hub, inner, draft)?;
        }
        let before = std::mem::replace(&mut inner.record.draft, draft);
        if !inner.save(cx.hub) {
            inner.record.draft = before;
            return Err(error::store(&inner.record.conversation));
        }
        if inner.record.draft.is_some() {
            inner.warm(cx, out);
        }
        Ok(json!({}))
    })
}
