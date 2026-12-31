//! One chat: its record, its live events, its engine process and the turn that runs. Every change happens under the
//! chat's lock, so events leave in the order things happened.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, watch};

use super::acp_host::Shells;
use super::adapter::{Adapter, AdapterRef};
use super::commands;
use super::driver::{Answer, Ask, Driver, Message, Out, Outcome, Outs, Setting, notice, uuid};
use super::engine::{Engine, News};
use super::error;
use super::feed::{self, Feed};
use super::handoff;
use super::journal::{self, Input};
use super::marks;
use super::menu;
use super::models;
use super::pictures;
use super::record::{self, Log, Record, SendState, Tell};
use super::upload;
use crate::engine_events::{ItemState, RunEvent};
use crate::server::Hub;
use atlas_core::progress::Failure;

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
    pub adapter: AdapterRef,
    pub(super) driver: Box<dyn Driver>,
    /// The raw frames, for the debug view.
    pub frames: Log,
    /// A release waits for the running turn: the queue does not go on.
    pub releasing: bool,
    pub engine: Option<Engine>,
    /// The cards that wait, by id.
    pub asks: HashMap<String, Ask>,
    pub stopping: bool,
    pub(super) epoch: u64,
    /// Messages added to the running turn that the engine has not taken yet, by client id. Each stays in the queue
    /// until it is taken: on disk, and ours again if the turn ends without it.
    pub(super) steering: Vec<String>,
    /// Who waits for the engine's word on a helper's message is woken.
    pub(super) told: Arc<Notify>,
    /// Sub-agents and background work the engine says are still alive.
    pub(super) background: std::collections::HashSet<String>,
    /// The commands hostd runs for the engine (ACP).
    pub(super) shells: Shells,
    /// The turns started: a late timer acts only on its own.
    pub(super) turns: u64,
    /// The engine was started for a message not sent yet: once for each, so one that dies is not started at every pause.
    pub(super) warmed: bool,
    /// An input of the journal is applied again: it is not logged a second time.
    pub(super) redoing: bool,
    /// A push of a side question's words is on its way.
    pub(super) aside_due: bool,
    /// The engine that was given the side question.
    pub(super) aside_epoch: u64,
    pub(super) bins: Arc<Bins>,
}

/// `known`: the commands to offer until the engine says its own.
pub(super) fn driver_for(
    adapter: &dyn Adapter,
    record: &Record,
    known: Vec<menu::CommandInfo>,
) -> Box<dyn Driver> {
    let session = record
        .resumable
        .then(|| record.session_id.clone())
        .flatten();
    let mut driver = adapter.driver(record.cwd.clone(), session);
    driver.expect(known);
    driver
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

pub(super) fn map(key: &str, value: Value) -> Map<String, Value> {
    Map::from_iter([(key.to_string(), value)])
}

impl Chat {
    /// A chat from its record. One whose turn was running when a hostd stopped is told as failed here.
    pub(super) fn new(
        hub: &Arc<Hub>,
        adapter: AdapterRef,
        record: Record,
        bins: Arc<Bins>,
    ) -> Arc<Self> {
        let dir = record::dir(&hub.dir, &record.conversation).unwrap_or_default();
        let inner = Inner {
            feed: Feed::open(record.conversation.clone(), &dir),
            frames: Log::frames(&dir),
            releasing: false,
            driver: driver_for(
                adapter.as_ref(),
                &record,
                models::commands(&hub.dir, &record.agent),
            ),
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
            aside_due: false,
            aside_epoch: 0,
            steering: Vec::new(),
            told: Default::default(),
            background: Default::default(),
            shells: Default::default(),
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
        inner.settle_asides(&cx);
        // What the person did is applied, the frames it made in the journal.
        if let Some(journal) = inner.journal() {
            journal.lock().done();
        }
        result
    }

    pub(super) fn news(self: &Arc<Self>, hub: &Arc<Hub>, epoch: u64, news: News) {
        // The chat is free between two lines, as it is for an engine read line by line: whoever asks for the thread
        // does not wait for all that one read brought.
        if matches!(news, News::Journaled) {
            while self.with(hub, |inner, cx, _| {
                inner.engine.as_ref().is_some_and(|e| e.epoch == epoch) && inner.pump_line(cx)
            }) {}
            return;
        }
        self.with(hub, |inner, cx, out| {
            if inner.engine.as_ref().is_none_or(|e| e.epoch != epoch) {
                return;
            }
            match news {
                News::Line(line) => inner.line(&line, out),
                News::Journaled => {}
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
    pub(super) fn frame(&mut self, line: &str) {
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

    pub(super) fn turn(&self) -> String {
        self.record.running.clone().unwrap_or_default()
    }

    /// `false`: the event was not recorded (the feed said why).
    pub(super) fn emit(&mut self, hub: &Hub, event: RunEvent, extra: Map<String, Value>) -> bool {
        let turn = self.turn();
        self.feed.emit(hub, &turn, &event, extra).is_ok()
    }

    pub(super) fn phase(&mut self, hub: &Hub, phase: &'static str, on: Option<&'static str>) {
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

    /// `steering`: the ones of `items` given to the running turn, which has not said it took them.
    pub(super) fn queue_value(&self) -> Value {
        json!({"items": self.record.queue, "paused": self.record.paused, "steering": self.steering})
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

    /// Start the turn of the first message that waits.
    pub(super) fn next(&mut self, cx: &Cx<'_>, out: &mut Outs) {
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
        self.drop_tells(hub);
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
        mut message: Message,
        out: &mut Outs,
    ) -> Result<(), Failure> {
        upload::present(cx.hub, self, &message)?;
        message.about = marks::about(cx.hub, &message.text);
        self.forget_lost_session(cx.hub);
        let before = self.record.clone();
        self.turns += 1;
        self.warmed = false;
        self.stopping = false;
        if self.record.title.is_none() {
            self.record.title = super::record::title_of(&message.text);
        }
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
    pub(super) fn sent(&self, hub: &Hub, message: &Message, carry: Option<&str>) -> Message {
        let mut sent = self.loaded(hub, message.clone());
        if let Some(carry) = carry {
            sent.text = format!("{carry}\n\n{}", sent.text);
        }
        sent
    }

    /// A session to resume whose file the engine no longer has (removed with age, or never written before a crash), or
    /// has for a folder that is gone, would refuse every message: start another, carrying the conversation.
    pub(super) fn forget_lost_session(&mut self, hub: &Hub) {
        if self.engine.is_some() || !self.record.resumable {
            return;
        }
        let Some(session) = &self.record.session_id else {
            return;
        };
        let Some(why) = self.unusable(hub, session) else {
            return;
        };
        // A new id: what the thread read of the lost one says nothing about this one's history.
        self.record.session_id = self.adapter.mints_session().then(uuid);
        self.record.resumable = false;
        self.record.imported = 0;
        let words = self.feed.words();
        self.record.carry = (!words.is_empty()).then(|| commands::carried(&words).0);
        self.say(hub, why, &[], Map::new());
    }

    /// Why the engine cannot go on with `session`, as the notice that says so.
    fn unusable(&self, hub: &Hub, session: &str) -> Option<&'static str> {
        let (home, agent) = (commands::home(hub), &self.record.agent);
        if handoff::session_lost(&home, agent, session) {
            return Some("session_lost");
        }
        handoff::session_moved(&home, agent, session, &self.record.cwd).then_some("session_moved")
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
            || (self.record.resumable && self.unusable(cx.hub, session).is_some())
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

    pub(super) fn deliver(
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
    pub(super) fn start_engine(&mut self, cx: &Cx<'_>, out: &mut Outs) -> Result<(), String> {
        if self.engine.is_none() {
            let session = self.record.session_id.clone().unwrap_or_default();
            if let Some(args) = self.adapter.args(&session, self.record.resumable) {
                let known = self.options().commands.clone();
                self.driver = driver_for(self.adapter.as_ref(), &self.record, known);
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

    pub(super) fn choices(&self) -> Vec<(Setting, String)> {
        [
            (Setting::Model, &self.record.model),
            (Setting::Effort, &self.record.effort),
            (Setting::Mode, &self.record.mode),
        ]
        .into_iter()
        .filter_map(|(what, value)| Some((what, value.clone()?)))
        .collect()
    }

    pub(super) fn apply_choices(&mut self, out: &mut Outs) {
        for (what, value) in self.choices() {
            let _ = self.driver.set(what, &value, out);
        }
    }

    pub(super) fn spawn(
        &mut self,
        cx: &Cx<'_>,
        args: &[String],
        piped: bool,
    ) -> Result<(), String> {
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
        let kept = self
            .adapter
            .survives()
            .then(|| self.spawn_kept(cx, &program, &args, &cwd, piped, news.clone()))
            .flatten();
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
                Out::Pictured(event, mut detail, pictures) => {
                    self.shell_output(&mut detail);
                    self.emit_call(cx.hub, event, detail, &pictures);
                }
                Out::NoResume => self.no_resume(cx.hub),
                Out::Client(request) => self.client_request(cx, &request),
                Out::Shell { call_id, terminal } => self.shell_shown(cx.hub, &call_id, &terminal),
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
                Out::Read(client) if self.answered_tell(cx.hub, &client, true) => {}
                Out::Refused(client) if self.answered_tell(cx.hub, &client, false) => {}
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
                Out::Ask(ask) => self.ask(cx.hub, *ask, &mut out),
                Out::AskGone(id) => {
                    let card = self.card(&id);
                    self.resolve(cx.hub, &card, "timeout", "none", Map::new());
                }
                Out::Options => {
                    let options = self.options_value();
                    self.say(cx.hub, "options", &[], map("options", options));
                }
                Out::Aside(id, told) => self.aside_told(cx, &id, told, &mut out),
                Out::Turn(outcome) => self.finish(cx, outcome, &mut out),
            }
        }
    }

    pub(super) fn child(&mut self, id: &str, state: ItemState) {
        if matches!(state, ItemState::Running | ItemState::Waiting) {
            self.background.insert(id.into());
        } else {
            self.background.remove(id);
        }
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

    pub(super) fn delta(&mut self, cx: &Cx<'_>, id: &str, piece: &str) {
        let turn = self.turn();
        if self.feed.delta(cx.hub, &turn, id, piece) {
            let (hub, chat) = (cx.hub.clone(), cx.chat.clone());
            tokio::spawn(async move {
                tokio::time::sleep(crate::crew::stream::FLUSH_AFTER).await;
                chat.inner.lock().feed.flush(&hub);
            });
        }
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

    /// The engine took a helper's words, which then stand in the thread, or refused them. `false`: `id` is no such
    /// message.
    fn answered_tell(&mut self, hub: &Hub, id: &str, taken: bool) -> bool {
        let Some(at) = self.record.tells.iter().position(|t| t.client_id == id) else {
            return false;
        };
        let tell = self.record.tells.remove(at);
        if taken {
            let line = map(
                "prompt",
                json!({"client_id": tell.client_id, "text": tell.text, "steer": true, "parent": tell.helper}),
            );
            let params = [("helper".to_string(), tell.helper)].into();
            let told = RunEvent::Notice {
                code: "told".into(),
                params,
            };
            self.emit(hub, told, line);
        }
        self.mark(
            hub,
            id,
            if taken {
                SendState::Read
            } else {
                SendState::NotSent
            },
        );
        self.save(hub);
        self.told.notify_waiters();
        true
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

    pub(super) fn stop_grace(&self, cx: &Cx<'_>) {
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

    pub(super) fn exited(
        &mut self,
        cx: &Cx<'_>,
        success: bool,
        code: Option<i32>,
        stderr: &str,
        out: &mut Outs,
    ) {
        if let Some(engine) = self.engine.take() {
            // Its journal stays until its turn is recorded as over: a hostd killed before then applies this end again,
            // and what it had made of it is not made twice.
            if let Some(journal) = engine.journal() {
                let key = format!("{}.exit", journal.lock().epoch());
                self.feed.resume(key);
            }
            engine.kill();
        }
        self.background.clear();
        self.shells = Default::default();
        self.drop_tells(cx.hub);
        if let Some(dir) = record::dir(&cx.hub.dir, &self.record.conversation) {
            handoff::forget_process(&dir);
            if self.record.running.is_none() {
                journal::remove(&dir);
            }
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

    pub(super) fn finish(&mut self, cx: &Cx<'_>, outcome: Outcome, out: &mut Outs) {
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
        self.shells.forget_released();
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
        } else if let Some(dir) = record::dir(&cx.hub.dir, &self.record.conversation)
            && self.engine.is_none()
            && journal::exists(&dir)
        {
            self.save(cx.hub);
            journal::remove(&dir);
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
    pub(super) fn rest(&self, cx: &Cx<'_>) {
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
                if inner.background.is_empty() && !inner.asking() {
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
    pub(super) fn change_engine(&mut self, hub: &Hub, adapter: AdapterRef) {
        let known = models::commands(&hub.dir, &self.record.agent);
        self.driver = driver_for(adapter.as_ref(), &self.record, known);
        self.adapter = adapter;
    }

    /// Take the engine away to end it: nothing it says after this is heard.
    pub(super) fn take_engine(&mut self) -> Option<Engine> {
        self.told.notify_waiters();
        self.background.clear();
        self.shells = Default::default();
        self.engine.take()
    }
}
