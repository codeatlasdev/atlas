//! A question beside the turn (`/btw`): the engine answers it from the conversation, and neither the question nor its
//! answer enters the conversation. The turn, its queue and its cards go on. Kept in the chat's record, never in its
//! thread, and never handed to another engine.
//!
//! An engine answers one at a time, so the ones asked meanwhile wait here. What a client is pushed is always the whole
//! question as it stands (`chat_aside`): the last one it got is true, whatever it missed.

use std::borrow::Cow;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::commands::{self, Answered, chat, released};
use super::driver::Outs;
use super::error::{self, fail};
use super::feed::now;
use super::journal::Input;
use super::marks;
use super::session::{Cx, Inner};
use crate::protocol::PUSH_CHAT;
use crate::server::Hub;

/// How many a chat keeps: the oldest answered one goes first.
const KEPT: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    /// Another one is being answered.
    Waiting,
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Aside {
    pub id: String,
    /// The first question of the exchange it goes on with: its own id when it opens one.
    pub topic: String,
    pub question: String,
    /// What is written so far, while it runs.
    #[serde(default)]
    pub answer: String,
    pub state: State,
    /// Why it failed, in the engine's words. None: no answer came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub asked_ms: u64,
}

/// One as the engine is given it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Asked {
    pub id: String,
    pub question: String,
    /// What was asked and answered before it in the same exchange, oldest first.
    pub before: Vec<(String, String)>,
}

impl Asked {
    /// The question whole, for an engine that takes one text.
    pub(super) fn words(&self) -> Cow<'_, str> {
        if self.before.is_empty() {
            return Cow::Borrowed(&self.question);
        }
        let mut words = String::from("Earlier in this side conversation:\n");
        for (question, answer) in &self.before {
            words.push_str(&format!("\nQuestion: {question}\nAnswer: {answer}\n"));
        }
        words.push_str(&format!("\nThe question now: {}", self.question));
        Cow::Owned(words)
    }
}

/// What the engine says of the question it is answering.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Told {
    More(String),
    /// The whole answer.
    Done(String),
    Failed(String),
    Stopped,
}

pub(super) fn ask(
    hub: &Arc<Hub>,
    conversation: &str,
    id: String,
    question: &str,
    after: Option<&str>,
) -> Answered {
    let question = question.trim();
    if id.is_empty() || question.is_empty() {
        return Err(fail(
            error::EMPTY,
            json!({}),
            "atlas chat aside <conversation> <question>",
            "a side question needs an id and words",
        ));
    }
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        released(inner)?;
        // Said twice, asked once.
        if let Some(asked) = inner.record.asides.iter().find(|a| a.id == id) {
            return Ok(json!({ "aside": asked }));
        }
        if !inner.adapter.capabilities().aside {
            return Err(error::unsupported(
                &inner.record.agent,
                "answer a side question",
            ));
        }
        commands::may_start(cx.hub, inner)?;
        let topic = after.and_then(|after| {
            let before = inner.record.asides.iter().find(|a| a.id == after)?;
            Some(before.topic.clone())
        });
        inner.record.asides.push(Aside {
            topic: topic.unwrap_or_else(|| id.clone()),
            id: id.clone(),
            question: question.into(),
            answer: String::new(),
            state: State::Waiting,
            why: None,
            asked_ms: now().as_millis() as u64,
        });
        if !inner.save(cx.hub) {
            inner.record.asides.pop();
            return Err(error::store(&inner.record.conversation));
        }
        inner.next_aside(cx, out);
        let asked = inner.record.asides.iter().find(|a| a.id == id);
        Ok(json!({ "aside": asked }))
    })
}

pub(super) fn stop(hub: &Arc<Hub>, conversation: &str, id: &str) -> Answered {
    chat(hub, conversation)?.with(hub, |inner, cx, out| {
        let state = inner.aside(id).map(|a| a.state);
        match state {
            Some(State::Running) => {
                inner.log(Input::AsideStop);
                inner.driver.aside_stop(out);
            }
            Some(State::Waiting) => inner.aside_ended(cx.hub, id, State::Stopped, None),
            _ => {}
        }
        let stopping = matches!(state, Some(State::Running | State::Waiting));
        Ok(json!({ "stopping": stopping }))
    })
}

impl Inner {
    fn aside(&mut self, id: &str) -> Option<&mut Aside> {
        self.record.asides.iter_mut().find(|a| a.id == id)
    }

    /// The engine is answering a side question.
    pub(super) fn asking(&self) -> bool {
        self.record.asides.iter().any(|a| a.state == State::Running)
    }

    /// A turn or a side question: the engine and this daemon are needed.
    pub(super) fn busy(&self) -> bool {
        self.record.running.is_some() || self.asking()
    }

    /// An engine nothing needs now: ending it loses nothing.
    pub(super) fn resting(&self) -> bool {
        self.record.running.is_none()
            && !self.asking()
            && self.asks.is_empty()
            && self.background.is_empty()
    }

    /// Give the engine the first one that waits, unless it has one.
    pub(super) fn next_aside(&mut self, cx: &Cx<'_>, out: &mut Outs) {
        while !self.asking()
            && let Some(at) = self
                .record
                .asides
                .iter()
                .position(|a| a.state == State::Waiting)
        {
            let id = self.record.asides[at].id.clone();
            if let Err(why) = self.give_aside(cx, at, out) {
                self.aside_ended(cx.hub, &id, State::Failed, Some(why));
            }
        }
    }

    fn give_aside(&mut self, cx: &Cx<'_>, at: usize, out: &mut Outs) -> Result<(), String> {
        let started = self.engine.is_none();
        self.forget_lost_session(cx.hub);
        self.start_engine(cx, out)?;
        let this = &self.record.asides[at];
        let mut asked = Asked {
            id: this.id.clone(),
            question: this.question.clone(),
            before: self.record.asides[..at]
                .iter()
                .filter(|a| a.topic == this.topic && a.state == State::Done)
                .map(|a| (a.question.clone(), a.answer.clone()))
                .collect(),
        };
        if let Some(about) = marks::about(cx.hub, &asked.question) {
            asked.question = format!("{}\n\n{about}", asked.question);
        }
        // An engine that was not handed the conversation yet has nothing to answer from.
        if let Some(carry) = &self.record.carry {
            asked.question = format!("{carry}\n\n{}", asked.question);
        }
        self.log(Input::Aside(asked.clone()));
        self.driver
            .aside(&asked, out)
            .map_err(|_| error::unsupported(&self.record.agent, "answer a side question"))
            .map_err(String::from)?;
        self.record.asides[at].state = State::Running;
        self.aside_epoch = self.epoch;
        self.save(cx.hub);
        self.push_aside(cx.hub, &asked.id, true);
        if started && self.record.running.is_none() {
            self.rest(cx);
        }
        Ok(())
    }

    pub(super) fn aside_told(&mut self, cx: &Cx<'_>, id: &str, told: Told, out: &mut Outs) {
        let Some(this) = self.aside(id).filter(|a| a.state == State::Running) else {
            return;
        };
        match told {
            Told::More(text) => {
                this.answer.push_str(&text);
                self.show_aside_soon(cx, id);
            }
            Told::Done(answer) if answer.trim().is_empty() => {
                self.aside_ended(cx.hub, id, State::Failed, None);
            }
            Told::Done(answer) => {
                this.answer = answer;
                self.aside_ended(cx.hub, id, State::Done, None);
            }
            Told::Failed(why) => {
                let why = (!why.is_empty()).then_some(why);
                self.aside_ended(cx.hub, id, State::Failed, why);
            }
            Told::Stopped => self.aside_ended(cx.hub, id, State::Stopped, None),
        }
        self.next_aside(cx, out);
    }

    fn aside_ended(&mut self, hub: &Hub, id: &str, state: State, why: Option<String>) {
        let Some(this) = self.aside(id) else { return };
        this.state = state;
        this.why = why;
        while self.record.asides.len() > KEPT
            && let Some(old) = self
                .record
                .asides
                .iter()
                .position(|a| !matches!(a.state, State::Waiting | State::Running) && a.id != id)
        {
            self.record.asides.remove(old);
        }
        self.save(hub);
        self.push_aside(hub, id, true);
    }

    /// An engine that is gone answers nothing it was asked. What still waits goes to the one that took its place; with
    /// none, it is the person's to ask again.
    pub(super) fn settle_asides(&mut self, cx: &Cx<'_>) {
        let epoch = self.engine.as_ref().map(|e| e.epoch);
        let gone = |a: &&Aside| match a.state {
            State::Running => epoch != Some(self.aside_epoch),
            State::Waiting => epoch.is_none(),
            _ => false,
        };
        let gone: Vec<String> = self
            .record
            .asides
            .iter()
            .filter(gone)
            .map(|a| a.id.clone())
            .collect();
        if gone.is_empty() {
            return;
        }
        for id in gone {
            self.aside_ended(cx.hub, &id, State::Failed, None);
        }
        if epoch.is_some() {
            let mut out = Outs::new();
            self.next_aside(cx, &mut out);
            self.drain(cx, out);
        }
    }

    fn push_aside(&mut self, hub: &Hub, id: &str, whole: bool) {
        let conversation = self.record.conversation.clone();
        let Some(this) = self.aside(id) else { return };
        let line = json!({"ev": "chat_aside", "conversation": conversation, "aside": this});
        if whole {
            hub.broadcast_cap(PUSH_CHAT, line.to_string());
        } else {
            hub.broadcast_text(PUSH_CHAT, line.to_string());
        }
    }

    /// The words as they are written, a few times a second.
    fn show_aside_soon(&mut self, cx: &Cx<'_>, id: &str) {
        if std::mem::replace(&mut self.aside_due, true) {
            return;
        }
        let (hub, chat, id) = (cx.hub.clone(), cx.chat.clone(), id.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(crate::crew::stream::FLUSH_AFTER).await;
            let mut inner = chat.inner.lock();
            inner.aside_due = false;
            if inner.aside(&id).is_some_and(|a| a.state == State::Running) {
                inner.push_aside(&hub, &id, false);
            }
        });
    }

    /// The journal is about to be played again: the words written so far come with it.
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) fn rewind_aside(&mut self) {
        for aside in &mut self.record.asides {
            if aside.state == State::Running {
                aside.answer.clear();
            }
        }
    }

    /// What hostd had made of it before it went: only the words written so far are not in the record.
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) fn restore_aside(&mut self, id: &str, told: &Told) {
        if let Told::More(text) = told
            && let Some(this) = self.aside(id).filter(|a| a.state == State::Running)
        {
            this.answer.push_str(text);
        }
    }

    /// The engine was given it: it is not given it again.
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) fn given_aside(&mut self, id: &str) {
        if let Some(this) = self.aside(id).filter(|a| a.state == State::Waiting) {
            this.state = State::Running;
        }
    }
}

/// What a view of the chat says of them.
pub(super) fn view(inner: &Inner) -> Value {
    json!(inner.record.asides)
}
