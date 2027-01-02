//! What an agent's connection may not do to another agent, on the older roads that put words into one.

use crate::chat::origin::{From, Role, Shown};
use std::sync::Arc;

use atlas_core::progress::Failure;
use serde_json::Value;

use super::send::{may_write, put, sender};
use super::who::{self, Agent};
use super::{Caller, Put, caller, deliver, directory, person_only};
use crate::chat::QueueOp;
use crate::protocol::HostCmd;
use crate::server::Hub;

/// What an agent's connection may not do to another agent, checked before the command runs. `Some`: this is its answer.
/// Commands of a person pass untouched.
pub(crate) async fn guard(
    hub: &Arc<Hub>,
    conn: u64,
    cmd: &mut HostCmd,
) -> Option<Result<Value, Failure>> {
    use crate::chat::Cmd as C;
    let concerns = matches!(
        cmd,
        HostCmd::PtyWrite { .. }
            | HostCmd::PtyAttachRaw { .. }
            | HostCmd::PtyCreate(_)
            | HostCmd::AgentSend { .. }
            | HostCmd::AgentInterrupt { .. }
            | HostCmd::AgentApprove { .. }
            | HostCmd::AgentApproveVoice { .. }
            | HostCmd::AgentApprovalInput { .. }
            | HostCmd::Chat(_)
    );
    if !concerns {
        return None;
    }
    let who = caller(hub, conn).await;
    let agent = match &who {
        Caller::Person => return None,
        Caller::Agent(a) => Some(a.clone()),
        Caller::Unknown => None,
    };
    if matches!(cmd, HostCmd::Chat(_)) {
        hub.chat.name_agent(conn);
    }
    // Whom hostd cannot tell writes to nobody. The hostd an agent started for its own tests is all that agent's.
    if agent.is_none() && !own_instance() {
        match cmd {
            HostCmd::PtyWrite { pty, .. } | HostCmd::PtyAttachRaw { pty, .. } => {
                return Some(Err(crate::agent_input::refused(pty, "unknown").into()));
            }
            HostCmd::Chat(
                C::ChatSend { .. }
                | C::ChatSteer { .. }
                | C::ChatTell { .. }
                | C::ChatAside { .. }
                | C::ChatQueue {
                    op: QueueOp::Remove { .. },
                    ..
                },
            ) => return Some(Err(unproven())),
            _ => {}
        }
    }
    match cmd {
        HostCmd::PtyCreate(req) => {
            // What is typed in a terminal an agent made is an agent's.
            req.env.entry("ATLAS_AGENT".into()).or_insert("1".into());
            None
        }
        HostCmd::AgentInterrupt { .. } => person_only(&who).err().map(Err),
        // A card, not a message: refused as answering one is, which every screen has words for.
        HostCmd::AgentApprove { .. }
        | HostCmd::AgentApproveVoice { .. }
        | HostCmd::AgentApprovalInput { .. } => person_only(&who)
            .err()
            .map(|_| Err(crate::crew::approval::refusal("answer a call").into())),
        HostCmd::AgentSend { pane, text, .. } => {
            Some(agent_send(hub.clone(), who, pane.clone(), text.clone()).await)
        }
        // A proven agent's writes are checked as an agent's, whatever it says of itself.
        HostCmd::PtyWrite {
            pty, from_agent, ..
        } => {
            let a = agent?;
            *from_agent = Some(a.pty.clone().unwrap_or_else(|| a.key.clone()));
            may_type(hub, &a, pty).map(Err)
        }
        // Raw bytes are keys: no rule of text can judge them.
        HostCmd::PtyAttachRaw { pty, .. } => {
            agent?;
            Some(Err(crate::agent_input::refused(pty, "control_keys").into()))
        }
        HostCmd::Chat(chat) => may_chat(hub, &agent?, chat).map(Err),
        _ => None,
    }
}

/// Why the agent `a` may not do `cmd` to a chat; what it says in one is marked as its own.
fn may_chat(hub: &Arc<Hub>, a: &Agent, cmd: &mut crate::chat::Cmd) -> Option<Failure> {
    use crate::chat::Cmd as C;
    match cmd {
        // A message that waits is moved into the turn only by who wrote it.
        C::ChatSteer {
            conversation,
            client_id,
            text,
            shown,
            ..
        } => not_its_own(hub, a, conversation, client_id)
            .or_else(|| may_say(hub, a, conversation, text, shown)),
        C::ChatSend {
            conversation,
            text,
            shown,
            ..
        }
        | C::ChatTell {
            conversation,
            text,
            shown,
            ..
        } => may_say(hub, a, conversation, text, shown),
        C::ChatAside { conversation, .. } => may_reach(hub, a, conversation).err(),
        C::ChatQueue {
            conversation,
            op: QueueOp::Remove { client_id },
        } => not_its_own(hub, a, conversation, client_id),
        _ => None,
    }
}

/// The hostd of an instance an agent started to test with (`atlas desktop --agent`): nothing of a person's is there.
fn own_instance() -> bool {
    std::env::var_os("HOME")
        .is_some_and(|h| atlas_core::agents::agent_instance_home(std::path::Path::new(&h)))
}

/// `agent_send` into a pane is a message like any other: the same proof, rules and record.
async fn agent_send(
    hub: Arc<Hub>,
    who: Caller,
    pane: String,
    text: String,
) -> Result<Value, Failure> {
    tokio::task::spawn_blocking(move || {
        let from = sender(&hub, &who)?;
        let to = hub.mail.with(&hub, |store| {
            directory::rows(&hub, store, None)
                .into_iter()
                .find(|r| r.pane.as_deref() == Some(&pane))
                .map(|r| r.name)
        });
        let message = Put {
            to: Some(to.unwrap_or(pane)),
            text,
            ..Default::default()
        };
        put(&hub, from, message)
    })
    .await
    .unwrap_or_else(|e| Err(Failure::from(e.to_string())))
}

/// The refusal of an agent hostd cannot put a name to.
fn unproven() -> Failure {
    crate::chat::error::fail(
        crate::chat::error::FORBIDDEN,
        serde_json::json!({}),
        "atlas agent ls",
        "Atlas cannot tell which agent this is: it cannot write to a chat",
    )
}

/// Why the agent `a` may not touch the queued message `client_id`: someone else wrote it.
fn not_its_own(hub: &Arc<Hub>, a: &Agent, conversation: &str, client_id: &str) -> Option<Failure> {
    let from = crate::chat::queued_from(hub, conversation, client_id)?;
    let mine = hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, Some(a));
        rows.into_iter().find(|r| r.key == a.key).map(|r| r.name)
    });
    (from.is_none() || from != mine).then(|| {
        crate::chat::error::fail(
            crate::chat::error::FORBIDDEN,
            serde_json::json!({}),
            "atlas chat open <conversation>",
            "that message is not yours: an agent takes out only what it wrote",
        )
    })
}

/// Why the agent `a` may not type into `pty`, when another agent is there.
fn may_type(hub: &Arc<Hub>, a: &Agent, pty: &str) -> Option<Failure> {
    let pane = hub.get(pty).ok()?.meta.scope.pane_key.clone()?;
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, Some(a));
        let Some(me) = rows.iter().find(|r| r.key == a.key) else {
            return Some(crate::agent_input::refused(pty, "unknown").into());
        };
        let to = rows
            .iter()
            .find(|r| r.pane.as_deref() == Some(&pane) && r.key != a.key)?;
        may_write(store, me, to).err()?;
        let reason = if store.quiet { "quiet" } else { "more_power" };
        Some(crate::agent_input::refused(pty, reason).into())
    })
}

/// The agent `a`'s name and level, when it may put something to the chat `conversation`.
fn may_reach(hub: &Arc<Hub>, a: &Agent, conversation: &str) -> Result<(String, u8), Failure> {
    let key = who::chat_key(conversation);
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, Some(a));
        let me = rows.iter().find(|r| r.key == a.key).ok_or_else(unproven)?;
        // A chat out of the list is as much a chat; one that is not there says so itself.
        let to = rows.iter().find(|r| r.key == key).cloned();
        if let Some(to) = to.or_else(|| directory::chat_row(hub, store, conversation)) {
            may_write(store, me, &to)?;
        }
        Ok((me.name.clone(), me.level))
    })
}

/// Words of the agent `a` for a chat: refused by the same rules, else said to be another agent's.
fn may_say(
    hub: &Arc<Hub>,
    a: &Agent,
    conversation: &str,
    text: &mut String,
    shown: &mut Option<Box<Shown>>,
) -> Option<Failure> {
    let (name, level) = match may_reach(hub, a, conversation) {
        Ok(me) => me,
        Err(refused) => return Some(refused),
    };
    crate::chat::delegate::asked(hub, &a.key, conversation);
    // Pictures with no words are the agent's too. A steer of what waits carries neither.
    *shown = Some(Box::new(Shown {
        text: text.clone(),
        from: Some(From::new(Role::Agent, &name)),
        level: Some(level),
    }));
    if !text.is_empty() {
        *text = deliver::envelope_of(&name, text);
    }
    None
}
