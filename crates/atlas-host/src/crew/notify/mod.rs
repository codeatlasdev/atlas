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
mod text;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Weak;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::state::{Out, State};
use crate::crew::store::{Outcome, Task, TaskAction, TaskState};
use crate::crew::telegram::{CardBody, CardButtons};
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
    /// A crewmate used up a daily limit (`crew::budget`): the limit, with what was used and allowed in its unit.
    Budget { limit: String, used: f64, max: f64 },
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
}

impl Report {
    /// A decision: `needs_you`, or any report that says it needs one.
    pub(crate) fn urgent(&self) -> bool {
        self.category == Category::NeedsYou || self.decision_required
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
            },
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
        }
    }

    /// The agent of `task_id` asked `question` (`ask_user`, `ask_id`).
    pub(crate) fn ask(
        crewmate_id: &str,
        crewmate: &str,
        task_id: &str,
        ask_id: &str,
        question: &str,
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

/// What [`notify`] remembers: held reports, windows, rate and push cooldowns.
#[derive(Default)]
pub(crate) struct Notifier {
    state: Mutex<State>,
}

#[cfg(all(test, unix))]
impl Notifier {
    /// Reports counted into open windows, and keys held by quiet hours: what a test waits on instead of a pause.
    pub(crate) fn waiting(&self) -> (u32, usize) {
        self.state.lock().waiting()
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

/// Tell the owner what `report` says, as the policy allows. The one call every send of the crew goes through.
pub(crate) fn notify(hub: &Hub, report: Report) {
    let settings = hub.crew.policy.notify_settings();
    let now = now();
    let out = hub.crew.notifier.state.lock().admit(&settings, report, now);
    deliver(hub, &settings, out, now);
}

/// Deliver what a window that ended and quiet hours that are over have been holding. [`start`] calls it every few
/// seconds; a test calls it after moving [`TEST_CLOCK`].
pub(crate) fn sweep(hub: &Hub) {
    let settings = hub.crew.policy.notify_settings();
    let now = now();
    let out = hub.crew.notifier.state.lock().due(&settings, now);
    deliver(hub, &settings, out, now);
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

fn deliver(hub: &Hub, settings: &policy::Settings, out: Vec<Out>, now: u64) {
    for o in out {
        for channel in settings.channels(o.report.category) {
            match channel {
                policy::Channel::Telegram => telegram(hub, settings, &o),
                policy::Channel::Push => push(hub, &o, now),
            }
        }
    }
}

fn telegram(hub: &Hub, settings: &policy::Settings, o: &Out) {
    let tg = &hub.crew.telegram;
    let r = &o.report;
    if o.count > 1 {
        tg.send_message(&text::counted(tg.lang(), o, settings.window_min()));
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
            &r.crewmate,
            tool,
            input,
            omitted.as_ref().map(|(n, s)| (*n, s.as_str())),
            req,
            action_hash,
        ),
        Body::Card(TaskAction::Refused { reasons }) => tg.send_card(
            &r.crewmate,
            &r.crewmate_id,
            &r.task_id,
            CardBody::Reasons(reasons),
            CardButtons::OverrideRetry,
        ),
        Body::Card(TaskAction::ProveUi { reason }) => tg.send_card(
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
                tg.send_message(&t);
            }
        }
    }
}

/// A push for `o`: its kind, to the phones that are not connected (a connected one sees the change live).
fn push(hub: &Hub, o: &Out, now: u64) {
    let r = &o.report;
    let Some(kind) = r.category.push_kind() else {
        return;
    };
    if !hub
        .crew
        .notifier
        .state
        .lock()
        .push_allowed(&r.crewmate_id, kind, now)
    {
        return;
    }
    let live = hub.mobile.live_node_ids();
    let tokens: Vec<_> = hub
        .crew
        .push_tokens
        .lock()
        .iter()
        .filter(|t| !live.contains(&t.node_id))
        .cloned()
        .collect();
    if tokens.is_empty() {
        return;
    }
    let crew = hub.crew.clone();
    tokio::spawn(async move {
        let expired = crate::crew::push::notify(&tokens, kind).await;
        if !expired.is_empty() {
            crew.drop_tokens(&expired);
        }
    });
}

#[cfg(test)]
mod tests;
