//! One way out for everything a crew tells its owner (N1, #691): [`notify`] takes a [`Report`] and decides, from the
//! `notify` section of the crew's policy file ([`policy`]), who hears it, when, and how often.
//!
//! Every place that used to send by itself builds a report instead: a task's end (`runner::outcome`), a task parked on
//! a card (`runner::action::park_task`, the dropped-start card of `triggers::gate`), a tool call waiting for a person
//! (`hub::forward_approvals`), an unanswered one (`approval`), an `ask_user` (`agents::hook_server`). Nothing else calls
//! `TelegramBridge::send_*` or `push::notify`: those are the transport this module drives. (A plain agent pane on a
//! Mac has no crewmate and no task: `agents::push` keeps its own per-pane tracker and uses the same relay transport.)
//!
//! | category    | what it is                                                           | default channels   |
//! |-------------|----------------------------------------------------------------------|--------------------|
//! | `done`      | a task ended `done`                                                  | Telegram, push     |
//! | `quiet`     | a task ended `done` with nothing to report (`outcome: quiet`, W1)    | nobody             |
//! | `failed`    | a task ended `failed`; a tool call denied because nobody answered    | Telegram, push     |
//! | `needs_you` | a decision: a held tool call, a parked card, an `ask_user`           | Telegram, push     |
//! | `budget`    | a crewmate used up a daily limit (`crew::budget`), once per crewmate per day | Telegram, push |
//! | `digest`    | a periodic summary                                                   | Telegram           |
//! | `people`    | someone joined the crew with an invite (#1313)                      | Telegram, push     |
//!
//! # What [`State`] does with a report
//!
//! * a category with no channel sends nothing (`quiet` by default);
//! * quiet hours hold what the policy lists (default `done`, `digest`) and deliver one message per key when they end;
//!   a decision (`needs_you`, or any report that [requires one](Report::decision_required)) is never held;
//! * the first report of a key goes out at once and opens its window; the rest of the window is counted, and one
//!   message with the count ("failed 10 times in the last minute") follows when the window ends; a decision is told
//!   once per key and window, never folded into a count;
//! * one crewmate sends at most `max_per_window` messages per window (decisions excepted); the reports past it are
//!   counted as above and none is lost;
//! * a push is `{kind}` and nothing else (never a title, a prompt or a reply), and one crewmate pushes one kind at
//!   most every 30 seconds (the cooldown of `agents::push`).
//!
//! Time is an argument of [`State`]; production reads [`now`], a test sets [`TEST_CLOCK`] for its own runtime.

pub(crate) mod policy;
mod state;
pub(crate) mod text;

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Weak;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::state::{Out, Span, State};
use crate::crew::delivery::{self, Delivery, DeliveryState, reason};
use crate::crew::ended::{Cause, Ended};
use crate::crew::refusals::Need;
use crate::crew::routing;
use crate::crew::store::{Outcome, Task, TaskAction, TaskState};
use crate::crew::telegram::{CardBody, CardButtons, To, Track};
use crate::server::Hub;

/// How often [`start`]'s loop looks for windows that ended and quiet hours that are over.
const SWEEP_EVERY: Duration = Duration::from_secs(5);

/// The weight of a report: who should hear it and how soon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Category {
    Done,
    Quiet,
    Failed,
    NeedsYou,
    Budget,
    Digest,
    /// A person joined the crew with an invite (#1313).
    People,
}

impl Category {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Category::Done => "done",
            Category::Quiet => "quiet",
            Category::Failed => "failed",
            Category::NeedsYou => "needs_you",
            Category::Budget => "budget",
            Category::Digest => "digest",
            Category::People => "people",
        }
    }

    /// The `kind` a push of this category carries (`services/push-relay`); `None`: no push is ever made for it.
    pub(crate) fn push_kind(self) -> Option<&'static str> {
        match self {
            Category::Done => Some("task_done"),
            Category::Failed => Some("task_failed"),
            Category::NeedsYou => Some("needs_you"),
            Category::Budget => Some("budget"),
            Category::Digest => Some("digest"),
            Category::People => Some("member_joined"),
            Category::Quiet => None,
        }
    }
}

/// What a report carries for the channel that can show it: Telegram only. A push never carries any of it.
#[derive(Debug, Clone)]
pub(crate) enum Body {
    /// The end of a task: what the engine answered, or why it failed.
    Outcome {
        result: Option<String>,
        error: Option<String>,
        /// Why it stopped, said for a task nobody typed (an automation, a chain, a GitHub event).
        ended: Option<Box<Ended>>,
        /// The task was read-only (`crew::read_only`): how many calls hostd refused it. `None` for a task that was not.
        read_only: Option<u32>,
    },
    /// A tool call that waits for a person (Allow / Deny buttons).
    Approval {
        tool: String,
        input: Value,
        /// `(bytes, sha256)` of an input too large for the event, which is not in `input`: a chat cannot show it, so it
        /// offers no Allow.
        omitted: Option<(u64, String)>,
        req: String,
        /// The hash of the call the message shows: a tap answers that call and no other.
        action_hash: String,
    },
    /// A task parked on a card.
    Card(TaskAction),
    /// A tool call denied because nobody answered.
    Unanswered { tool: String },
    /// The agent asked the owner a question (`ask_user`).
    Ask { question: String },
    /// A tool of the task keeps being refused (`crew::refusals`).
    Need(Need),
    /// A crewmate used up a daily limit (`crew::budget`): the limit, with what was used and allowed in its unit.
    Budget { limit: String, used: f64, max: f64 },
    /// A crewmate's engine account was at its plan limit (`crew::engine_accounts`): the task moved from `from` to `to`
    /// (labels; empty for the default sign-in) or, with `to` empty, waits for the first account to return at `until`
    /// (unix seconds).
    Accounts {
        engine: String,
        from: String,
        to: String,
        until: u64,
    },
    /// An engine account passed 90% of a plan window (`crew::plan_usage`); `account` is its label (or omp's provider),
    /// empty for the default sign-in.
    Plan {
        engine: String,
        account: String,
        window: String,
        used_pct: u32,
        resets_at: Option<u64>,
    },
    /// Nothing typed: the report's `title` is the text. What a digest carries (`Report::digest`).
    None,
}

/// A tool call that waits for a person, as the agent event names it (`req` is its request id).
pub(crate) struct Approval<'a> {
    pub tool: &'a str,
    pub input: &'a Value,
    /// `(bytes, sha256)` of an input the event left out because it was too large (`tool_input_omitted`).
    pub omitted: Option<(u64, &'a str)>,
    pub req: &'a str,
    /// The hash of the call, so a tap answers that call and no other.
    pub action_hash: &'a str,
}

/// One thing the owner may need to hear.
#[derive(Debug, Clone)]
pub(crate) struct Report {
    pub category: Category,
    /// The task it is about, `""` for a report that has none.
    pub task_id: String,
    pub crewmate_id: String,
    /// The crewmate's name, as people know it.
    pub crewmate: String,
    /// One line naming what happened, for a report with no typed [`Body`] (a budget stop, a digest). Never pushed.
    pub title: String,
    /// A person has to decide before the work goes on: never held by quiet hours, never folded into a count.
    pub decision_required: bool,
    /// What makes two reports the same news: the crewmate and a trigger, a task, a request or a card.
    pub key: String,
    pub body: Body,
    /// The member a question is for (`ask_user {member}`), by id: they are asked first (`crew::routing`).
    pub addressed: Option<String>,
}

impl Report {
    /// A decision: `needs_you`, or any report that says it needs one.
    pub(crate) fn urgent(&self) -> bool {
        self.category == Category::NeedsYou || self.decision_required
    }

    /// What answers it: the request of a held call, the task of a card, the id of an `ask_user`. `None` for a report
    /// nobody answers (a result, a digest) and for a decision that is settings (a budget stop, containers).
    pub(crate) fn subject(&self) -> Option<&str> {
        match &self.body {
            Body::Approval { req, .. } => Some(req),
            Body::Card(_) if !self.task_id.is_empty() => Some(&self.task_id),
            Body::Ask { .. } => self.key.rsplit(':').next(),
            _ => None,
        }
    }

    /// Why the task it is about failed, when that is known.
    pub(crate) fn cause(&self) -> Option<Cause> {
        match &self.body {
            Body::Outcome { ended, .. } => ended.as_ref().map(|e| e.class),
            _ => None,
        }
    }

    /// How `task` ended: `None` for an ending nobody is told about (cancelled, or a state that is not an end).
    /// A quiet end is a `quiet` report: it reaches nobody under the default policy, through the same path.
    pub(crate) fn outcome(crewmate_id: &str, crewmate: &str, task: &Task) -> Option<Self> {
        let category = match (task.state, task.outcome) {
            (TaskState::Done, Some(Outcome::Quiet)) => Category::Quiet,
            (TaskState::Done, None) => Category::Done,
            (TaskState::Failed, _) => Category::Failed,
            _ => return None,
        };
        // A burst of one automation is one piece of news; a task of its own is its own.
        let source = task.trigger_id.as_deref().unwrap_or(&task.id);
        Some(Self {
            category,
            task_id: task.id.clone(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: false,
            key: format!("{crewmate_id}:{source}"),
            body: Body::Outcome {
                result: task.result.clone(),
                error: task.error.clone(),
                ended: task
                    .ended_because
                    .clone()
                    .filter(|_| {
                        task.trigger_id.is_some() || !task.chain.is_empty() || task.origin.is_some()
                    })
                    .map(Box::new),
                read_only: task.read_only.then_some(task.read_only_refused),
            },
            addressed: None,
        })
    }

    /// `task` parked on `action`: a card the owner answers.
    pub(crate) fn parked(
        crewmate_id: &str,
        crewmate: &str,
        task: &Task,
        action: &TaskAction,
    ) -> Self {
        // The same card again is a replay; another card of the same task is news.
        let mut h = DefaultHasher::new();
        serde_json::to_string(action)
            .unwrap_or_default()
            .hash(&mut h);
        Self {
            category: Category::NeedsYou,
            task_id: task.id.clone(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: true,
            key: format!("card:{crewmate_id}:{}:{:x}", task.id, h.finish()),
            body: Body::Card(action.clone()),
            addressed: None,
        }
    }

    /// A tool of `task_id` keeps being refused and `need` says what would unblock it. Told once; nothing waits on it.
    pub(crate) fn needs(crewmate_id: &str, crewmate: &str, task_id: &str, need: Need) -> Self {
        Self {
            category: Category::NeedsYou,
            task_id: task_id.to_string(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: false,
            key: format!("needs:{crewmate_id}:{task_id}:{}", need.what),
            body: Body::Need(need),
            addressed: None,
        }
    }

    /// A tool call of `task_id` that waits for a person.
    pub(crate) fn approval(
        crewmate_id: &str,
        crewmate: &str,
        task_id: &str,
        call: &Approval<'_>,
    ) -> Self {
        Self {
            category: Category::NeedsYou,
            task_id: task_id.to_string(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: true,
            key: format!("approval:{crewmate_id}:{}", call.req),
            body: Body::Approval {
                tool: call.tool.to_string(),
                input: call.input.clone(),
                omitted: call.omitted.map(|(n, sha)| (n, sha.to_string())),
                req: call.req.to_string(),
                action_hash: call.action_hash.to_string(),
            },
            addressed: None,
        }
    }

    /// `crewmate_id` is at `stop`, one of its daily limits: a decision (raise it, or leave it), so it is never held by
    /// quiet hours. One piece of news per crewmate per day.
    pub(crate) fn budget(
        crewmate_id: &str,
        crewmate: &str,
        task_id: &str,
        stop: &crate::crew::budget::Stop,
    ) -> Self {
        Self {
            category: Category::Budget,
            task_id: task_id.to_string(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: true,
            key: format!("budget:{crewmate_id}:{}", stop.day),
            body: Body::Budget {
                limit: stop.limit.name().to_string(),
                used: stop.used,
                max: stop.max,
            },
            addressed: None,
        }
    }

    /// An account passed 90% of a plan window: not a decision, so quiet hours hold it; `window` names the account, the
    /// window and its reset, so it is said once.
    pub(crate) fn plan(crewmate_id: &str, crewmate: &str, body: Body, window: &str) -> Self {
        Self {
            category: Category::Budget,
            task_id: String::new(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: false,
            key: format!("plan:{window}"),
            body,
            addressed: None,
        }
    }

    /// A crewmate moved to another engine account because one was at its plan limit, or waits because all are. Not a
    /// decision, so quiet hours hold it; one piece of news per crewmate per day.
    pub(crate) fn accounts(
        crewmate_id: &str,
        crewmate: &str,
        task_id: &str,
        body: Body,
        day: &str,
    ) -> Self {
        Self {
            category: Category::Budget,
            task_id: task_id.to_string(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: false,
            key: format!("accounts:{crewmate_id}:{day}"),
            body,
            addressed: None,
        }
    }

    /// The digest `id` for the period ending `until` (`crew::digest`): `title` is the whole text, already in the server's
    /// language. Never a decision, so quiet hours hold it; one piece of news per digest and period.
    pub(crate) fn digest(id: &str, until: u64, title: String) -> Self {
        Self {
            category: Category::Digest,
            task_id: String::new(),
            crewmate_id: String::new(),
            crewmate: String::new(),
            title,
            decision_required: false,
            key: format!("digest:{id}:{until}"),
            body: Body::None,
            addressed: None,
        }
    }

    /// A tool call that nobody answered and was denied.
    pub(crate) fn unanswered(crewmate_id: &str, crewmate: &str, task_id: &str, tool: &str) -> Self {
        Self {
            category: Category::Failed,
            task_id: task_id.to_string(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: false,
            key: format!("unanswered:{crewmate_id}:{task_id}:{tool}"),
            body: Body::Unanswered {
                tool: tool.to_string(),
            },
            addressed: None,
        }
    }

    /// The agent of `task_id` asked `question` (`ask_user`, `ask_id`).
    pub(crate) fn ask(
        crewmate_id: &str,
        crewmate: &str,
        task_id: &str,
        ask_id: &str,
        question: &str,
        member: Option<&str>,
    ) -> Self {
        Self {
            category: Category::NeedsYou,
            task_id: task_id.to_string(),
            crewmate_id: crewmate_id.to_string(),
            crewmate: crewmate.to_string(),
            title: String::new(),
            decision_required: true,
            key: format!("ask:{crewmate_id}:{ask_id}"),
            body: Body::Ask {
                question: question.to_string(),
            },
            addressed: member.map(str::to_string),
        }
    }

    /// A person joined the server with an invite. Never a decision (nothing waits on it), so quiet hours do not hold it
    /// unless the policy says so; one piece of news per member.
    pub(crate) fn joined(title: String, member: &str) -> Self {
        Self {
            category: Category::People,
            task_id: String::new(),
            crewmate_id: String::new(),
            crewmate: String::new(),
            title,
            decision_required: false,
            key: format!("joined:{member}"),
            body: Body::None,
            addressed: None,
        }
    }
}

/// Tell the owner who joined (and the operators who are connected hear it live: `events::member_joined`).
pub(crate) fn member_joined(hub: &Hub, m: &crate::crew::members::Member) {
    let lang = hub.crew.telegram.lang();
    let role = match m.role {
        crate::crew::members::Role::Viewer => atlas_i18n::t_in!(lang, "crew_telegram_role_viewer"),
        _ => atlas_i18n::t_in!(lang, "crew_telegram_role_operator"),
    };
    let title = atlas_i18n::t_in!(
        lang,
        "crew_telegram_member_joined",
        name = m.name.as_str(),
        server = crate::server::hostname(),
        role = role
    );
    notify(hub, Report::joined(title, &m.id));
}

/// What [`notify`] remembers: held reports, windows, rate and push cooldowns, for each person it tells (`owner`, or a
/// member's id): one person's burst window is not another's.
#[derive(Default)]
pub(crate) struct Notifier {
    states: Mutex<HashMap<String, State>>,
}

impl Notifier {
    fn with<R>(&self, who: &str, f: impl FnOnce(&mut State) -> R) -> R {
        f(self.states.lock().entry(who.to_string()).or_default())
    }
}

#[cfg(all(test, unix))]
impl Notifier {
    /// Reports counted into open windows, and keys held by quiet hours: what a test waits on instead of a pause.
    pub(crate) fn waiting(&self) -> (u32, usize) {
        self.states
            .lock()
            .values()
            .map(State::waiting)
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    }
}

/// The clock of the runtime that set it, for tests: unix seconds.
#[cfg(test)]
pub(crate) static TEST_CLOCK: crate::crew::test_scope::PerRuntime<
    std::sync::Arc<std::sync::atomic::AtomicU64>,
> = crate::crew::test_scope::PerRuntime::new();

/// Unix seconds now: the real clock, or the test's own.
pub(crate) fn now() -> u64 {
    #[cfg(test)]
    if let Some(c) = TEST_CLOCK.get() {
        return c.load(std::sync::atomic::Ordering::SeqCst);
    }
    crate::crew::now_s()
}

/// Tell the people `report` is for what it says, as the policy allows: on a server with no member that is the owner,
/// through every channel, as it always was; with members `crew::routing` says who (the creator of a task and who follows
/// it, whoever can answer a card) and each is told under their own notification settings. The one call every send of the
/// crew goes through.
pub(crate) fn notify(hub: &Hub, report: Report) {
    let settings = hub.crew.policy.notify_settings();
    let now = now();
    let route = routing::route(hub, &settings, &report);
    routing::offered(hub, &report, &route, now);
    for who in &route.to {
        tell(hub, &settings, who, report.clone(), now);
    }
}

/// `report` to one person: their settings over the server's, their own windows, their own chats and phones.
pub(crate) fn tell(hub: &Hub, server: &policy::Settings, who: &str, report: Report, now: u64) {
    let mine = routing::settings_of(hub, server, who);
    let (category, urgent) = (report.category, report.urgent());
    let (crewmate, task) = (report.crewmate_id.clone(), report.task_id.clone());
    let out = hub
        .crew
        .notifier
        .with(who, |st| st.admit(&mine, report, now));
    // Not in what goes out now: quiet hours hold it, or its window will count it in.
    let reachable = hub.crew.telegram.configured() || !hub.crew.push_tokens.lock().is_empty();
    if reachable && !urgent && !task.is_empty() && !out.iter().any(|o| o.report.task_id == task) {
        let held = mine.holds(category, now);
        for channel in mine.channels(category) {
            let why = if held {
                reason::QUIET_HOURS
            } else {
                reason::FOLDED
            };
            let mut d = Delivery::new(who, channel.name(), DeliveryState::Held, Some(why));
            d.until = held.then(|| mine.held_until(category, now)).flatten();
            delivery::record(hub, &crewmate, std::slice::from_ref(&task), &d);
        }
    }
    deliver(hub, &mine, who, out, now);
}

/// Send the message about `task_id` again, now, to everyone it is for (`crewmate_notify_again`): past quiet hours and
/// windows, because a person asked.
pub(crate) fn again(hub: &Hub, crewmate_id: &str, task_id: &str) -> Result<(), String> {
    let crewmate = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_err(|e| format!("cannot read crewmate {crewmate_id}: {e}"))?;
    let task = hub
        .crew
        .store
        .task(crewmate_id, task_id)
        .ok_or_else(|| format!("task {task_id} not found"))?;
    let report = match (&task.state, &task.action) {
        (TaskState::WaitingAction, Some(action)) => {
            Some(Report::parked(crewmate_id, &crewmate.name, &task, action))
        }
        _ => Report::outcome(crewmate_id, &crewmate.name, &task),
    }
    .ok_or_else(|| {
        format!("task {task_id} has nothing to send: send it again once it ended or waits for you")
    })?;
    let settings = hub.crew.policy.notify_settings();
    let now = now();
    for who in &routing::route(hub, &settings, &report).to {
        let mine = routing::settings_of(hub, &settings, who);
        let out = vec![Out::of(report.clone(), 1, Span::Window, vec![])];
        deliver(hub, &mine, who, out, now);
    }
    Ok(())
}

/// Deliver what a window that ended and quiet hours that are over have been holding, and move on the decisions nobody
/// answered in time (`routing::sweep`). [`start`] calls it every few seconds; a test calls it after moving [`TEST_CLOCK`].
pub(crate) fn sweep(hub: &Hub) {
    let server = hub.crew.policy.notify_settings();
    let now = now();
    let people: Vec<String> = hub.crew.notifier.states.lock().keys().cloned().collect();
    for who in people {
        let mine = routing::settings_of(hub, &server, &who);
        let out = hub.crew.notifier.with(&who, |st| st.due(&mine, now));
        deliver(hub, &mine, &who, out, now);
    }
    routing::sweep(hub, &server, now);
    crate::crew::agui::end_user::sweep_stranded(hub);
}

/// Run [`sweep`] until hostd stops.
pub(crate) fn start(hub: Weak<Hub>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SWEEP_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(h) = hub.upgrade() else { return };
            sweep(&h);
        }
    });
}

fn deliver(hub: &Hub, settings: &policy::Settings, who: &str, out: Vec<Out>, now: u64) {
    for o in out {
        // Held until now, and no longer theirs to hear: its project was taken away meanwhile.
        if !routing::may_hear(hub, who, &o.report) {
            continue;
        }
        for channel in settings.channels(o.report.category) {
            match channel {
                policy::Channel::Telegram => telegram(hub, settings, who, &o),
                policy::Channel::Push => push(hub, who, &o, now),
            }
        }
    }
}

/// Where the result of sending `o` to `who` is recorded.
fn track(who: &str, o: &Out) -> Track {
    Track {
        crewmate_id: o.report.crewmate_id.clone(),
        tasks: o.covered.iter().map(|(id, _)| id.clone()).collect(),
        who: who.to_string(),
        count: o.count,
    }
}

fn telegram(hub: &Hub, settings: &policy::Settings, who: &str, o: &Out) {
    let tg = &hub.crew.telegram;
    let r = &o.report;
    let chats = tg.chats_of(who);
    // A decision somebody else may answer is an offer: the chats that did not answer are told who did.
    let offer = (o.count == 1)
        .then(|| routing::subject_of_offer(hub, r))
        .flatten();
    let track = track(who, o);
    let to = To {
        chats: &chats,
        offer: offer.as_deref(),
        track: Some(&track),
    };
    if o.count > 1 {
        tg.send_message(
            To { offer: None, ..to },
            &text::counted(tg.lang(), o, settings.window_min()),
        );
        return;
    }
    // A question to an end user of an app: members read it, there is nothing for them to tap (#1394).
    if let Some(who) = hub
        .crew
        .store
        .task(&r.crewmate_id, &r.task_id)
        .and_then(|t| t.end_user_card().cloned())
        && let Some(t) = text::waiting_for_end_user(tg.lang(), r, &who)
    {
        tg.send_message(to, &t);
        return;
    }
    match &r.body {
        Body::Approval {
            tool,
            input,
            omitted,
            req,
            action_hash,
        } => tg.send_approval(
            to,
            &r.crewmate,
            tool,
            input,
            omitted.as_ref().map(|(n, s)| (*n, s.as_str())),
            req,
            action_hash,
        ),
        Body::Card(TaskAction::Refused { reasons }) => tg.send_card(
            to,
            &r.crewmate,
            &r.crewmate_id,
            &r.task_id,
            CardBody::Reasons(reasons),
            CardButtons::OverrideRetry,
        ),
        Body::Card(TaskAction::ProveUi { reason }) => tg.send_card(
            to,
            &r.crewmate,
            &r.crewmate_id,
            &r.task_id,
            CardBody::Reasons(std::slice::from_ref(reason)),
            CardButtons::OverrideRetry,
        ),
        // A budget notice carries its answers: Raise for today (and Stop, for a task that is parked).
        Body::Budget { .. } => {
            if let Some(t) = text::single(tg.lang(), r) {
                tg.send_card(
                    to,
                    &r.crewmate,
                    &r.crewmate_id,
                    &r.task_id,
                    CardBody::Text(&t),
                    if r.task_id.is_empty() {
                        CardButtons::BudgetCrewmate
                    } else {
                        CardButtons::BudgetTask
                    },
                );
            }
        }
        Body::Card(TaskAction::UnattendedEngine { engine, .. }) => tg.send_card(
            to,
            &r.crewmate,
            &r.crewmate_id,
            &r.task_id,
            CardBody::Unattended { engine },
            CardButtons::RetryOnly,
        ),
        // A delegation the policy holds: the request, and Allow and Deny.
        Body::Card(TaskAction::Delegation { .. }) => {
            if let Some(t) = text::single(tg.lang(), r) {
                tg.send_card(
                    to,
                    &r.crewmate,
                    &r.crewmate_id,
                    &r.task_id,
                    CardBody::Text(&t),
                    CardButtons::Delegation,
                );
            }
        }
        _ => {
            if let Some(t) = text::single(tg.lang(), r) {
                tg.send_message(to, &t);
            }
        }
    }
}

/// A push for `o` to the phones of `who` that are not connected (a connected one sees the change live): its kind and
/// nothing else.
fn push(hub: &Hub, who: &str, o: &Out, now: u64) {
    let r = &o.report;
    let Some(kind) = r.category.push_kind() else {
        return;
    };
    // A server nobody set up to notify (no bot, no phone) has nothing to say on every task.
    if !hub.crew.telegram.configured() && hub.crew.push_tokens.lock().is_empty() {
        return;
    }
    let track = track(who, o);
    let said = |hub: &Hub, state, why: Option<&str>, status| {
        let mut d = Delivery::new(&track.who, "push", state, why);
        d.status = status;
        d.count = (track.count > 1).then_some(track.count);
        delivery::record(hub, &track.crewmate_id, &track.tasks, &d);
    };
    if !hub
        .crew
        .notifier
        .with(who, |st| st.push_allowed(&r.crewmate_id, kind, now))
    {
        said(hub, DeliveryState::Skipped, Some(reason::RECENT), None);
        return;
    }
    let live = hub.mobile.live_node_ids();
    let mine: Vec<_> = hub
        .crew
        .push_tokens
        .lock()
        .iter()
        .filter(|t| routing::person_of_node(hub, &t.node_id) == who)
        .cloned()
        .collect();
    let tokens: Vec<_> = mine
        .iter()
        .filter(|t| !live.contains(&t.node_id) && !t.grant.is_empty())
        .cloned()
        .collect();
    if tokens.is_empty() {
        let why = if mine.iter().any(|t| live.contains(&t.node_id)) {
            reason::CONNECTED
        } else {
            reason::NO_PHONE
        };
        said(hub, DeliveryState::Skipped, Some(why), None);
        return;
    }
    let crew = hub.crew.clone();
    tokio::spawn(async move {
        let pushed = crate::crew::push::notify(&tokens, kind).await;
        if let Some(p) = pushed.as_ref().filter(|p| !p.expired.is_empty()) {
            crew.drop_tokens(&p.expired);
        }
        let Some(hub) = crew.hub_arc() else { return };
        let mut d = match &pushed {
            None => Delivery::new(
                &track.who,
                "push",
                DeliveryState::Skipped,
                Some(reason::OFF),
            ),
            Some(p) => match p.failed {
                Some((why, status)) => {
                    let mut d = Delivery::new(&track.who, "push", DeliveryState::Failed, Some(why));
                    d.status = status;
                    d
                }
                None => Delivery::new(&track.who, "push", DeliveryState::Sent, None),
            },
        };
        d.count = (track.count > 1).then_some(track.count);
        delivery::record(&hub, &track.crewmate_id, &track.tasks, &d);
    });
}

#[cfg(test)]
mod tests;
