//! The end of a chat: closed by the person, left behind by a hostd that is gone, or handed over to a new one.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};

use super::commands::{chat, summary};
use super::driver::{Out, Outcome, Outs};
use super::record::Unreadable;
use super::session::Chat;
use super::{handoff, journal, overview, record};
use crate::server::Hub;
use atlas_core::progress::Failure;

type Answered = Result<Value, Failure>;

pub(super) async fn close(hub: &Arc<Hub>, conversation: &str, delete: bool) -> Answered {
    // What cannot be read cannot be opened, and the person may still delete it.
    if delete
        && matches!(
            record::read(&hub.dir, conversation),
            Err(Unreadable::Newer(_) | Unreadable::Damaged(_))
        )
        && !hub.chat.open.lock().contains_key(conversation)
    {
        record::remove(&hub.dir, conversation);
        overview::changed(hub, conversation, "deleted");
        return Ok(json!({}));
    }
    let chat = chat(hub, conversation)?;
    super::delegate::stop_helpers(hub, conversation, "closed");
    // It stays in the map, refusing commands, until its engine is gone.
    chat.closing.store(true, Ordering::Release);
    let engine = chat.with(hub, |inner, cx, out| {
        inner.releasing = true;
        inner.stop(cx, None, out);
        // The interrupt reaches the engine before it is taken away.
        inner.drain(cx, std::mem::take(out));
        let engine = inner.take_engine();
        if inner.record.running.is_some() {
            inner.drain(cx, Outs::from([Out::Turn(Outcome::Stopped)]));
        }
        inner.releasing = false;
        inner.save(cx.hub);
        engine
    });
    if let Some(engine) = engine {
        engine.end(Duration::from_secs(5)).await;
    }
    if delete {
        // A helper that is gone is waited for no more.
        let lead = record::load(&hub.dir, conversation)
            .and_then(|r| r.delegation)
            .and_then(|d| d.parent.strip_prefix("chat:").map(str::to_string));
        record::remove(&hub.dir, conversation);
        if let Some(lead) = lead {
            super::delegate::settle_soon(hub, lead);
        }
    } else if let Some(dir) = record::dir(&hub.dir, conversation) {
        handoff::forget_process(&dir);
    }
    hub.chat.open.lock().remove(conversation);
    if delete {
        overview::changed(hub, conversation, "deleted");
    }
    Ok(json!({}))
}

/// `chat_suspend`
pub(super) async fn suspend(hub: &Arc<Hub>, conversation: &str) -> Answered {
    let chat = chat(hub, conversation)?;
    let engine = chat.with(hub, |inner, _, _| {
        if !inner.resting() {
            return None;
        }
        inner.warmed = false;
        inner.take_engine()
    });
    let suspended = engine.is_some();
    if let Some(engine) = engine {
        engine.end(Duration::from_secs(5)).await;
        overview::changed(hub, conversation, "suspended");
    }
    Ok(json!({ "suspended": suspended }))
}

/// The chats of this host, newest first; `cwd`: of one folder.
pub(super) fn list(hub: &Hub, cwd: Option<PathBuf>) -> Value {
    let mut chats = record::all(&hub.dir);
    chats.retain(|r| cwd.as_ref().is_none_or(|c| &r.cwd == c));
    chats.sort_by_key(|r| std::cmp::Reverse(r.updated_ms));
    let open = hub.chat.open.lock().clone();
    let mut chats: Vec<Value> = chats
        .iter()
        .map(|r| {
            let mut v = summary(r);
            // What it does now, only while an engine or a turn is there.
            if let Some(inner) = open
                .get(&r.conversation)
                .and_then(|c| c.inner.try_lock_for(Duration::from_millis(50)))
                && (inner.engine.is_some() || inner.record.running.is_some())
            {
                v["state"] = overview::status(&inner).word().into();
            }
            v
        })
        .collect();
    // Their folder is not known: they are there whatever folder is asked about.
    chats.extend(record::unreadable(&hub.dir).into_iter().map(
        |(conversation, why)| json!({"conversation": conversation, "unreadable": why.code()}),
    ));
    json!({ "chats": chats })
}

/// Read every chat whose turn or engine a hostd that is gone left behind.
pub(super) fn sweep(hub: &Arc<Hub>) {
    let all = record::all(&hub.dir);
    super::delegate::sweep(hub, &all);
    for record in all {
        if let Some(dir) = record::dir(&hub.dir, &record.conversation) {
            // No client is left to finish them.
            crate::uploads::drop_unfinished(&dir, 0);
        }
        let left = record::dir(&hub.dir, &record.conversation)
            .is_some_and(|d| d.join("engine.pid").is_file() || journal::exists(&d));
        if record.running.is_some() || left {
            let _ = chat(hub, &record.conversation);
        }
    }
}

/// hostd is handing over or stopping: no more commands, and each chat ends its turn and its engine, all at once. Nothing
/// more is written by this daemon. With `leave`, an engine the keeper holds is left as it is: its turn goes on.
pub(super) async fn end_all(hub: &Hub, leave: bool) {
    hub.chat.hold(true);
    let chats: Vec<Arc<Chat>> = hub.chat.open.lock().drain().map(|(_, c)| c).collect();
    let mut ending = tokio::task::JoinSet::new();
    for chat in chats {
        let (engine, left) = {
            let mut inner = chat.inner.lock();
            inner.releasing = true;
            let engine = inner.take_engine();
            let left = leave && engine.as_ref().is_some_and(|e| e.journal().is_some());
            if !left {
                inner.cut(hub);
                if let Some(dir) = record::dir(&hub.dir, &inner.record.conversation) {
                    journal::remove(&dir);
                }
            }
            (engine, left)
        };
        match engine {
            Some(engine) if left => {
                ending.spawn(async move { engine.detach().await });
            }
            Some(engine) => {
                ending.spawn(engine.end(Duration::from_secs(2)));
            }
            None => {}
        }
    }
    ending.join_all().await;
}
