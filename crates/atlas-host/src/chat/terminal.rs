//! A chat's session going to a terminal and coming back: the release, what was said there, the take-back.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::commands::{Answered, bins, chat, home, in_terminal, released};
use super::error::{self, fail};
use super::feed::Feed;
use super::record::Record;
use super::session::{Chat, Inner};
use super::{Running, handoff};
use crate::crew::run_events::RunEvent;
use crate::server::Hub;
use atlas_core::progress::Failure;

/// The session comes back from a terminal: no one else may hold it, and what was said there joins the thread.
pub(super) fn take_back(hub: &Hub, inner: &mut Inner) -> Result<(), Failure> {
    if !inner.record.released {
        return Ok(());
    }
    let Some(session) = inner.record.session_id.clone() else {
        inner.record.released = false;
        inner.save(hub);
        return Ok(());
    };
    if let Some(holder) = handoff::terminal_holding(hub, &session) {
        return Err(in_terminal(&inner.record.conversation, &session, holder));
    }
    let file = session_file(hub, &inner.record);
    if let Some(file) = file {
        inner.record.resumable = true;
        let items = handoff::items(&file);
        import(hub, inner, &session, &items)
            .map_err(|_| error::store(&inner.record.conversation))?;
        inner.record.imported = items.len();
    }
    inner.record.released = false;
    inner.save(hub);
    Ok(())
}

fn session_file(hub: &Hub, record: &Record) -> Option<PathBuf> {
    let session = record.session_id.as_deref()?;
    handoff::session_file(&home(hub), &record.agent, session)
}

/// The items of the engine's history the thread does not have yet, as turns.
/// One flushed write for all of them, so a long session is in at once and a crash leaves all or none; the lines say
/// how far the session was read, for a crash before the record says it.
fn import(hub: &Hub, inner: &mut Inner, session: &str, items: &[Value]) -> std::io::Result<()> {
    let from = inner
        .record
        .imported
        .max(inner.feed.imported(session))
        .min(items.len());
    if from == items.len() {
        return Ok(());
    }
    let mark = json!({"session": session, "upto": items.len()});
    inner
        .feed
        .batch(hub, |feed| turns(hub, feed, session, items, from, &mark))
}

fn turns(hub: &Hub, feed: &mut Feed, session: &str, items: &[Value], from: usize, mark: &Value) {
    // In a batch nothing is written until the end, which is where a failure shows.
    let mut emit = |turn: &str, event: RunEvent, mut extra: Map<String, Value>| {
        extra.insert("import".into(), mark.clone());
        let _ = feed.emit(hub, turn, &event, extra);
    };
    let mut turn = String::new();
    for (at, item) in items.iter().enumerate().skip(from) {
        let text = item["text"].as_str().unwrap_or_default();
        let last = items.get(at + 1).is_none_or(|n| n["kind"] == "user");
        // The session is in it: after a switch the next one's turns are other turns.
        let id = format!("h{session}-{at}");
        match item["kind"].as_str() {
            Some("user") => {
                turn = id;
                let mut prompt = Map::new();
                prompt.insert("prompt".into(), json!({"client_id": turn, "text": text}));
                prompt.insert("terminal".into(), true.into());
                emit(
                    &turn,
                    RunEvent::Phase {
                        phase: "running",
                        on: None,
                    },
                    prompt,
                );
            }
            Some("assistant") => emit(
                &turn,
                RunEvent::Message {
                    id,
                    text: text.into(),
                    truncated: false,
                    last,
                    parent: None,
                },
                Map::new(),
            ),
            Some("tool") => emit(
                &turn,
                RunEvent::ToolEnded {
                    call_id: item["id"].as_str().unwrap_or(&id).into(),
                    tool: item["name"].as_str().unwrap_or("tool").into(),
                    ok: match item["status"].as_str() {
                        Some("ok") => Some(true),
                        Some("error") => Some(false),
                        _ => None,
                    },
                    duration_ms: None,
                    summary: item["detail"].as_str().map(Into::into),
                    parent: None,
                    files: Vec::new(),
                },
                Map::new(),
            ),
            _ => {}
        }
        if last && !turn.is_empty() {
            let done = RunEvent::Phase {
                phase: "done",
                on: None,
            };
            emit(&turn, done, Map::new());
        }
    }
}

/// Wait until no turn runs.
async fn idle(chat: &Chat) {
    let mut ended = chat.ended.subscribe();
    while {
        let inner = chat.inner.lock();
        inner.releasing && inner.record.running.is_some()
    } {
        if ended.changed().await.is_err() {
            return;
        }
    }
}

pub(super) async fn release(
    hub: &Arc<Hub>,
    conversation: &str,
    running: Option<Running>,
) -> Answered {
    let chat = chat(hub, conversation)?;
    chat.with(hub, |inner, cx, out| {
        released(inner)?;
        if !inner.adapter.capabilities().terminal {
            return Err(error::unsupported(
                &inner.record.agent,
                "move to a terminal",
            ));
        }
        if inner.record.running.is_some() {
            match running {
                None => {
                    return Err(fail(
                        error::BUSY,
                        json!({ "conversation": conversation }),
                        &format!("atlas chat open {conversation} --terminal --wait"),
                        "a turn is running: wait for it or stop it",
                    ));
                }
                Some(Running::Stop) => inner.stop(cx, None, out),
                Some(Running::Wait) => {}
            }
        }
        inner.releasing = true;
        Ok(())
    })?;
    idle(&chat).await;
    let cancelled = || {
        fail(
            error::RELEASE_CANCELLED,
            json!({ "conversation": conversation }),
            &format!("atlas chat open {conversation}"),
            "the move to a terminal was cancelled",
        )
    };
    let engine = chat.with(hub, |inner, _, _| {
        if !inner.releasing {
            return Err(cancelled());
        }
        Ok(inner.take_engine())
    })?;
    if let Some(engine) = engine {
        engine.end(Duration::from_secs(5)).await;
    }
    chat.with(hub, |inner, cx, _| {
        if !std::mem::take(&mut inner.releasing) {
            return Err(cancelled());
        }
        let program = bins(cx.hub)(&inner.record.agent)
            .map_err(|why| error::missing(&inner.record.agent, &why))?;
        inner.record.released = true;
        if !inner.record.queue.is_empty() {
            inner.record.paused = true;
            inner.queue_changed(cx.hub);
        }
        // What the thread has: the terminal's turns are read from here on.
        inner.record.imported =
            session_file(cx.hub, &inner.record).map_or(0, |f| handoff::items(&f).len());
        inner.save(cx.hub);
        let argv = match &inner.record.session_id {
            Some(session) if inner.record.resumable => {
                handoff::resume_argv(&inner.record.agent, &program, session)
            }
            // Nothing was ever said: the terminal starts that very session.
            Some(session) if inner.adapter.mints_session() => vec![
                program.to_string_lossy().into_owned(),
                "--session-id".into(),
                session.clone(),
            ],
            _ => vec![program.to_string_lossy().into_owned()],
        };
        Ok(json!({"argv": argv, "cwd": inner.record.cwd, "session_id": inner.record.session_id}))
    })
}
