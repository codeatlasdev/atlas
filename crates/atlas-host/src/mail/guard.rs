//! What an agent's connection may not do to another agent, on the older roads that put words into one.

use crate::chat::origin::{From, Role, Shown};
use std::sync::Arc;

use atlas_core::progress::Failure;
use serde_json::Value;

use super::send::{may_write, put, sender};
use super::who::{self, Agent};
use super::{Caller, Put, caller, deliver, directory, person_only};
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
            HostCmd::Chat(C::ChatSend { .. } | C::ChatSteer { .. } | C::ChatTell { .. }) => {
                return Some(Err(crate::chat::error::fail(
                    crate::chat::error::FORBIDDEN,
                    serde_json::json!({}),
                    "atlas agent ls",
                    "Atlas cannot tell which agent this is: it cannot write to a chat",
                )));
            }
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
        HostCmd::Chat(
            C::ChatSend {
                conversation,
                text,
                shown,
                ..
            }
            | C::ChatSteer {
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
            },
        ) => may_say(hub, &agent?, conversation, text, shown).map(Err),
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

/// Why the agent `a` may not type into `pty`, when another agent is there.
fn may_type(hub: &Arc<Hub>, a: &Agent, pty: &str) -> Option<Failure> {
    let pane = hub.get(pty).ok()?.meta.scope.pane_key.clone()?;
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, Some(a));
        let me = rows.iter().find(|r| r.key == a.key)?;
        let to = rows
            .iter()
            .find(|r| r.pane.as_deref() == Some(&pane) && r.key != a.key)?;
        may_write(store, me, to).err()?;
        let reason = if store.quiet { "quiet" } else { "more_power" };
        Some(crate::agent_input::refused(pty, reason).into())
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
    let key = who::chat_key(conversation);
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, Some(a));
        let me = rows.iter().find(|r| r.key == a.key)?;
        let to = rows.iter().find(|r| r.key == key)?;
        if let Err(refused) = may_write(store, me, to) {
            return Some(refused);
        }
        crate::chat::delegate::asked(hub, &a.key, conversation);
        if !text.is_empty() {
            *shown = Some(Box::new(Shown {
                text: text.clone(),
                from: Some(From::new(Role::Agent, &me.name)),
            }));
            *text = deliver::envelope_of(&me.name, text);
        }
        None
    })
}
