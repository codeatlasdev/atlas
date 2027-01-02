//! Pictures on their way in: in pieces when too large for one request, kept at once as files of the chat.

use std::sync::Arc;

use serde_json::{Value, json};

use super::commands::chat;
use super::driver::Message;
use super::error::{self, fail};
use super::session::Inner;
use super::{pictures, record};
use crate::server::Hub;
use crate::uploads;
use atlas_core::progress::Failure;

/// The largest picture that can be sent.
const UPLOAD_MAX: u64 = 20 * 1024 * 1024;

type Answered = Result<Value, Failure>;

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

/// One piece of a picture; the last answers its reference.
pub(super) fn put(
    hub: &Arc<Hub>,
    conversation: &str,
    upload: &str,
    seq: u32,
    data: &str,
    last: bool,
) -> Answered {
    let limit = (UPLOAD_MAX, "a picture is at most 20 MB");
    let chat = chat(hub, conversation)?;
    let chat_dir = record::dir(&hub.dir, conversation).unwrap_or_default();
    let held = chat.inner.lock();
    let piece = uploads::piece(&chat_dir, upload, seq, data, last, limit)?;
    drop(held);
    let (whole, size) = match piece {
        Ok(whole) => whole,
        Err(answer) => return Ok(answer),
    };
    let refused = |why: &str| {
        fail(
            error::BAD_UPLOAD,
            json!({ "upload": upload, "seq": 0 }),
            "atlas chat send <conversation> <text> --image <file>",
            why.to_string(),
        )
    };
    let all = std::fs::read(&whole).map_err(|e| refused(&e.to_string()))?;
    let _ = std::fs::remove_file(&whole);
    let mut kept = pictures::keep_bytes(&chat_dir, &all, "person", "");
    if !kept["hash"].is_string() {
        return Err(refused("that is not a picture that can be kept"));
    }
    kept["bytes"] = size.into();
    Ok(kept)
}

/// One piece of a file; the last answers `{path}` in the chat's own folder.
#[allow(clippy::too_many_arguments)]
pub(super) fn put_file(
    hub: &Arc<Hub>,
    conversation: &str,
    upload: &str,
    seq: u32,
    data: &str,
    last: bool,
    name: &str,
) -> Answered {
    let chat = chat(hub, conversation)?;
    let dir = record::dir(&hub.dir, conversation).unwrap_or_default();
    // Two pieces of one upload never interleave.
    let _held = chat.inner.lock();
    uploads::file(&dir, upload, seq, data, last, name)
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
            shown: None,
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
