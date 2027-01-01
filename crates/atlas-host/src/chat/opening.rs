//! `chat_open`: a new chat or one there is, in a folder named by path or by registry ids, and what a client is shown.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::commands::{Answered, adapter_of, chat, home, off_runtime, summary};
use super::driver::{BYPASS, uuid};
use super::error::{self, fail};
use super::record::{self, Record};
use super::session::Inner;
use super::terminal::take_back;
use super::{Cmd, aside, feed, handoff, overview, sessions};
use crate::server::Hub;
use atlas_core::progress::Failure;

/// `chat_open`, off the runtime: bringing a session in reads a whole file and writes the thread.
pub(super) async fn command(hub: &Arc<Hub>, cmd: Cmd, origin: &str) -> Answered {
    let Cmd::ChatOpen {
        conversation,
        agent,
        cwd,
        session_id,
        peek,
        project,
        worktree,
    } = cmd
    else {
        unreachable!("`run` sends only `chat_open` here");
    };
    let cwd = match project {
        Some(project) if cwd.is_none() && conversation.is_none() => {
            Some(folder_of(hub, &project, worktree.as_deref()).await?)
        }
        Some(_) => {
            return Err(bad_project(
                "say the chat, a folder or a project, one of them",
            ));
        }
        None => cwd,
    };
    let (hub, origin) = (hub.clone(), origin.to_string());
    off_runtime(move || opened(&hub, conversation, agent, cwd, session_id, peek, &origin)).await
}

fn opened(
    hub: &Arc<Hub>,
    conversation: Option<String>,
    agent: Option<String>,
    cwd: Option<PathBuf>,
    session_id: Option<String>,
    peek: bool,
    origin: &str,
) -> Answered {
    let conversation = match conversation {
        Some(id) => id,
        None => create(hub, agent, cwd, session_id, origin)?,
    };
    let chat = chat(hub, &conversation)?;
    let mut view = chat.with(hub, |inner, cx, _| {
        if !peek {
            // The person stays: a release still waiting for the turn is over.
            if std::mem::take(&mut inner.releasing) {
                cx.chat.ended.send_modify(|n| *n += 1);
            }
            take_back(cx.hub, inner)?;
        }
        Ok::<_, Failure>(view(inner))
    })?;
    family(hub, &mut view, &conversation);
    Ok(view)
}

pub(super) fn create(
    hub: &Hub,
    agent: Option<String>,
    cwd: Option<PathBuf>,
    session_id: Option<String>,
    origin: &str,
) -> Result<String, Failure> {
    let agent = agent.unwrap_or_default();
    let adapter = adapter_of(hub, &agent)?;
    // It ends up in a command line.
    if session_id.as_ref().is_some_and(|s| {
        s.is_empty()
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || s.starts_with('-')
    }) {
        return Err(fail(
            error::BAD_SESSION,
            json!({}),
            "atlas chat open --agent <agent> --cwd <folder>",
            "that is no session id",
        ));
    }
    // Where the session began is where its engine finds it again, whatever folder the client is in.
    let began = session_id
        .as_deref()
        .and_then(|id| handoff::session_file(&home(hub), &agent, id))
        .and_then(|file| sessions::head(&file))
        .map(|head| head.cwd)
        .filter(|cwd| cwd.is_absolute() && cwd.is_dir());
    let cwd = began.or(cwd).unwrap_or_default();
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err(fail(
            error::BAD_FOLDER,
            json!({ "cwd": cwd }),
            "atlas chat open --agent <agent> --cwd <folder>",
            "the folder of a chat must exist",
        ));
    }
    if let Some(session) = &session_id
        && let Some(found) = record::all(&hub.dir)
            .into_iter()
            .find(|r| r.agent == agent && r.session_id.as_deref() == Some(session))
    {
        return Ok(found.conversation);
    }
    if record::full(&hub.dir) {
        return Err(fail(
            error::TOO_MANY,
            json!({}),
            "atlas chat delete <conversation>",
            "this host holds as many chats as it keeps: delete one first",
        ));
    }
    let resumable = session_id.is_some();
    // A new chat goes on with what the person last chose for this engine, whatever the project.
    let mut before = record::all(&hub.dir);
    before.retain(|r| r.agent == agent);
    before.sort_unstable_by_key(|r| std::cmp::Reverse(r.updated_ms));
    // Each by itself: a chat an agent opened chose nothing.
    let last = |of: fn(&Record) -> &Option<String>| before.iter().find_map(|r| of(r).clone());
    let record = Record {
        model: last(|r| &r.model),
        effort: last(|r| &r.effort),
        // The mode is a person's word: an agent does not open a chat that is let do more than it is.
        mode: last(|r| &r.mode)
            .filter(|_| !origin.starts_with("agent:"))
            // A phone without `approve` must not open a chat that asks nothing.
            .filter(|m| !(origin.starts_with("phone:") && m == BYPASS)),
        conversation: crate::paths::new_id(),
        agent,
        cwd,
        session_id: session_id.or_else(|| adapter.mints_session().then(uuid)),
        resumable,
        // A session from elsewhere is read in as if a terminal had had it.
        released: resumable,
        updated_ms: feed::now().as_millis() as u64,
        ..Record::default()
    };
    record::save(&hub.dir, &record).map_err(|e| {
        fail(
            error::STORE,
            json!({}),
            "atlas doctor",
            format!("cannot keep the chat: {e}"),
        )
    })?;
    overview::changed(hub, &record.conversation, "new");
    Ok(record.conversation)
}

fn bad_project(why: &str) -> Failure {
    fail(
        error::BAD_FOLDER,
        json!({}),
        "atlas chat open --agent <agent> --cwd <folder>",
        why.to_string(),
    )
}

/// The folder of a project, or of one of its worktrees, by the registry's ids.
async fn folder_of(hub: &Hub, project: &str, worktree: Option<&str>) -> Result<PathBuf, Failure> {
    let dir = hub.data_dir();
    match worktree.filter(|w| !w.is_empty()) {
        Some(w) => {
            let listed = atlas_work::worktrees::local::list(dir, project)
                .await
                .map_err(|e| bad_project(&e))?;
            let here = listed["worktrees"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["id"] == w));
            if !here {
                return Err(bad_project("that worktree is not of this project"));
            }
            atlas_work::worktrees::local::dir_of(dir, w).map_err(|e| bad_project(&e))
        }
        None => crate::projects::root_of(dir, project).map_err(|e| bad_project(&e)),
    }
}

/// `parent` and `children` of a chat's view, as `agents_overview` names them.
fn family(hub: &Hub, view: &mut Value, conversation: &str) {
    let key = crate::mail::chat_key(conversation);
    let children: Vec<String> = record::all(&hub.dir)
        .into_iter()
        .filter(|r| r.delegation.as_ref().is_some_and(|d| d.parent == key))
        .map(|r| crate::mail::chat_key(&r.conversation))
        .collect();
    if !children.is_empty() {
        view["children"] = children.into();
    }
}

fn view(inner: &Inner) -> Value {
    let mut v = summary(&inner.record);
    if let Some(p) = &inner.record.profile {
        v["profile"] = p.wire();
    }
    if let Some(d) = &inner.record.delegation {
        v["parent"] = crate::agents::serve::row_id(&d.parent).into();
    }
    v["capabilities"] = json!(inner.adapter.capabilities());
    v["options"] = inner.options_value();
    v["queue"] = inner.queue_value();
    v["draft"] = json!(inner.record.draft);
    v["asides"] = aside::view(inner);
    v["asks"] = inner
        .asks
        .iter()
        .map(|(id, a)| {
            let mut card = a.show.clone();
            card["id"] = id.clone().into();
            card["tool"] = a.tool.clone().into();
            card["kind"] = if a.question { "question" } else { "approval" }.into();
            card
        })
        .collect();
    v
}
