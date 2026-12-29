//! One chat: its record, its live events, its engine process and the turn that runs. Every change happens under the
//! chat's lock, so events leave in the order things happened.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::adapter::Adapter;
use super::commands;
use super::driver::{Answer, Ask, Driver, Message, Out, Outcome, Outs, Setting, notice, uuid};
use super::engine::{Engine, News};
use super::error;
use super::feed::{self, Feed};
use super::handoff;
use super::journal::{self, Input, Journal, Step};
use super::pictures;
use super::record::{self, Log, Record, SendState};
use super::upload;
use crate::crew::run_events::{ItemState, RunEvent};
use crate::protocol::Failure;
use crate::server::Hub;

/// The most of one raw frame the debug view keeps, in characters.
const FRAME_MAX: usize = 4096;
/// How long an engine stays with nothing to do and nothing in the background.
pub(super) const IDLE_ENGINE: Duration = Duration::from_secs(10 * 60);
/// How long a stopped turn has to end before its process is killed.
pub(super) const STOP_GRACE: Duration = Duration::from_secs(10);

/// Where the engine programs are.
pub(crate) type Bins = dyn Fn(&str) -> Result<PathBuf, String> + Send + Sync;

pub(crate) struct Chat {
    pub(super) inner: Mutex<Inner>,
    /// Being closed: no command reaches it, so no second engine starts while the first ends.
    pub(super) closing: std::sync::atomic::AtomicBool,
    /// How many turns have ended.
    pub(super) ended: watch::Sender<u64>,
}

pub(super) struct Inner {
    pub record: Record,
    pub feed: Feed,
    pub adapter: &'static dyn Adapter,
    driver: Box<dyn Driver>,
    /// The raw frames, for the debug view.
    pub frames: Log,
    /// A release waits for the running turn: the queue does not go on.
    pub releasing: bool,
    pub engine: Option<Engine>,
    /// The cards that wait, by id.
    pub asks: HashMap<String, Ask>,
    pub stopping: bool,
    epoch: u64,
    /// Messages added to the running turn that the engine has not taken yet, by client id. Each stays in the queue
    /// until it is taken: on disk, and ours again if the turn ends without it.
    pub(super) steering: Vec<String>,
    /// Sub-agents and background work the engine says are still alive.
    background: std::collections::HashSet<String>,
    /// The turns started: a late timer acts only on its own.
    turns: u64,
    /// The engine was started for a message not sent yet: once for each, so one that dies is not started at every pause.
    warmed: bool,
    /// An input of the journal is applied again: it is not logged a second time.
    redoing: bool,
    bins: Arc<Bins>,
}

fn driver_for(adapter: &dyn Adapter, record: &Record) -> Box<dyn Driver> {
    let session = record
        .resumable
        .then(|| record.session_id.clone())
        .flatten();
    adapter.driver(record.cwd.clone(), session)
}

/// The values of the environment a debug view must not show.
fn secrets() -> &'static [String] {
    static SECRETS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        atlas_core::login_env::vars()
            .into_iter()
            .filter(|(k, v)| {
                v.len() >= 8
                    && ["KEY", "TOKEN", "SECRET", "PASSWORD"]
                        .iter()
                        .any(|m| k.contains(m))
            })
            .map(|(_, v)| v)
            .collect()
    });
    &SECRETS
}

fn map(key: &str, value: Value) -> Map<String, Value> {
    Map::from_iter([(key.to_string(), value)])
}

impl Chat {
    /// A chat from its record. One whose turn was running when a hostd stopped is told as failed here.
    pub(super) fn new(
        hub: &Arc<Hub>,
        adapter: &'static dyn Adapter,
        record: Record,
        bins: Arc<Bins>,
    ) -> Arc<Self> {
        let dir = record::dir(&hub.dir, &record.conversation).unwrap_or_default();
        let inner = Inner {
            feed: Feed::open(record.conversation.clone(), &dir),
            frames: Log::frames(&dir),
            releasing: false,
            driver: driver_for(adapter, &record),
            adapter,
            record,
            engine: None,
            asks: HashMap::new(),
            stopping: false,
            // From the clock: a card's id is never used again, also not by a later hostd.
            epoch: feed::now().as_millis() as u64,
            turns: 0,
            warmed: false,
            redoing: false,
            steering: Vec::new(),
            background: Default::default(),
            bins,
        };
        let chat = Arc::new(Self {
            inner: Mutex::new(inner),
            ended: watch::channel(0).0,
            closing: Default::default(),
        });
        chat.with(hub, Inner::recover);
        chat
    }

    /// Run `f` on the chat, then do what it asked of the driver.
    pub(super) fn with<T>(
        self: &Arc<Self>,
        hub: &Arc<Hub>,
        f: impl FnOnce(&mut Inner, &Cx<'_>, &mut Outs) -> T,
    ) -> T {
        let cx = Cx { hub, chat: self };
        let mut inner = self.inner.lock();
        let mut out = Outs::new();
        let result = f(&mut inner, &cx, &mut out);
        inner.drain(&cx, out);
        // What the person did is applied, the frames it made in the journal.
        if let Some(journal) = inner.journal() {
            journal.lock().done();
        }
        result
    }

    fn news(self: &Arc<Self>, hub: &Arc<Hub>, epoch: u64, news: News) {
        self.with(hub, |inner, cx, out| {
            if inner.engine.as_ref().is_none_or(|e| e.epoch != epoch) {
                return;
            }
            match news {
                News::Line(line) => inner.line(&line, out),
                News::Journaled => inner.pump(cx),
                News::Exit {
                    success,
                    code,
                    stderr,
                } => inner.exited(cx, success, code, &stderr, out),
            }
        });
    }
}

/// What a change may reach: the hub to push to, and the chat for what it starts.
pub(super) struct Cx<'a> {
    pub hub: &'a Arc<Hub>,
    pub chat: &'a Arc<Chat>,
}

impl Inner {
    /// `false`: the record was not written.
    pub(super) fn save(&self, hub: &Hub) -> bool {
        record::save(&hub.dir, &self.record)
            .inspect_err(|e| {
                // i18n-ignore: log
                eprintln!("atlas chat {}: cannot save: {e}", self.record.conversation);
            })
            .is_ok()
    }

    /// Keep a raw frame for the debug view, secrets out.
    fn frame(&mut self, line: &str) {
        // A picture or a whole file in one line would push everything else out.
        let line = line.trim_end();
        let cut = line
            .char_indices()
            .nth(FRAME_MAX)
            .map_or(line.len(), |(at, _)| at);
        let mut line = std::borrow::Cow::Borrowed(&line[..cut]);
        for secret in secrets() {
            if line.contains(secret.as_str()) {
                line = line.replace(secret.as_str(), "***").into();
            }
        }
        let _ = self.frames.append(&line, false);
    }

    fn turn(&self) -> String {
        self.record.running.clone().unwrap_or_default()
    }

    /// The journal of an engine the keeper holds.
    pub(super) fn journal(&self) -> Option<journal::Shared> {
        self.engine.as_ref().and_then(Engine::journal).cloned()
    }

    fn log(&mut self, input: Input) {
        if !self.redoing
            && let Some(journal) = self.journal()
        {
            let key = journal.lock().did(input);
            self.feed.source(Some(key));
        }
    }

    fn line(&mut self, line: &str, out: &mut Outs) {
        self.frame(line);
        if let Ok(frame) = serde_json::from_str(line) {
            self.driver.line(&frame, out);
        }
    }

    /// Apply what the journal holds and nothing applied yet.
    fn pump(&mut self, cx: &Cx<'_>) {
        while let Some(journal) = self.journal() {
            let Some((line, end)) = journal.lock().next_line() else {
                return;
            };
            let key = journal.lock().key('o', end);
            self.feed.source(Some(key));
            self.apply_line(cx, &journal, &line, end);
        }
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

    /// `false`: the event was not recorded (the feed said why).
    pub(super) fn emit(&mut self, hub: &Hub, event: RunEvent, extra: Map<String, Value>) -> bool {
        let turn = self.turn();
        self.feed.emit(hub, &turn, &event, extra).is_ok()
    }

    fn phase(&mut self, hub: &Hub, phase: &'static str, on: Option<&'static str>) {
        self.emit(hub, RunEvent::Phase { phase, on }, Map::new());
    }

    pub(super) fn say(
        &mut self,
        hub: &Hub,
        code: &str,
        params: &[(&str, &str)],
        extra: Map<String, Value>,
    ) {
        let mut out = Outs::new();
        notice(&mut out, code, params);
        if let Some(Out::Event(event)) = out.pop_front() {
            self.emit(hub, event, extra);
        }
    }

    pub(super) fn mark(&mut self, hub: &Hub, client_id: &str, state: SendState) {
        self.record.mark(client_id, state);
        self.say(
            hub,
            "message",
            &[("id", client_id), ("state", state.name())],
            Map::new(),
        );
    }

    pub(super) fn queue_value(&self) -> Value {
        json!({"items": self.record.queue, "paused": self.record.paused})
    }

    /// Tell the queue as it stands, and keep it.
    pub(super) fn queue_changed(&mut self, hub: &Hub) -> bool {
        if self.record.queue.is_empty() {
            self.record.paused = false;
        }
        let saved = self.save(hub);
        let queue = self.queue_value();
        self.say(hub, "queue", &[], map("queue", queue));
        saved
    }

    pub(super) fn options_value(&self) -> Value {
        let mut options = serde_json::to_value(self.driver.options()).unwrap_or_default();
        // What the person chose, for a chat whose engine has not started.
        for (key, chosen) in [
            ("model", &self.record.model),
            ("effort", &self.record.effort),
            ("mode", &self.record.mode),
        ] {
            if options[key].is_null()
                && let Some(value) = chosen
            {
                options[key] = value.clone().into();
            }
        }
        options
    }

    /// What a hostd that is gone left: its engine, when a keeper held it, else the end of its turn.
    fn recover(&mut self, cx: &Cx<'_>, out: &mut Outs) {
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
        self.driver = driver_for(self.adapter, &self.record);
        self.driver.restore(state);
        self.epoch = epoch;
        self.engine = Some(engine);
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
                    self.apply_line(cx, &journal, &line, end);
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
        true
    }

    #[cfg(windows)]
    fn adopt(&mut self, _cx: &Cx<'_>, _dir: &std::path::Path, _out: &mut Outs) -> bool {
        false
    }

    /// The memory of hostd that what was applied before had made. Nothing of it is written, said or sent again.
    fn restore(&mut self, said: Outs) {
        for next in said {
            match next {
                Out::Event(RunEvent::Child { id, state, .. }) => self.child(&id, state),
                Out::Event(RunEvent::Message { .. }) | Out::Turn(_) => {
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
                _ => {}
            }
        }
    }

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
        }
    }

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
        }
        self.drain(cx, out);
        self.redoing = false;
    }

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
        if self.record.running.is_none() {
            if !self.record.paused && !self.record.queue.is_empty() {
                self.next(cx, out);
            } else {
                self.rest(cx);
            }
        } else if self.stopping {
            self.stop_grace(cx);
        }
    }

    /// Start the turn of the first message that waits.
    fn next(&mut self, cx: &Cx<'_>, out: &mut Outs) {
        let next = self.record.queue.remove(0);
        // One save takes it from the queue and says it runs: a crash between two could lose it.
        if let Err(failure) = self.start_turn(cx, next.clone(), out) {
            self.record.queue.insert(0, next);
            let why = String::from(failure);
            self.say(cx.hub, "turn_failed", &[("why", &why)], Map::new());
            self.record.paused = true;
        }
        self.queue_changed(cx.hub);
    }

    /// The running turn will never end: say so, and hold the queue for the person.
    pub(super) fn cut(&mut self, hub: &Hub) {
        let Some(running) = self.record.running.clone() else {
            return;
        };
        // The words first: a crash may have left the record ahead of the thread.
        if let Some(message) = self.record.sending.take()
            && !self.feed.has_prompt(&message.client_id)
        {
            let prompt = self.prompt_line(hub, &message, false);
            let phase = RunEvent::Phase {
                phase: "running",
                on: None,
            };
            self.emit(hub, phase, prompt);
        }
        self.say(hub, "session_restarted", &[], Map::new());
        // What the engine asked died with it.
        for req in self.feed.open_cards() {
            let gone = RunEvent::ApprovalResolved {
                req,
                decision: "timeout".into(),
                source: "none".into(),
            };
            self.emit(hub, gone, Map::new());
        }
        let waiting = |id: &str| self.record.queue.iter().any(|m| m.client_id == id);
        let unsettled: Vec<String> = self
            .record
            .ledger
            .iter()
            .filter(|(id, state)| *state == SendState::Accepted && !waiting(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in unsettled.iter().chain([&running]) {
            if self.record.state_of(id) == Some(SendState::Accepted) {
                self.mark(hub, id, SendState::Unknown);
            }
        }
        self.phase(hub, "failed", None);
        self.record.running = None;
        self.record.paused = !self.record.queue.is_empty();
        if self.record.queue.is_empty() {
            self.save(hub);
        } else {
            self.queue_changed(hub);
        }
    }

    /// Start the turn of `message`. The record and the thread say so before the engine is given it, so it is never
    /// given twice; when either cannot be written, nothing is changed and the engine gets nothing.
    pub(super) fn start_turn(
        &mut self,
        cx: &Cx<'_>,
        message: Message,
        out: &mut Outs,
    ) -> Result<(), Failure> {
        upload::present(cx.hub, self, &message)?;
        self.forget_lost_session(cx.hub);
        let before = self.record.clone();
        self.turns += 1;
        self.warmed = false;
        self.stopping = false;
        self.record.running = Some(message.client_id.clone());
        self.record.sending = Some(message.clone());
        self.record.mark(&message.client_id, SendState::Accepted);
        // Kept until the engine takes a message: a first one that fails must not lose the conversation.
        let carry = self.record.carry.clone();
        self.record.updated_ms = feed::now().as_millis() as u64;
        let recorded = self.save(cx.hub) && {
            let prompt = self.prompt_line(cx.hub, &message, false);
            let running = RunEvent::Phase {
                phase: "running",
                on: None,
            };
            self.emit(cx.hub, running, prompt)
        };
        if !recorded {
            self.record = before;
            self.save(cx.hub);
            return Err(error::store(&self.record.conversation));
        }
        self.mark(cx.hub, &message.client_id, SendState::Accepted);
        if let Err(why) = self.deliver(cx, message, carry, out) {
            out.push_back(Out::Turn(Outcome::Failed(why)));
        }
        Ok(())
    }

    /// The message as the engine takes it: the pictures' bytes, and what a new session is handed.
    fn sent(&self, hub: &Hub, message: &Message, carry: Option<&str>) -> Message {
        let mut sent = self.loaded(hub, message.clone());
        if let Some(carry) = carry {
            sent.text = format!("{carry}\n\n{}", sent.text);
        }
        sent
    }

    /// A session to resume whose file the engine no longer has (removed with age, or never written before a crash)
    /// would refuse every message: start another, carrying the conversation.
    fn forget_lost_session(&mut self, hub: &Hub) {
        if self.engine.is_some() || !self.record.resumable {
            return;
        }
        let Some(session) = &self.record.session_id else {
            return;
        };
        if !handoff::session_lost(&commands::home(hub), &self.record.agent, session) {
            return;
        }
        // A new id: what the thread read of the lost one says nothing about this one's history.
        self.record.session_id = self.adapter.mints_session().then(uuid);
        self.record.resumable = false;
        self.record.imported = 0;
        let words = self.feed.words();
        self.record.carry = (!words.is_empty()).then(|| commands::carried(&words).0);
        self.say(hub, "session_lost", &[], Map::new());
    }

    /// The person is writing: the engine starts now, so the message does not wait for it. It is given nothing, and it
    /// ends like any idle one when no message comes. A folder not trusted starts nothing.
    pub(super) fn warm(&mut self, cx: &Cx<'_>, out: &mut Outs) {
        let session = self.record.session_id.as_deref().unwrap_or_default();
        if self.warmed
            || self.engine.is_some()
            || self.record.released
            || self.record.running.is_some()
            || self.releasing
            || cx.hub.chat.held()
            || self
                .adapter
                .args(session, self.record.resumable)
                .is_none()
            || commands::may_start(cx.hub, self).is_err()
            // The message starts another session and says so.
            || (self.record.resumable
                && handoff::session_lost(&commands::home(cx.hub), &self.record.agent, session))
        {
            return;
        }
        self.warmed = true;
        let mut hello = Outs::new();
        // What went wrong is said when the message is sent.
        if self.start_engine(cx, &mut hello).is_ok() {
            out.append(&mut hello);
            self.rest(cx);
        }
    }

    fn deliver(
        &mut self,
        cx: &Cx<'_>,
        message: Message,
        carry: Option<String>,
        out: &mut Outs,
    ) -> Result<(), String> {
        let sent = self.sent(cx.hub, &message, carry.as_deref());
        self.start_engine(cx, out)?;
        if let Some(args) = self.driver.turn_args(&sent) {
            self.spawn(cx, &args, false)?;
        }
        self.log(Input::Prompt(message, carry));
        self.driver.prompt(&sent, out);
        Ok(())
    }

    /// The engine that stays between turns, when there is none.
    fn start_engine(&mut self, cx: &Cx<'_>, out: &mut Outs) -> Result<(), String> {
        if self.engine.is_none() {
            let session = self.record.session_id.clone().unwrap_or_default();
            if let Some(args) = self.adapter.args(&session, self.record.resumable) {
                self.driver = driver_for(self.adapter, &self.record);
                self.spawn(cx, &args, true)?;
                self.log(Input::Start(self.choices()));
                let mut set = Outs::new();
                self.apply_choices(&mut set);
                // Before what `apply_choices` wrote.
                self.driver.hello(out);
                out.append(&mut set);
            } else {
                self.apply_choices(out);
            }
        }
        Ok(())
    }

    fn choices(&self) -> Vec<(Setting, String)> {
        [
            (Setting::Model, &self.record.model),
            (Setting::Effort, &self.record.effort),
            (Setting::Mode, &self.record.mode),
        ]
        .into_iter()
        .filter_map(|(what, value)| Some((what, value.clone()?)))
        .collect()
    }

    fn apply_choices(&mut self, out: &mut Outs) {
        for (what, value) in self.choices() {
            let _ = self.driver.set(what, &value, out);
        }
    }

    fn spawn(&mut self, cx: &Cx<'_>, args: &[String], piped: bool) -> Result<(), String> {
        let program = (self.bins)(&self.record.agent)?;
        self.epoch += 1;
        let (hub, chat, epoch) = (cx.hub.clone(), cx.chat.clone(), self.epoch);
        let mut args = args.to_vec();
        let mut cwd = self.record.cwd.clone();
        if self.adapter.starts_outside() {
            args.extend(["--cwd".into(), cwd.to_string_lossy().into_owned()]);
            cwd = record::root(&cx.hub.dir).join("launch");
            std::fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;
        }
        let news = move |news| chat.news(&hub, epoch, news);
        let kept = self.spawn_kept(cx, &program, &args, &cwd, piped, news.clone());
        let engine = match kept {
            Some(engine) => engine,
            None => Engine::spawn_for(
                Some(&self.record.conversation),
                &program,
                &args,
                &cwd,
                piped,
                epoch,
                news,
            )
            .map_err(|e| format!("{}: {e}", program.display()))?,
        };
        if let (Some(pid), Some(dir)) = (
            engine.pid,
            record::dir(&cx.hub.dir, &self.record.conversation),
        ) {
            handoff::keep_process(&dir, pid);
        }
        self.engine = Some(engine);
        self.save(cx.hub);
        Ok(())
    }

    /// The engine started in the keeper, so that it outlives this daemon. `None`: there is none, or it did not.
    #[cfg(unix)]
    fn spawn_kept(
        &mut self,
        cx: &Cx<'_>,
        program: &std::path::Path,
        args: &[String],
        cwd: &std::path::Path,
        piped: bool,
        news: impl Fn(News) + Send + 'static,
    ) -> Option<Engine> {
        let keeper = cx.hub.chat.keeper()?;
        let dir = record::dir(&cx.hub.dir, &self.record.conversation)?;
        let started = Journal::create(&dir, self.epoch, self.driver.snapshot()).and_then(|j| {
            let keep = super::engine::Keep {
                dir: &keeper,
                id: &held_id(&self.record.conversation),
                journal: Arc::new(Mutex::new(j)),
            };
            let chat = &self.record.conversation;
            Engine::spawn_kept(keep, chat, program, args, cwd, piped, self.epoch, news)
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
    fn spawn_kept(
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

    /// Do what the driver asked, and what that leads to.
    pub(super) fn drain(&mut self, cx: &Cx<'_>, mut out: Outs) {
        while let Some(next) = out.pop_front() {
            match next {
                Out::Write(frame) => {
                    if let Some(engine) = &self.engine {
                        engine.write(&frame);
                    }
                }
                Out::Event(event) => {
                    if let RunEvent::Child { id, state, .. } = &event {
                        self.child(id, *state);
                    }
                    self.emit(cx.hub, event, Map::new());
                }
                Out::Detail(event, detail) => {
                    self.emit(cx.hub, event, map("detail", detail));
                }
                Out::Pictured(event, detail, pictures) => {
                    self.emit_call(cx.hub, event, detail, &pictures);
                }
                Out::Peek { call_id, text } => {
                    let turn = self.turn();
                    self.feed.peek(cx.hub, &turn, &call_id, &text);
                }
                Out::Delta { id, text } => self.delta(cx, &id, &text),
                Out::Session(id) => {
                    if self.record.session_id.as_deref() != Some(&id) && !id.is_empty() {
                        self.record.session_id = Some(id);
                        self.save(cx.hub);
                    }
                }
                Out::Read(client) => {
                    self.record.resumable = true;
                    self.record.carry = None;
                    if self.steering.contains(&client) {
                        self.taken(cx.hub, &client);
                    }
                    self.mark(cx.hub, &client, SendState::Read);
                    self.save(cx.hub);
                }
                Out::Refused(client) => {
                    self.steering.retain(|id| *id != client);
                    self.queue_changed(cx.hub);
                }
                Out::Ask(ask) => self.ask(cx.hub, *ask),
                Out::AskGone(id) => {
                    let card = self.card(&id);
                    self.resolve(cx.hub, &card, "timeout", "none", Map::new());
                }
                Out::Options => {
                    let options = self.options_value();
                    self.say(cx.hub, "options", &[], map("options", options));
                }
                Out::Turn(outcome) => self.finish(cx, outcome, &mut out),
            }
        }
    }

    fn child(&mut self, id: &str, state: ItemState) {
        if matches!(state, ItemState::Running | ItemState::Waiting) {
            self.background.insert(id.into());
        } else {
            self.background.remove(id);
        }
    }

    /// The event of a call with its output; the pictures of the result become files and references.
    fn emit_call(&mut self, hub: &Hub, event: RunEvent, detail: Value, pictures: &[Value]) {
        let origin = match &event {
            RunEvent::ToolEnded { tool, .. } => tool.as_str(),
            _ => "",
        };
        let kept = self.keep(hub, pictures, origin);
        let mut extra = map("detail", detail);
        if !kept.is_empty() {
            extra.insert("pictures".into(), kept.into());
        }
        self.emit(hub, event, extra);
    }

    fn keep(&self, hub: &Hub, sources: &[Value], origin: &str) -> Vec<Value> {
        let Some(chat) = record::dir(&hub.dir, &self.record.conversation) else {
            return Vec::new();
        };
        sources
            .iter()
            .filter_map(|source| pictures::keep(&chat, source, origin))
            .collect()
    }

    /// The person's message as the thread shows it, its pictures kept.
    pub(super) fn prompt_line(
        &self,
        hub: &Hub,
        message: &Message,
        steer: bool,
    ) -> Map<String, Value> {
        let mut line = map(
            "prompt",
            json!({"client_id": message.client_id, "text": message.text, "steer": steer}),
        );
        let message = self.loaded(hub, message.clone());
        let sent: Vec<Value> = message
            .images
            .iter()
            .map(|i| json!({"data": i.data, "mime": i.mime}))
            .collect();
        let kept = self.keep(hub, &sent, "person");
        if !kept.is_empty() {
            line.insert("pictures".into(), kept.into());
        }
        line
    }

    fn delta(&mut self, cx: &Cx<'_>, id: &str, piece: &str) {
        let turn = self.turn();
        if self.feed.delta(cx.hub, &turn, id, piece) {
            let (hub, chat) = (cx.hub.clone(), cx.chat.clone());
            tokio::spawn(async move {
                tokio::time::sleep(crate::crew::stream::FLUSH_AFTER).await;
                chat.inner.lock().feed.flush(&hub);
            });
        }
    }

    /// The card of the engine's request `id`: named by the process too, so an answer to an earlier one's card never
    /// reaches this one.
    fn card(&self, id: &str) -> String {
        format!("{}-{id}", self.epoch)
    }

    fn ask(&mut self, hub: &Hub, mut ask: Ask) {
        // Kept on the card itself, so a client that opens the chat later reads the same.
        super::plan::fill(&self.record.cwd, &mut ask.show);
        let id = self.card(&ask.id);
        let mut card = ask.show.clone();
        card["id"] = id.clone().into();
        card["tool"] = ask.tool.clone().into();
        card["kind"] = if ask.question { "question" } else { "approval" }.into();
        let extra = map("ask", card);
        let (req, tool) = (id, ask.tool.clone());
        let on = if ask.question { "question" } else { "call" };
        self.asks.insert(req.clone(), ask);
        self.emit(
            hub,
            RunEvent::ApprovalHeld {
                req,
                tool,
                // No time limit: the engine waits for the person, as it does in its terminal.
                expires_at: 0,
            },
            extra,
        );
        self.phase(hub, "waiting", Some(on));
    }

    /// A card is over. `by`: who answered it.
    pub(super) fn resolve(
        &mut self,
        hub: &Hub,
        id: &str,
        decision: &str,
        source: &str,
        extra: Map<String, Value>,
    ) {
        if self.asks.remove(id).is_none() {
            return;
        }
        self.emit(
            hub,
            RunEvent::ApprovalResolved {
                req: id.into(),
                decision: decision.into(),
                source: source.into(),
            },
            extra,
        );
        if self.asks.is_empty() && self.record.running.is_some() {
            self.phase(hub, "running", None);
        }
    }

    pub(super) fn answer(
        &mut self,
        hub: &Hub,
        id: &str,
        answer: &Answer,
        by: &str,
        out: &mut Outs,
    ) -> bool {
        let Some(ask) = self.asks.get(id).cloned() else {
            return false;
        };
        self.log(Input::Answer {
            card: id.into(),
            answer: answer.clone(),
            by: by.into(),
        });
        let mut answer = answer.clone();
        // Only what the card named can be granted for more than this call.
        answer.always &= ask.show["always"] == true;
        self.driver.answer(&ask, &answer, out);
        let allowed = answer.allows(ask.question);
        let decision = if allowed { "allow" } else { "deny" };
        let mut extra = map("by", by.into());
        // Kept only where it reached the engine with the no.
        if let Some(why) = answer.why()
            && ask.show["takes_reason"] == true
        {
            extra.insert("reason".into(), why.into());
        }
        // What a question was answered with, for who opens the chat later.
        if allowed && ask.question {
            extra.insert("answers".into(), Value::Object(answer.answers));
        }
        self.resolve(hub, id, decision, "person", extra);
        true
    }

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
        self.log(Input::Steer(message.clone()));
        let sent = self.loaded(hub, message);
        let taken = self.driver.steer(&sent, out).is_ok();
        if taken {
            self.steering.push(id.into());
        }
        Ok(taken)
    }

    /// The running turn has the message: it leaves the queue for the thread.
    fn taken(&mut self, hub: &Hub, id: &str) {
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

    pub(super) fn set(&mut self, what: Setting, value: &str, out: &mut Outs) -> bool {
        if self.engine.is_none() {
            return true;
        }
        self.log(Input::Set(what, value.into()));
        self.driver.set(what, value, out).is_ok()
    }

    /// Interrupt the running turn; a process that does not end it is killed after [`STOP_GRACE`].
    pub(super) fn stop(&mut self, cx: &Cx<'_>, by: Option<&str>, out: &mut Outs) {
        if self.record.running.is_none() || self.stopping {
            return;
        }
        self.log(Input::Stop(by.map(Into::into)));
        self.stopping = true;
        // The interrupt drops a prompt that still waits for the engine: it was never written.
        if self.driver.unwritten()
            && let Some(running) = self.record.running.clone()
        {
            self.mark(cx.hub, &running, SendState::NotSent);
        }
        let asks: Vec<(String, Ask)> = self
            .asks
            .iter()
            .map(|(k, a)| (k.clone(), a.clone()))
            .collect();
        let cancel = Answer {
            cancel: true,
            ..Answer::default()
        };
        for (card, ask) in asks {
            self.driver.answer(&ask, &cancel, out);
            // The engine is told no; for the thread the card was closed by the Stop, and nobody denied anything.
            let source = match by {
                Some(by) if by.starts_with("agent:") => "agent",
                _ => "none",
            };
            let extra = by.map_or_else(Map::new, |by| map("by", by.into()));
            self.resolve(cx.hub, &card, "closed", source, extra);
        }
        self.driver.interrupt(out);
        let session = self.record.session_id.as_deref().unwrap_or_default();
        let per_turn = self.adapter.args(session, true).is_none();
        if per_turn && let Some(engine) = &self.engine {
            engine.kill();
        }
        self.stop_grace(cx);
    }

    fn stop_grace(&self, cx: &Cx<'_>) {
        let (chat, turn) = (cx.chat.clone(), self.turns);
        tokio::spawn(async move {
            tokio::time::sleep(STOP_GRACE).await;
            let inner = chat.inner.lock();
            if inner.stopping
                && inner.turns == turn
                && let Some(engine) = &inner.engine
            {
                engine.kill();
            }
        });
    }

    fn exited(
        &mut self,
        cx: &Cx<'_>,
        success: bool,
        code: Option<i32>,
        stderr: &str,
        out: &mut Outs,
    ) {
        // The keeper keeps the code of an engine that ended until this.
        if let Some(engine) = self.engine.take() {
            engine.kill();
        }
        self.background.clear();
        if let Some(dir) = record::dir(&cx.hub.dir, &self.record.conversation) {
            handoff::forget_process(&dir);
            journal::remove(&dir);
        }
        // Written to an engine that is gone without saying it took it: nobody knows. Never written: not sent.
        if let Some(running) = self.record.running.clone()
            && self.record.state_of(&running) == Some(SendState::Accepted)
        {
            let state = if self.driver.unwritten() {
                SendState::NotSent
            } else {
                SendState::Unknown
            };
            self.mark(cx.hub, &running, state);
        }
        self.save(cx.hub);
        let mut last = Outs::new();
        self.driver.eof(success, &mut last);
        let ended = last.iter().any(|o| matches!(o, Out::Turn(_)));
        out.append(&mut last);
        if ended || self.record.running.is_none() {
            return;
        }
        let why = stderr.lines().next().unwrap_or_default();
        out.push_back(Out::Turn(if self.stopping {
            Outcome::Stopped
        } else {
            let code = code.map(|c| c.to_string());
            let mut params = vec![("why", why)];
            if let Some(code) = &code {
                params.push(("code", code));
            }
            self.say(cx.hub, "engine_exited", &params, Map::new());
            Outcome::Failed(why.into())
        }));
    }

    fn finish(&mut self, cx: &Cx<'_>, outcome: Outcome, out: &mut Outs) {
        let Some(running) = self.record.running.clone() else {
            return;
        };
        self.feed.close(cx.hub);
        let waiting: Vec<String> = self.asks.keys().cloned().collect();
        for id in waiting {
            self.asks.remove(&id);
            self.emit(
                cx.hub,
                RunEvent::ApprovalResolved {
                    req: id,
                    decision: "timeout".into(),
                    source: "none".into(),
                },
                Map::new(),
            );
        }
        let unread = matches!(
            self.record.state_of(&running),
            Some(SendState::Accepted | SendState::NotSent | SendState::Unknown)
        );
        let phase = match &outcome {
            Outcome::Done => "done",
            Outcome::Stopped => {
                if self.record.state_of(&running) == Some(SendState::Accepted) {
                    self.mark(cx.hub, &running, SendState::Unknown);
                }
                "cancelled"
            }
            Outcome::Failed(why) => {
                if self.record.state_of(&running) == Some(SendState::Accepted) {
                    self.mark(cx.hub, &running, SendState::NotSent);
                }
                self.say(cx.hub, "turn_failed", &[("why", why)], Map::new());
                "failed"
            }
        };
        // An engine that never took the message may be stuck starting: the next one gets a new process.
        if unread
            && outcome != Outcome::Done
            && let Some(engine) = self.take_engine()
        {
            engine.kill();
        }
        self.phase(cx.hub, phase, None);
        self.record.running = None;
        self.record.sending = None;
        self.stopping = false;
        // Steers the turn ended without wait like any other message. The engine may still hold them, and would run
        // them by itself: it does not live on.
        if !std::mem::take(&mut self.steering).is_empty()
            && let Some(engine) = self.take_engine()
        {
            engine.kill();
        }
        if outcome != Outcome::Done {
            self.record.paused = !self.record.queue.is_empty();
        }
        // The turn is recorded as over before the journal forgets it.
        if let Some(journal) = self.journal() {
            self.save(cx.hub);
            journal.lock().checkpoint(self.driver.snapshot());
        }
        cx.chat.ended.send_modify(|n| *n += 1);
        let waiting = !self.record.queue.is_empty();
        // The folder, or a terminal, may have changed since, or hostd is on its way out: the queue then waits for the
        // person.
        if waiting
            && !self.releasing
            && (cx.hub.chat.held() || commands::may_start(cx.hub, self).is_err())
        {
            self.record.paused = true;
        }
        if !self.releasing && !self.record.paused && waiting {
            self.next(cx, out);
        } else {
            if waiting {
                self.queue_changed(cx.hub);
            }
            self.save(cx.hub);
            self.rest(cx);
        }
    }

    /// An engine nothing was asked of for a while is ended; the next message resumes its session.
    fn rest(&self, cx: &Cx<'_>) {
        if self.engine.is_none() {
            return;
        }
        let (chat, turn) = (cx.chat.clone(), self.turns);
        let after = cx.hub.chat.idle_after();
        tokio::spawn(async move {
            let engine = loop {
                tokio::time::sleep(after).await;
                let mut inner = chat.inner.lock();
                if inner.turns != turn || inner.record.running.is_some() {
                    return;
                }
                // Work still in the background: look again later.
                if inner.background.is_empty() {
                    inner.warmed = false;
                    break inner.take_engine();
                }
            };
            if let Some(engine) = engine {
                engine.end(STOP_GRACE).await;
            }
        });
    }

    /// The message with the bytes of its pictures, as the engine takes it.
    pub(super) fn loaded(&self, hub: &Hub, mut message: Message) -> Message {
        let chat = record::dir(&hub.dir, &self.record.conversation).unwrap_or_default();
        for image in &mut message.images {
            if let Some(hash) = &image.hash {
                let file = pictures::read(&chat, hash, false);
                image.data = file["data"].as_str().unwrap_or_default().into();
            }
        }
        message.images.retain(|i| !i.data.is_empty());
        message
    }

    /// Go on with another engine: the next message starts a session of it.
    pub(super) fn change_engine(&mut self, adapter: &'static dyn Adapter) {
        self.adapter = adapter;
        self.driver = driver_for(adapter, &self.record);
    }

    /// Take the engine away to end it: nothing it says after this is heard.
    pub(super) fn take_engine(&mut self) -> Option<Engine> {
        self.background.clear();
        self.engine.take()
    }
}

/// The keeper's name for the engine of a chat.
#[cfg(unix)]
fn held_id(conversation: &str) -> String {
    format!("chat-{conversation}")
}
