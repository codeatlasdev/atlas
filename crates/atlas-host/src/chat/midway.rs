//! Words said while a turn runs: added to the turn (`chat_steer`), or given to one of its helpers (`chat_tell`).

use std::sync::Arc;

use serde_json::{Value, json};

use super::adapter::HelperWay;
use super::commands::{Answered, chat, check_message, released};
use super::driver::{Message, Outs};
use super::error;
use super::journal::Input;
use super::marks;
use super::record::{SendState, Tell};
use super::session::{Inner, map};
use super::upload;
use crate::engine_events::RunEvent;
use crate::server::Hub;
use atlas_core::progress::Failure;

/// How long the engine's word on a helper's message is waited for before it is only `accepted`; under the client's
/// deadline.
const TELL_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

pub(super) async fn tell(
    hub: &Arc<Hub>,
    conversation: &str,
    [client_id, helper, text]: [String; 3],
    shown: Option<Box<super::origin::Shown>>,
) -> Answered {
    let tell = Tell {
        client_id,
        helper,
        text,
        held: false,
        shown,
    };
    check_message(&tell.client_id, &tell.text, 0)?;
    let id = tell.client_id.clone();
    let chat = chat(hub, conversation)?;
    let told = chat.with(hub, |inner, cx, out| {
        released(inner)?;
        // Said twice, taken once; a refused one may be said again.
        if inner
            .record
            .state_of(&tell.client_id)
            .is_none_or(|s| s == SendState::NotSent)
        {
            if inner.adapter.capabilities().helpers != HelperWay::Direct {
                return Err(error::unsupported(&inner.record.agent, "tell a helper"));
            }
            if inner.engine.is_none() || !inner.background.contains(&tell.helper) {
                return Err(error::helper_gone(conversation));
            }
            inner.tell(cx.hub, tell, out)?;
        }
        Ok(inner.told.clone())
    })?;
    let state = || {
        let mut inner = chat.inner.lock();
        if inner.engine.is_none() {
            inner.drop_tells(hub);
        }
        let held = inner
            .record
            .tells
            .iter()
            .any(|t| t.client_id == id && t.held);
        (inner.record.state_of(&id), held)
    };
    let answered = async {
        loop {
            let woken = told.notified();
            tokio::pin!(woken);
            // Before the look, so that an answer between the two is not missed.
            woken.as_mut().enable();
            let now = state();
            if now.0 != Some(SendState::Accepted) || now.1 {
                return now;
            }
            woken.await;
        }
    };
    match tokio::time::timeout(TELL_WAIT, answered).await {
        Ok((Some(SendState::NotSent), _)) => Err(error::helper_gone(conversation)),
        Ok((Some(state), true)) => Ok(json!({"state": state.name(), "held": true})),
        Ok((Some(state), false)) => Ok(json!({"state": state.name()})),
        _ => Ok(json!({"state": "accepted"})),
    }
}

impl Inner {
    /// Give the queued message `id` to the running turn. `Ok(false)`: the engine cannot take it now.
    /// `Err`: the record was not written, and the engine got nothing.
    pub(super) fn steer(&mut self, hub: &Hub, id: &str, out: &mut Outs) -> Result<bool, Failure> {
        let Some(at) = self.record.queue.iter().position(|m| m.client_id == id) else {
            return Ok(false);
        };
        if self.engine.is_none() {
            return Ok(false);
        }
        upload::present(hub, self, &self.record.queue[at])?;
        // Ahead of what still waits, after what went to the turn before it.
        let message = self.record.queue.remove(at);
        let ahead = self
            .record
            .queue
            .iter()
            .take_while(|m| self.steering.contains(&m.client_id))
            .count();
        self.record.queue.insert(ahead, message.clone());
        self.record.mark(id, SendState::Accepted);
        if !self.save(hub) {
            return Err(error::store(&self.record.conversation));
        }
        let message = Message {
            about: marks::about(hub, &message.text),
            ..message
        };
        self.log(Input::Steer(message.clone()));
        let sent = self.loaded(hub, message);
        let taken = self.driver.steer(&sent, out).is_ok();
        if taken {
            self.steering.push(id.into());
        }
        Ok(taken)
    }

    /// Give words to the helper that runs. Kept before the engine gets them, so they are never given twice.
    pub(super) fn tell(&mut self, hub: &Hub, tell: Tell, out: &mut Outs) -> Result<(), Failure> {
        let before = (self.record.ledger.clone(), self.record.tells.clone());
        self.record.mark(&tell.client_id, SendState::Accepted);
        self.record.tells.push(tell.clone());
        if !self.save(hub) {
            (self.record.ledger, self.record.tells) = before;
            return Err(error::store(&self.record.conversation));
        }
        self.log(Input::Tell(tell.clone()));
        self.driver
            .tell(&tell, out)
            .map_err(|_| error::unsupported(&self.record.agent, "tell a helper"))
    }

    /// The engine has a helper's words, which then stand in the thread, marked until the helper's model is given them.
    pub(super) fn held_tell(&mut self, hub: &Hub, id: &str) {
        let tells = &mut self.record.tells;
        let Some(tell) = tells.iter_mut().find(|t| t.client_id == id && !t.held) else {
            return;
        };
        tell.held = true;
        let tell = tell.clone();
        self.tell_line(hub, &tell);
        self.save(hub);
        self.told.notify_waiters();
    }

    /// What became of a helper's words: its model was given them ([`SendState::Read`]), the engine refused them
    /// ([`SendState::NotSent`]), or the helper ended and nobody knows. `false`: `id` is no such message.
    pub(super) fn answered_tell(&mut self, hub: &Hub, id: &str, state: SendState) -> bool {
        let Some(at) = self.record.tells.iter().position(|t| t.client_id == id) else {
            return false;
        };
        let tell = self.record.tells.remove(at);
        if state == SendState::Read && !tell.held {
            self.tell_line(hub, &tell);
        }
        self.mark(hub, id, state);
        self.save(hub);
        self.told.notify_waiters();
        true
    }

    /// The words in the thread, as said to the helper.
    fn tell_line(&mut self, hub: &Hub, tell: &Tell) {
        let mut prompt = json!({"client_id": tell.client_id, "text": tell.text, "steer": true, "parent": tell.helper});
        if let Some(shown) = &tell.shown {
            super::origin::stamp(&mut prompt, shown);
        }
        if tell.held {
            prompt["held"] = true.into();
        }
        let params = [("helper".to_string(), tell.helper.clone())].into();
        let told = RunEvent::Notice {
            code: "told".into(),
            params,
        };
        self.emit(hub, told, map("prompt", prompt));
    }

    /// Nobody will answer any more: what became of the words is not known.
    pub(super) fn drop_tells(&mut self, hub: &Hub) {
        if self.record.tells.is_empty() {
            return;
        }
        for tell in std::mem::take(&mut self.record.tells) {
            self.mark(hub, &tell.client_id, SendState::Unknown);
        }
        self.save(hub);
        self.told.notify_waiters();
    }

    /// The queue as a client is given it: of another agent's message, its words and who it is.
    pub(super) fn queue_value(&self) -> Value {
        let items: Vec<Value> = self
            .record
            .queue
            .iter()
            .map(|m| {
                let mut item = json!(m);
                if let Some(item) = item.as_object_mut()
                    && let Some(shown) = item.remove("shown")
                {
                    item.insert("text".into(), shown["text"].clone());
                    if !shown["from"].is_null() {
                        item.insert("from".into(), shown["from"].clone());
                    }
                }
                item
            })
            .collect();
        json!({"items": items, "paused": self.record.paused, "steering": self.steering})
    }

    /// The running turn has the message: it leaves the queue for the thread.
    pub(super) fn taken(&mut self, hub: &Hub, id: &str) {
        self.steering.retain(|i| i != id);
        let Some(at) = self.record.queue.iter().position(|m| m.client_id == id) else {
            return;
        };
        let message = self.record.queue.remove(at);
        let extra = self.prompt_line(hub, &message, true);
        let running = RunEvent::Phase {
            phase: "running",
            on: None,
        };
        self.emit(hub, running, extra);
        self.queue_changed(hub);
    }
}
