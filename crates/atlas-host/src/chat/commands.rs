//! What each `chat_*` command does.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Map, Value, json};

use super::adapter::{self, Adapter, AdapterRef};
use super::driver::{BYPASS, MANUAL, Message, Setting, uuid};
use super::error::{self, fail};
use super::pictures;
use super::record::{self, Record, SendState, Unreadable};
use super::session::{Bins, Chat, Inner, STOP_GRACE};
use super::terminal::{release, take_back};
use super::trust;
use super::{
    Answer, Cmd, QueueOp, aside, crewmate, delegate, feed, handoff, lifecycle, menu, midway,
    models, profile, sessions, upload,
};
use crate::server::Hub;
use atlas_core::progress::Failure;

/// The most of a conversation another engine is handed, in bytes.
const CARRY_MAX: usize = 60_000;

pub(super) type Answered = Result<Value, Failure>;

pub(super) fn bins(hub: &Hub) -> Arc<Bins> {
    if let Some(bins) = hub.chat.bins.lock().clone() {
        return bins;
    }
    let home = home(hub);
    Arc::new(move |agent: &str| {
        let command = adapter::of(&home, agent).and_then(|a| a.command().map(String::from));
        match command {
            Some(command) => atlas_core::login_env::which(&command)
                .ok_or_else(|| format!("{command} is not installed (not on PATH)")),
            None => crate::agents::launch::resolve_bin(agent),
        }
    })
}

pub(super) fn home(hub: &Hub) -> PathBuf {
    hub.chat.home.lock().clone().unwrap_or_else(|| {
        atlas_core::login_env::vars()
            .into_iter()
            .find(|(k, _)| k == "HOME" || k == "USERPROFILE")
            .map_or_else(std::env::temp_dir, |(_, v)| v.into())
    })
}

fn adapter_of(hub: &Hub, agent: &str) -> Result<AdapterRef, Failure> {
    adapter::of(&home(hub), agent).ok_or_else(|| {
        fail(
            error::UNKNOWN_ENGINE,
            json!({ "agent": agent }),
            "atlas chat models",
            format!("there is no chat for {agent}"),
        )
    })
}

fn unreadable(conversation: &str, why: &Unreadable) -> Failure {
    let args = json!({ "conversation": conversation });
    match why {
        Unreadable::Absent => error::unknown(conversation),
        Unreadable::Newer(version) => fail(
            error::RECORD_NEWER,
            args,
            "atlas update",
            format!("this chat was written by a newer Atlas (record version {version})"),
        ),
        Unreadable::Damaged(why) => fail(
            error::RECORD_UNREADABLE,
            args,
            &format!("atlas chat delete {conversation}"),
            format!("this chat's record cannot be read: {why}"),
        ),
    }
}

async fn picture(hub: &Arc<Hub>, conversation: &str, hash: String, thumb: bool) -> Answered {
    chat(hub, conversation)?;
    let dir = record::dir(&hub.dir, conversation).unwrap_or_default();
    // A thumbnail not made yet is made now, which waits for a decode.
    Ok(off_runtime(move || pictures::read(&dir, &hash, thumb)).await)
}

/// `f` on a thread that may block, so no other connection waits for it.
async fn off_runtime<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(f).await {
        Ok(done) => done,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// Refused for an engine that has no chat here or is not installed.
pub(super) fn startable(hub: &Hub, agent: &str) -> Result<(), Failure> {
    adapter_of(hub, agent)?;
    bins(hub)(agent).map_err(|why| error::missing(agent, &why))?;
    Ok(())
}

/// The chat of `conversation`, read from its record the first time.
pub(super) fn chat(hub: &Arc<Hub>, conversation: &str) -> Result<Arc<Chat>, Failure> {
    let mut open = hub.chat.open.lock();
    if let Some(chat) = open.get(conversation) {
        if chat.closing.load(Ordering::Acquire) {
            return Err(fail(
                error::BUSY,
                json!({ "conversation": conversation }),
                "atlas chat list",
                "this chat is being closed",
            ));
        }
        return Ok(chat.clone());
    }
    let record =
        record::read(&hub.dir, conversation).map_err(|why| unreadable(conversation, &why))?;
    let adapter = adapter_of(hub, &record.agent)?;
    let chat = Chat::new(hub, adapter, record, bins(hub));
    open.insert(conversation.to_string(), chat.clone());
    Ok(chat)
}

pub(super) fn summary(record: &Record) -> Value {
    let mut v = json!({
        "conversation": record.conversation, "agent": record.agent, "cwd": record.cwd,
        "session_id": record.session_id, "running": record.running.is_some(),
        "queued": record.queue.len(), "released": record.released, "updated_ms": record.updated_ms,
    });
    if let Some(title) = &record.title {
        v["title"] = title.clone().into();
    }
    v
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

pub(super) fn check_message(client_id: &str, text: &str, images: usize) -> Result<(), Failure> {
    if client_id.is_empty() || (text.trim().is_empty() && images == 0) {
        return Err(fail(
            error::EMPTY,
            json!({}),
            "atlas chat send <conversation> <text>",
            "a message needs a client id and a text or a picture",
        ));
    }
    Ok(())
}

pub(super) fn released(inner: &Inner) -> Result<(), Failure> {
    if inner.record.released || inner.releasing {
        let conversation = &inner.record.conversation;
        return Err(fail(
            error::RELEASED,
            json!({ "conversation": conversation }),
            &format!("atlas chat open {conversation}"),
            "a terminal has this session",
        ));
    }
    Ok(())
}

fn stop(hub: &Arc<Hub>, conversation: &str, origin: &str) -> Answered {
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        let running = inner.record.running.is_some();
        inner.stop(cx, Some(origin), out);
        Ok(json!({ "stopping": running }))
    })
}

/// The most of a paged `chat_since` reply's events, in bytes: a phone drops a line over 1 MiB.
const PAGE_BYTES: usize = 600 * 1024;

fn since(
    hub: &Arc<Hub>,
    conversation: &str,
    r#gen: u64,
    seq: u64,
    page: Option<(Option<u64>, Option<usize>)>,
) -> Answered {
    let chat = chat(hub, conversation)?;
    let inner = chat.inner.lock();
    let page = page.map(|(before, limit)| feed::Page {
        before,
        limit: limit.unwrap_or(usize::MAX).max(1),
        bytes: PAGE_BYTES,
    });
    Ok(inner.feed.since(r#gen, seq, page))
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

fn frames(hub: &Arc<Hub>, conversation: &str) -> Answered {
    let chat = chat(hub, conversation)?;
    let frames = chat.inner.lock().frames.read();
    Ok(json!({ "frames": frames }))
}

async fn listed(
    hub: &Arc<Hub>,
    cwds: Vec<PathBuf>,
    query: Option<String>,
    limit: Option<usize>,
) -> Answered {
    let hub = hub.clone();
    // It reads the heads of thousands of files the first time.
    off_runtime(move || Ok(sessions::list(&hub, &cwds, query.as_deref(), limit))).await
}

pub(super) async fn run(hub: &Arc<Hub>, cmd: Cmd, origin: &str) -> Answered {
    match cmd {
        Cmd::ChatList { cwd } => Ok(lifecycle::list(hub, cwd)),
        Cmd::ChatSessions { cwds, query, limit } => listed(hub, cwds, query, limit).await,
        Cmd::ChatCommands {
            conversation,
            agent,
        } => menu::answer(hub, conversation.as_deref(), agent),
        Cmd::ChatOpen {
            conversation,
            agent,
            cwd,
            session_id,
            peek,
            project,
            worktree,
        } => {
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
            open_blocking(hub, conversation, agent, cwd, session_id, peek, origin).await
        }
        Cmd::ChatTrust {
            dir,
            agent,
            digest,
            dry_run,
        } => trust_folder(hub, &dir, agent.as_deref(), digest.as_deref(), dry_run),
        Cmd::ChatSend {
            conversation,
            client_id,
            text,
            images,
        } => send(hub, &conversation, client_id, text, images),
        Cmd::ChatSteer {
            conversation,
            client_id,
            text,
            images,
        } => steer(hub, &conversation, client_id, text, images),
        Cmd::ChatTell {
            conversation,
            client_id,
            helper,
            text,
        } => midway::tell(hub, &conversation, [client_id, helper, text]).await,
        Cmd::ChatQueue { conversation, op } => queue(hub, &conversation, op),
        Cmd::ChatStop { conversation } => {
            let stopped = stop(hub, &conversation, origin)?;
            delegate::stop_helpers(hub, &conversation, origin);
            Ok(stopped)
        }
        Cmd::ChatAside {
            conversation,
            id,
            question,
            after,
        } => aside::ask(hub, &conversation, id, &question, after.as_deref()),
        Cmd::ChatAsideStop { conversation, id } => aside::stop(hub, &conversation, &id),
        Cmd::ChatAnswer {
            conversation,
            ask,
            answer,
        } => answer_card(hub, &conversation, &ask, &answer, origin),
        Cmd::ChatOptions {
            conversation,
            model,
            effort,
            mode,
        } => options(hub, &conversation, model, effort, mode),
        Cmd::ChatModels { refresh } => Ok(models::list(hub, refresh, &*bins(hub))),
        Cmd::ChatSwitch {
            conversation,
            agent,
            model,
            dry_run,
        } => switch(hub, &conversation, &agent, model, dry_run).await,
        Cmd::ChatDraft {
            conversation,
            text,
            images,
        } => upload::draft(hub, &conversation, text, images),
        Cmd::ChatSince {
            conversation,
            r#gen,
            seq,
            before,
            limit,
        } => {
            let paged = before.is_some() || limit.is_some() || origin.starts_with("phone:");
            since(
                hub,
                &conversation,
                r#gen,
                seq,
                paged.then_some((before, limit)),
            )
        }
        Cmd::ChatFilePut {
            conversation,
            upload,
            seq,
            data,
            last,
            name,
        } => upload::put_file(hub, &conversation, &upload, seq, &data, last, &name),
        Cmd::ChatDelegate { .. } => Err(fail(
            error::FORBIDDEN,
            json!({}),
            "atlas agent start <engine> <task>",
            "a helper is started by a client's own request",
        )),
        Cmd::ChatProfile {
            conversation,
            name,
            look,
            instructions,
        } => profile::set(hub, &conversation, name, look, instructions),
        Cmd::ChatToCrewmate {
            conversation,
            name,
            role,
            look,
            group,
        } => {
            let ask = crewmate::Request {
                name,
                role,
                look,
                group,
            };
            crewmate::make(hub, &conversation, ask, origin)
        }
        Cmd::ChatPicture {
            conversation,
            hash,
            thumb,
        } => picture(hub, &conversation, hash, thumb).await,
        Cmd::ChatPicturePut {
            conversation,
            upload,
            seq,
            data,
            last,
        } => upload::put(hub, &conversation, &upload, seq, &data, last),
        Cmd::ChatDebug { conversation } => frames(hub, &conversation),
        Cmd::ChatRelease {
            conversation,
            running,
        } => release(hub, &conversation, running).await,
        Cmd::ChatClose {
            conversation,
            delete,
        } => lifecycle::close(hub, &conversation, delete).await,
    }
}

/// [`open`] off the runtime: bringing a session in reads a whole file and writes the thread.
async fn open_blocking(
    hub: &Arc<Hub>,
    conversation: Option<String>,
    agent: Option<String>,
    cwd: Option<PathBuf>,
    session_id: Option<String>,
    peek: bool,
    origin: &str,
) -> Answered {
    let (hub, origin) = (hub.clone(), origin.to_string());
    off_runtime(move || open(&hub, conversation, agent, cwd, session_id, peek, &origin)).await
}

fn open(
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
    Ok(record.conversation)
}

/// The next step never closes a person's shell: there only the agent is quit, and the chat opened again.
pub(super) fn in_terminal(conversation: &str, session: &str, holder: handoff::Holder) -> Failure {
    let (next, why) = if holder.only_the_session {
        (
            format!("atlas term kill {}", holder.pty),
            "the session is open in a terminal of its own",
        )
    } else {
        (
            format!("atlas chat open {conversation}"),
            "the session is running in a terminal: quit the agent there first",
        )
    };
    fail(
        error::IN_TERMINAL,
        json!({ "pty": holder.pty, "session_id": session }),
        &next,
        why,
    )
}

/// Whether a turn of this chat may start: the folder is trusted (or the chat is in Bypass) and no terminal has the session.
pub(super) fn may_start(hub: &Hub, inner: &Inner) -> Result<(), Failure> {
    // Bypass asks leave for nothing, a folder's hooks and servers included.
    if !inner.bypasses() {
        trusted(hub, inner.adapter.as_ref(), &inner.record.cwd)?;
    }
    if let Some(session) = &inner.record.session_id
        && let Some(holder) = handoff::terminal_holding(hub, session)
    {
        return Err(in_terminal(&inner.record.conversation, session, holder));
    }
    Ok(())
}

/// The folder of a chat of `adapter` must be trusted before anything of it is started.
pub(super) fn trusted(hub: &Hub, adapter: &dyn Adapter, cwd: &Path) -> Result<(), Failure> {
    let listing = trust::list(&hub.dir, &[adapter], cwd, &home(hub));
    if listing.trusted {
        return Ok(());
    }
    // The folder of this chat, not the repository's root (its own hooks would stay untrusted), and the digest of the
    // list this failure shows.
    let next = format!(
        "{} --agent {} --digest {}",
        trust_command(&listing.folder),
        adapter.agent(),
        listing.digest
    );
    let mut args = json!(listing);
    args["engine"] = adapter.agent().into();
    args.as_object_mut().map(|a| a.remove("trusted"));
    Err(fail(
        error::NOT_TRUSTED,
        args,
        &next,
        "this folder is not trusted: it has hooks, servers or extensions an engine would run",
    ))
}

/// `atlas chat trust <folder>`, quoted as a shell takes it.
fn trust_command(folder: &Path) -> String {
    format!(
        "atlas chat trust {}",
        atlas_core::heavy::sh_quote(&folder.to_string_lossy())
    )
}

fn trust_folder(
    hub: &Hub,
    dir: &Path,
    agent: Option<&str>,
    digest: Option<&str>,
    dry_run: bool,
) -> Answered {
    if !dir.is_absolute() || !dir.is_dir() {
        return Err(fail(
            error::BAD_FOLDER,
            json!({ "cwd": dir }),
            "atlas chat trust <dir>",
            "the folder to trust must exist",
        ));
    }
    let chosen: Vec<AdapterRef> = match agent {
        Some(agent) => vec![adapter_of(hub, agent)?],
        None => adapter::ALL
            .iter()
            .cloned()
            .chain(adapter::acp(&home(hub)))
            .collect(),
    };
    let adapters: Vec<&dyn Adapter> = chosen.iter().map(AsRef::as_ref).collect();
    let mut listing = trust::list(&hub.dir, &adapters, dir, &home(hub));
    if !dry_run {
        // The yes is to what was shown, not to what is there by now.
        if digest.is_some_and(|d| d != listing.digest) {
            let mut args = json!(listing);
            args["engine"] = agent.into();
            return Err(fail(
                error::NOT_TRUSTED,
                args,
                &trust_command(&listing.folder),
                "what the folder would run changed since it was shown",
            ));
        }
        trust::grant(&hub.dir, &listing).map_err(|e| {
            fail(
                error::STORE,
                json!({}),
                "atlas doctor",
                format!("cannot keep the trust: {e}"),
            )
        })?;
        listing.trusted = true;
    }
    Ok(json!(listing))
}

fn send(
    hub: &Arc<Hub>,
    conversation: &str,
    client_id: String,
    text: String,
    images: Vec<super::Image>,
) -> Answered {
    check_message(&client_id, &text, images.len())?;
    let message = Message {
        client_id,
        text,
        images,
        about: None,
    };
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        released(inner)?;
        // Said twice, taken once; only one that never reached the engine goes again.
        if let Some(state) = inner.record.state_of(&message.client_id)
            && state != SendState::NotSent
        {
            return Ok(json!({"state": state.name()}));
        }
        // Before anything is kept: the client sends the same message again after the yes.
        may_start(cx.hub, inner)?;
        let message = upload::stored(cx.hub, inner, message)?;
        let draft = inner.record.draft.take();
        if inner.record.running.is_some() || !inner.record.queue.is_empty() {
            let ledger = inner.record.ledger.clone();
            inner.record.mark(&message.client_id, SendState::Accepted);
            inner.record.queue.push(message);
            if !inner.queue_changed(cx.hub) {
                inner.record.queue.pop();
                inner.record.ledger = ledger;
                inner.record.draft = draft;
                return Err(error::store(&inner.record.conversation));
            }
            return Ok(json!({"state": "accepted", "queued": true}));
        }
        let id = message.client_id.clone();
        if let Err(failure) = inner.start_turn(cx, message, out) {
            inner.record.draft = draft;
            return Err(failure);
        }
        let state = inner.record.state_of(&id).unwrap_or(SendState::Accepted);
        Ok(json!({"state": state.name(), "queued": false}))
    })
}

fn steer(
    hub: &Arc<Hub>,
    conversation: &str,
    client_id: String,
    text: String,
    images: Vec<super::Image>,
) -> Answered {
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        released(inner)?;
        if !inner.adapter.capabilities().steer {
            return Err(error::unsupported(&inner.record.agent, "steer"));
        }
        let queued = inner.record.queue.iter().any(|m| m.client_id == client_id);
        // Said twice, taken once.
        if (!queued || inner.steering.contains(&client_id))
            && let Some(state) = inner.record.state_of(&client_id)
            && state != SendState::NotSent
        {
            return Ok(json!({"state": state.name()}));
        }
        let no_turn = |agent: &str| {
            fail(
                error::UNSUPPORTED,
                json!({"agent": agent, "what": "steer"}),
                "atlas chat send",
                "there is no running turn to add to",
            )
        };
        if inner.record.running.is_none() {
            return Err(no_turn(&inner.record.agent));
        }
        if !queued {
            check_message(&client_id, &text, images.len())?;
            let message = Message {
                client_id: client_id.clone(),
                text,
                images,
                about: None,
            };
            let message = upload::stored(cx.hub, inner, message)?;
            inner.record.queue.push(message);
        }
        let taken = inner.steer(cx.hub, &client_id, out);
        if !matches!(taken, Ok(true)) {
            if !queued {
                inner.record.queue.retain(|m| m.client_id != client_id);
                inner.record.ledger.retain(|(id, _)| *id != client_id);
                inner.save(cx.hub);
            }
            return Err(taken.err().unwrap_or_else(|| no_turn(&inner.record.agent)));
        }
        inner.queue_changed(cx.hub);
        Ok(json!({"state": "accepted"}))
    })
}

fn queue(hub: &Arc<Hub>, conversation: &str, op: QueueOp) -> Answered {
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        let at = |inner: &Inner, id: &str| {
            inner
                .record
                .queue
                .iter()
                .position(|m| m.client_id == id)
                .ok_or_else(|| {
                    fail(
                        error::NOT_QUEUED,
                        json!({ "client_id": id }),
                        "atlas chat queue <conversation>",
                        "that message is not waiting",
                    )
                })
        };
        if let QueueOp::Edit { client_id, .. }
        | QueueOp::Move { client_id, .. }
        | QueueOp::Remove { client_id } = &op
            && inner.steering.contains(client_id)
        {
            return Err(fail(
                error::NOT_QUEUED,
                json!({ "client_id": client_id }),
                "atlas chat open <conversation>",
                "that message is on its way to the running turn",
            ));
        }
        let before = (
            inner.record.queue.clone(),
            inner.record.paused,
            inner.record.ledger.clone(),
        );
        let resume = matches!(op, QueueOp::Resume);
        let mut removed = None;
        match op {
            QueueOp::Edit { client_id, text } => {
                let i = at(inner, &client_id)?;
                inner.record.queue[i].text = text;
            }
            QueueOp::Move { client_id, to } => {
                let i = at(inner, &client_id)?;
                let m = inner.record.queue.remove(i);
                let to = to.min(inner.record.queue.len());
                inner.record.queue.insert(to, m);
            }
            QueueOp::Remove { client_id } => {
                let i = at(inner, &client_id)?;
                inner.record.queue.remove(i);
                // Never sent: the same id may be used again.
                inner.record.mark(&client_id, SendState::NotSent);
                removed = Some(client_id);
            }
            QueueOp::Resume => {
                released(inner)?;
                inner.record.paused = false;
                if inner.record.running.is_none() && !inner.record.queue.is_empty() {
                    may_start(cx.hub, inner)?;
                    let next = inner.record.queue.remove(0);
                    if let Err(failure) = inner.start_turn(cx, next.clone(), out) {
                        inner.record.queue.insert(0, next);
                        inner.record.paused = true;
                        return Err(failure);
                    }
                }
            }
        }
        // A resumed turn saved itself.
        if !inner.queue_changed(cx.hub) && !resume {
            (inner.record.queue, inner.record.paused, inner.record.ledger) = before;
            inner.queue_changed(cx.hub);
            return Err(error::store(&inner.record.conversation));
        }
        if let Some(client_id) = removed {
            inner.mark(cx.hub, &client_id, SendState::NotSent);
        }
        Ok(inner.queue_value())
    })
}

fn answer_card(
    hub: &Arc<Hub>,
    conversation: &str,
    ask: &str,
    answer: &Answer,
    by: &str,
) -> Answered {
    // Nothing said is not a yes, and not a no the thread may call a yes.
    if !answer.cancel && answer.allow.is_none() && answer.answers.is_empty() {
        return Err(fail(
            error::BAD_ANSWER,
            json!({ "ask": ask }),
            "atlas chat answer <conversation> <ask> --allow",
            "an answer says allow, deny, the chosen options or cancel",
        ));
    }
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        if inner.answer(cx.hub, ask, answer, by, out) {
            Ok(json!({}))
        } else {
            Err(fail(
                error::ASK_GONE,
                json!({ "ask": ask }),
                "atlas chat open <conversation>",
                "that card no longer waits",
            ))
        }
    })
}

fn options(
    hub: &Arc<Hub>,
    conversation: &str,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
) -> Answered {
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        let can = inner.adapter.capabilities();
        for (what, value, able, name) in [
            (Setting::Model, model, can.models, "switch models"),
            (Setting::Effort, effort, can.effort, "set the effort"),
            (Setting::Mode, mode, can.modes, "switch the permission mode"),
        ] {
            let Some(value) = value else { continue };
            let known = what != Setting::Mode || inner.modes().contains(&value);
            if !able || !known || !inner.set(what, &value, out) {
                return Err(error::unsupported(&inner.record.agent, name));
            }
            match what {
                Setting::Model => inner.record.model = Some(value),
                Setting::Effort => inner.record.effort = Some(value),
                Setting::Mode => inner.record.mode = Some(value),
            }
            inner.save(cx.hub);
        }
        if inner.bypasses() {
            inner.allow_waiting(cx.hub, out);
        }
        Ok(json!({"options": inner.options_value(), "capabilities": inner.adapter.capabilities()}))
    })
}

/// The newest of `words` that fit in `max` bytes, each with who said it, and how many were left out.
pub(super) fn newest(words: &[(bool, String)], max: usize) -> (String, usize) {
    let mut kept = Vec::new();
    let mut size = 0;
    for (person, text) in words.iter().rev() {
        size += text.len() + 16;
        if size > max {
            break;
        }
        kept.push(format!(
            "{}: {text}",
            if *person { "User" } else { "Assistant" }
        ));
    }
    kept.reverse();
    (kept.join("\n\n"), words.len() - kept.len())
}

/// The conversation as another engine is handed it.
pub(super) fn carried(words: &[(bool, String)]) -> (String, usize) {
    let (kept, dropped) = newest(words, CARRY_MAX);
    let carry = format!(
        "This conversation continues from another coding agent. What was said so far:\n\n{kept}\n\nThe user's next message follows."
    );
    (carry, dropped)
}

async fn switch(
    hub: &Arc<Hub>,
    conversation: &str,
    agent: &str,
    model: Option<String>,
    dry_run: bool,
) -> Answered {
    let adapter = adapter_of(hub, agent)?;
    bins(hub)(agent).map_err(|why| error::missing(agent, &why))?;
    let chat = chat(hub, conversation)?;
    let (answer, old) = chat.with(hub, |inner, cx, _| {
        released(inner)?;
        if inner.record.agent == agent {
            return Err(error::unsupported(
                agent,
                "switch to the engine it already is",
            ));
        }
        if inner.record.running.is_some() {
            return Err(fail(
                error::BUSY,
                json!({ "conversation": conversation }),
                &format!("atlas chat stop {conversation}"),
                "a turn is running",
            ));
        }
        let words = inner.feed.words();
        let (carry, dropped) = carried(&words);
        let answer = json!({"from": inner.record.agent, "to": agent,
                            "carried": words.len() - dropped, "dropped": dropped});
        if dry_run {
            return Ok((answer, None));
        }
        let before = (inner.record.clone(), inner.adapter.clone());
        let from = std::mem::replace(&mut inner.record.agent, agent.into());
        if let Some(session) = inner.record.session_id.take() {
            inner.record.previous.push((from.clone(), session));
        }
        inner.record.session_id = adapter.mints_session().then(uuid);
        inner.record.resumable = false;
        inner.record.imported = 0;
        inner.record.model = model;
        inner.record.effort = None;
        // The modes every engine has go along; the others are the old engine's own.
        inner.record.mode = inner
            .record
            .mode
            .take()
            .filter(|m| [MANUAL, BYPASS].contains(&m.as_str()));
        inner.record.carry = (!words.is_empty()).then_some(carry);
        inner.change_engine(cx.hub, adapter.clone());
        if !inner.save(cx.hub) {
            inner.record = before.0;
            inner.change_engine(cx.hub, before.1);
            return Err(error::store(conversation));
        }
        let old = inner.take_engine();
        let (carried, dropped) = ((words.len() - dropped).to_string(), dropped.to_string());
        inner.say(
            cx.hub,
            "engine_switched",
            &[
                ("from", &from),
                ("to", agent),
                ("carried", &carried),
                ("dropped", &dropped),
            ],
            Map::new(),
        );
        Ok((answer, old))
    })?;
    if let Some(engine) = old {
        engine.end(STOP_GRACE).await;
    }
    Ok(answer)
}
