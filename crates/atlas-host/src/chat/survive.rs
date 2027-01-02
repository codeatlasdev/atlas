//! An engine that outlives hostd: what the journal ([`super::journal`]) is told while it runs, and how the next hostd
//! takes the engine back and rebuilds what only memory held.

#[cfg(unix)]
use std::collections::VecDeque;
#[cfg(unix)]
use std::sync::Arc;

#[cfg(unix)]
use parking_lot::Mutex;

#[cfg(unix)]
use super::driver::Answer;
use super::driver::Outs;
#[cfg(unix)]
use super::driver::{Out, Outcome};
use super::engine::{Engine, News};
use super::handoff;
use super::journal::{self, Input};
#[cfg(unix)]
use super::journal::{Journal, Step};
use super::record;
#[cfg(unix)]
use super::record::SendState;
#[cfg(unix)]
use super::session::driver_for;
use super::session::{Cx, Inner};
#[cfg(unix)]
use crate::engine_events::RunEvent;
#[cfg(unix)]
use crate::server::Hub;

/// How long an engine has to say it took a message nobody knows was written.
#[cfg(unix)]
const ECHO: std::time::Duration = std::time::Duration::from_secs(10);

impl Inner {
    /// The journal of an engine the keeper holds.
    pub(super) fn journal(&self) -> Option<journal::Shared> {
        self.engine.as_ref().and_then(Engine::journal).cloned()
    }

    pub(super) fn log(&mut self, input: Input) {
        if !self.redoing
            && let Some(journal) = self.journal()
        {
            let key = journal.lock().did(input);
            self.feed.source(Some(key));
        }
    }

    pub(super) fn line(&mut self, line: &str, out: &mut Outs) {
        self.frame(line);
        if let Ok(frame) = serde_json::from_str(line) {
            self.driver.line(&frame, out);
        }
    }

    /// Apply what the journal holds and nothing applied yet.
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) fn pump(&mut self, cx: &Cx<'_>) {
        while self.pump_line(cx) {}
    }

    /// Apply the next line of them. `false`: there is none.
    pub(super) fn pump_line(&mut self, cx: &Cx<'_>) -> bool {
        let Some(journal) = self.journal() else {
            return false;
        };
        let Some((line, end)) = journal.lock().next_line() else {
            return false;
        };
        let key = journal.lock().key('o', end);
        self.feed.source(Some(key));
        self.apply_line(cx, &journal, &line, end);
        true
    }

    fn apply_line(&mut self, cx: &Cx<'_>, journal: &journal::Shared, line: &str, end: u64) {
        let r#gen = journal.lock().r#gen();
        let mut out = Outs::new();
        self.line(line, &mut out);
        self.drain(cx, out);
        let mut journal = journal.lock();
        // A turn that ended started the journal over: the byte is of the old one.
        if journal.r#gen() == r#gen {
            journal.applied(end);
        }
        journal.done();
        self.feed.source(None);
    }

    /// What a hostd that is gone left: its engine, when a keeper held it, else the end of its turn.
    pub(super) fn recover(&mut self, cx: &Cx<'_>, out: &mut Outs) {
        let dir = record::dir(&cx.hub.dir, &self.record.conversation);
        if let Some(dir) = &dir {
            if journal::exists(dir) && self.adopt(cx, dir, out) {
                return;
            }
            handoff::end_orphan(dir);
            journal::remove(dir);
        }
        self.cut(cx.hub);
    }

    /// Take back an engine the keeper holds: the driver is rebuilt from the journal, what the last hostd applied
    /// only rebuilds what it held in memory, and the rest is applied now, once.
    #[cfg(unix)]
    fn adopt(&mut self, cx: &Cx<'_>, dir: &std::path::Path, out: &mut Outs) -> bool {
        let Some(keeper) = cx.hub.chat.keeper() else {
            return false;
        };
        let Some((journal, state, steps)) = Journal::open(dir) else {
            return false;
        };
        let epoch = journal.epoch();
        let unsure = journal.unsure();
        let journal = Arc::new(Mutex::new(journal));
        let (hub, chat) = (cx.hub.clone(), cx.chat.clone());
        let Some(engine) = Engine::take(
            super::engine::Keep {
                dir: &keeper,
                id: &held_id(&self.record.conversation),
                journal: journal.clone(),
            },
            epoch,
            move |news| chat.news(&hub, epoch, news),
        ) else {
            return false;
        };
        self.driver = driver_for(self.adapter.as_ref(), &self.record, Vec::new());
        self.driver.restore(state);
        self.rewind_aside();
        (self.epoch, self.aside_epoch) = (epoch, epoch);
        self.engine = Some(engine);
        let (prompted, started) = self.replay(cx, &journal, steps);
        // The last hostd may have died between the message and the end of the input, which the engine waits for.
        if prompted
            && self.driver.input_ends()
            && let Some(engine) = &mut self.engine
        {
            engine.end_input();
        }
        self.feed.restore_live(cx.hub);
        self.feed.source(None);
        // The first line nothing marked applied may have been in part: what it made is not made again.
        let first = journal.lock().next_line();
        if let Some((line, end)) = first {
            let key = journal.lock().key('o', end);
            self.feed.resume(key);
            self.apply_line(cx, &journal, &line, end);
        }
        self.pump(cx);
        if !started
            && self
                .adapter
                .args(self.record.session_id.as_deref().unwrap_or_default(), true)
                .is_some()
        {
            self.log(Input::Start(self.choices()));
            let mut set = Outs::new();
            self.apply_choices(&mut set);
            self.driver.hello(out);
            out.append(&mut set);
        }
        self.resume(cx, prompted, out);
        if unsure {
            self.wait_for_echo(cx);
        }
        // A card the last hostd showed in Bypass (up to 1.5.0-alpha.33 it did) is not asked again.
        if self.bypasses() {
            self.allow_waiting(cx.hub, out);
        }
        true
    }

    /// A message was being written when the last hostd died. The engine says it took it, or the person is told that
    /// nobody knows: it is never written again.
    #[cfg(unix)]
    fn wait_for_echo(&mut self, cx: &Cx<'_>) {
        let running = self.record.running.clone();
        let pending: Vec<String> = running
            .iter()
            .chain(&self.steering)
            // One the engine said it holds is not in doubt.
            .chain(
                self.record
                    .tells
                    .iter()
                    .filter(|t| !t.held)
                    .map(|t| &t.client_id),
            )
            .filter(|id| self.record.state_of(id) == Some(SendState::Accepted))
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        let chat = cx.chat.clone();
        let hub = cx.hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(ECHO).await;
            chat.with(&hub, |inner, cx, out| {
                let unheard: Vec<&String> = pending
                    .iter()
                    .filter(|id| inner.record.state_of(id) == Some(SendState::Accepted))
                    .collect();
                if unheard.is_empty() || inner.record.running != running {
                    return;
                }
                for id in unheard {
                    // A steer that may be in the turn does not wait to be sent again.
                    inner.steering.retain(|s| s != id);
                    inner.record.queue.retain(|m| &m.client_id != id);
                    inner.record.tells.retain(|t| &t.client_id != id);
                    inner.mark(cx.hub, id, SendState::Unknown);
                }
                inner.told.notify_waiters();
                inner.queue_changed(cx.hub);
                if running
                    .as_ref()
                    .is_some_and(|r| inner.record.state_of(r) == Some(SendState::Unknown))
                {
                    if let Some(engine) = inner.take_engine() {
                        engine.kill();
                    }
                    out.push_back(Out::Turn(Outcome::Failed(String::new())));
                }
            });
        });
    }

    /// The journal's steps in the order they happened. Answers whether it held the running turn's message, and the
    /// engine's greeting.
    #[cfg(unix)]
    fn replay(
        &mut self,
        cx: &Cx<'_>,
        journal: &journal::Shared,
        steps: VecDeque<Step>,
    ) -> (bool, bool) {
        let running = self.record.running.clone();
        let (mut prompted, mut started) = (false, false);
        for step in steps {
            started |= matches!(
                step,
                Step::Did {
                    input: Input::Start(_),
                    ..
                }
            );
            if let Step::Did {
                input: Input::Prompt(message, _),
                ..
            } = &step
            {
                prompted |= running.as_deref() == Some(&message.client_id);
            }
            match step {
                Step::Line {
                    line,
                    applied: true,
                    ..
                } => {
                    let mut said = Outs::new();
                    if let Ok(frame) = serde_json::from_str(&line) {
                        self.driver.line(&frame, &mut said);
                    }
                    self.restore(said);
                }
                Step::Line { line, end, .. } => {
                    self.feed.restore_live(cx.hub);
                    let key = journal.lock().key('o', end);
                    self.feed.resume(key);
                    self.apply_line(cx, journal, &line, end);
                }
                Step::Did {
                    input,
                    applied: true,
                    ..
                } => self.restore_input(cx.hub, input),
                Step::Did { n, input, .. } => {
                    self.feed.restore_live(cx.hub);
                    let key = {
                        let mut journal = journal.lock();
                        journal.redone(n);
                        journal.key('c', n)
                    };
                    self.feed.resume(key);
                    self.redo(cx, input);
                    journal.lock().done();
                }
            }
        }
        (prompted, started)
    }

    #[cfg(windows)]
    fn adopt(&mut self, _cx: &Cx<'_>, _dir: &std::path::Path, _out: &mut Outs) -> bool {
        false
    }

    #[cfg(unix)]
    /// The memory of hostd that what was applied before had made. Nothing of it is written, said or sent again.
    fn restore(&mut self, said: Outs) {
        for next in said {
            match next {
                Out::Event(RunEvent::Child { id, state, .. }) => self.child(&id, state),
                Out::Event(RunEvent::Message { parent: None, .. }) | Out::Turn(_) => {
                    if matches!(next, Out::Turn(_)) {
                        self.asks.clear();
                    }
                    self.feed.forget_live();
                }
                Out::Ask(mut ask) => {
                    super::plan::fill(&self.record.cwd, &mut ask.show);
                    let card = self.card(&ask.id);
                    self.asks.insert(card, *ask);
                }
                Out::AskGone(id) => {
                    let card = self.card(&id);
                    self.asks.remove(&card);
                }
                Out::Delta { id, text } => {
                    let turn = self.turn();
                    self.feed.restore_delta(&turn, &id, &text);
                }
                Out::Read(client) | Out::Refused(client) => {
                    self.steering.retain(|id| *id != client);
                }
                Out::Aside(id, told) => self.restore_aside(&id, &told),
                _ => {}
            }
        }
    }

    #[cfg(unix)]
    fn restore_input(&mut self, hub: &Hub, input: Input) {
        let mut said = Outs::new();
        match input {
            Input::Start(choices) => {
                for (what, value) in choices {
                    let _ = self.driver.set(what, &value, &mut said);
                }
                self.driver.hello(&mut said);
            }
            Input::Prompt(message, carry) => {
                let sent = self.sent(hub, &message, carry.as_deref());
                let _ = self.driver.turn_args(&sent);
                self.driver.prompt(&sent, &mut said);
            }
            Input::Steer(message) => {
                let sent = self.loaded(hub, message);
                if self.driver.steer(&sent, &mut said).is_ok() {
                    self.steering.push(sent.client_id);
                }
            }
            Input::Tell(tell) => {
                let _ = self.driver.tell(&tell, &mut said);
            }
            Input::Stop(_) => {
                self.stopping = true;
                let cancel = Answer {
                    cancel: true,
                    ..Answer::default()
                };
                for (_, ask) in std::mem::take(&mut self.asks) {
                    self.driver.answer(&ask, &cancel, &mut said);
                }
                self.driver.interrupt(&mut said);
            }
            Input::Answer {
                card, mut answer, ..
            } => {
                if let Some(ask) = self.asks.remove(&card) {
                    answer.always &= ask.show["always"] == true;
                    self.driver.answer(&ask, &answer, &mut said);
                }
            }
            Input::Set(what, value) => {
                let _ = self.driver.set(what, &value, &mut said);
            }
            Input::Aside(asked) => {
                self.given_aside(&asked.id);
                let _ = self.driver.aside(&asked, &mut said);
            }
            Input::AsideStop => self.driver.aside_stop(&mut said),
            Input::Look => self.driver.look_again(&mut said),
        }
    }

    #[cfg(unix)]
    /// An input the last hostd logged and did not finish applying.
    fn redo(&mut self, cx: &Cx<'_>, input: Input) {
        let mut out = Outs::new();
        self.redoing = true;
        match input {
            Input::Start(choices) => {
                let mut set = Outs::new();
                for (what, value) in choices {
                    let _ = self.driver.set(what, &value, &mut set);
                }
                self.driver.hello(&mut out);
                out.append(&mut set);
            }
            Input::Prompt(message, carry) => {
                let sent = self.sent(cx.hub, &message, carry.as_deref());
                let _ = self.driver.turn_args(&sent);
                self.driver.prompt(&sent, &mut out);
            }
            Input::Steer(message) => {
                let sent = self.loaded(cx.hub, message);
                if self.driver.steer(&sent, &mut out).is_ok() {
                    self.steering.push(sent.client_id);
                }
            }
            Input::Tell(tell) => {
                let _ = self.driver.tell(&tell, &mut out);
            }
            Input::Stop(by) => {
                self.stopping = false;
                self.stop(cx, by.as_deref(), &mut out);
            }
            Input::Answer { card, answer, by } => {
                self.answer(cx.hub, &card, &answer, &by, &mut out);
            }
            Input::Set(what, value) => {
                let _ = self.driver.set(what, &value, &mut out);
            }
            Input::Aside(asked) => {
                self.given_aside(&asked.id);
                let _ = self.driver.aside(&asked, &mut out);
            }
            Input::AsideStop => self.driver.aside_stop(&mut out),
            Input::Look => self.driver.look_again(&mut out),
        }
        self.drain(cx, out);
        self.redoing = false;
    }

    #[cfg(unix)]
    /// The engine is back: what waited on the hostd that is gone goes on.
    fn resume(&mut self, cx: &Cx<'_>, prompted: bool, out: &mut Outs) {
        if let Some(message) = self.record.sending.clone()
            && self.record.running.as_deref() == Some(&message.client_id)
            && !prompted
        {
            if !self.feed.has_prompt(&message.client_id) {
                let prompt = self.prompt_line(cx.hub, &message, false);
                let running = RunEvent::Phase {
                    phase: "running",
                    on: None,
                };
                self.emit(cx.hub, running, prompt);
            }
            let carry = self.record.carry.clone();
            let sent = self.sent(cx.hub, &message, carry.as_deref());
            let session = self.record.session_id.as_deref().unwrap_or_default();
            if self.adapter.args(session, true).is_some() {
                self.log(Input::Prompt(message, carry));
                self.driver.prompt(&sent, out);
            } else {
                // Its process was started with the message.
                let _ = self.driver.turn_args(&sent);
            }
        }
        self.next_aside(cx, out);
        if self.record.running.is_none() {
            if !self.record.paused && self.goes_next(cx.hub).is_some() {
                self.next(cx, out);
            } else {
                self.rest(cx);
            }
        } else if self.stopping {
            self.stop_grace(cx);
        }
    }

    /// The engine started in the keeper, so that it outlives this daemon. `None`: there is none, or it did not.
    #[cfg(unix)]
    pub(super) fn spawn_kept(
        &mut self,
        cx: &Cx<'_>,
        program: &std::path::Path,
        args: &[String],
        cwd: &std::path::Path,
        piped: bool,
        news: impl Fn(News) + Send + 'static,
    ) -> Option<Engine> {
        let keeper = cx.hub.chat.keeper()?;
        let env = self.driver.turn_env();
        let dir = record::dir(&cx.hub.dir, &self.record.conversation)?;
        let started = Journal::create(&dir, self.epoch, self.driver.snapshot()).and_then(|j| {
            let keep = super::engine::Keep {
                dir: &keeper,
                id: &held_id(&self.record.conversation),
                journal: Arc::new(Mutex::new(j)),
            };
            let chat = &self.record.conversation;
            Engine::spawn_kept(
                keep, chat, program, args, &env, cwd, piped, self.epoch, news,
            )
        });
        started
            .inspect_err(|e| {
                journal::remove(&dir);
                // i18n-ignore: log
                eprintln!(
                    "atlas chat {}: the engine starts without the keeper, so a crash of hostd would end its turn: {e}",
                    self.record.conversation
                );
            })
            .ok()
    }

    #[cfg(windows)]
    pub(super) fn spawn_kept(
        &mut self,
        _cx: &Cx<'_>,
        _program: &std::path::Path,
        _args: &[String],
        _cwd: &std::path::Path,
        _piped: bool,
        _news: impl Fn(News) + Send + 'static,
    ) -> Option<Engine> {
        None
    }
}

/// The keeper's name for the engine of a chat.
#[cfg(unix)]
fn held_id(conversation: &str) -> String {
    format!("chat-{conversation}")
}
