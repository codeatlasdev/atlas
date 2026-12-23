//! The one gate in front of every automatic start (#690, W1).
//!
//! Every source that starts a task by itself (a schedule, an interval, a webhook, a GitHub event, a watched file,
//! a service, a crewmate chain; a delegation has [`gate_delegation`]) and hands it to
//! [`gate`]. Nothing else enqueues a trigger's task, so a limit set on a trigger holds for whichever source fires
//! it, and what is checked once is checked for all. In order:
//!
//! 1. **held**: the kill switch, the crewmate's group or its own status (`CrewHub::may_start`). Not audited: the
//!    fire is skipped, never made up.
//! 2. **duplicate**: the event's `key`, claimed for this trigger on disk (`crew::claims`, the code GitHub's
//!    deliveries use). The same key twice is one task. The key is taken even when a later step skips the event: an
//!    event is decided once.
//! 3. **repo_outside_group**: a GitHub event of a repository outside the crewmate's group.
//! 4. **own_creation**: an `issue_opened`, `pr_opened`, `issue_assigned` or `pr_review_requested` for an issue or PR a
//!    task of this same crewmate created (`crew::created`, #1058). Per creator: another crewmate still starts.
//! 5. **cooldown** and 6. **rate**: `cooldown_s` since the trigger's latest task, `max_per_hour` tasks in the last
//!    hour. Read from the task log (`CrewStore::trigger_fires`), so a restart does not forget them.
//! 7. **already_queued**: the automation already has `max_queued` tasks waiting in the queue (#1057; one by default for
//!    a schedule, an interval and a chain, `Gate::queued_limit`): a round that finds the last one still waiting adds
//!    nothing, however long the wait.
//! 8. **budget**: the crewmate already used up a daily limit (`crew::budget`: tokens, cost or tasks per day). The start is
//!    skipped, not parked: nothing is stored or queued (an interval would stack a card a minute), the audit says
//!    `trigger_skipped {reason: "budget", limit, used, max}` and the owner is told once per crewmate per day.
//! 9. **cap**: the crewmate's queue already holds its cap of waiting tasks (`limits.json`, default 20). The start is
//!    dropped (`task_dropped`) and the owner gets one card (`TaskAction::Dropped`).
//!
//! Then the task is stored, `last_fired` is stamped and the task is queued. Every skip is one audit line,
//! `trigger_skipped {trigger_id, reason}`. A schedule or an interval whose occurrence was skipped counts that
//! occurrence as handled (`last_fired` moves), so it is not asked again, and audited again, at every tick.
//!
//! The clock is `now_s`, passed in by the caller (the ticker, or a test), and it is the time stamped on the task:
//! the limits read the same clock they were written with.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::crew::policy::Origin;
use crate::crew::store::{
    GithubOrigin, GithubOriginKind, Run, Taint, Task, TaskAction, TaskState, Trigger, TriggerKind,
};
use crate::crew::{claims::Claims, events};
use crate::server::Hub;

/// What happened, as every source tells it.
pub(crate) struct Event<'a> {
    pub kind: Kind,
    /// Where text a stranger wrote came from ("a webhook request body"): the untrusted block of the prompt names it.
    pub source: &'a str,
    /// What makes two events one (a delivery id, a commit): claimed once per trigger. `None`: every event counts.
    pub key: Option<&'a str>,
    /// The `{{event}}` of the prompt.
    pub text: &'a str,
    pub trust: Trust,
    /// The whole of `text` when `text` is only its start (a long webhook body): kept for the task and staged in the
    /// agent's work dir, the prompt naming the file.
    pub whole: Option<&'a str>,
    /// The GitHub issue, PR or comment the task answers.
    pub origin: Option<GithubOrigin>,
    /// The GitHub event was set off by the account the crew writes as (or a bot): what a person did is never this.
    pub by_crew: bool,
    /// The repository a GitHub event is about (`owner/name`), checked against the crewmate's group.
    pub repo: Option<&'a str>,
    /// The task that led to this one (a chain trigger).
    pub parent: Option<Parent<'a>>,
}

/// The source of an event: the trigger kinds, one for each way a task starts by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Schedule,
    Interval,
    Webhook,
    Github,
    File,
    Service,
    Chain,
    /// The owner's "Run now" (`triggers::manual`).
    Manual,
}

impl Kind {
    /// Whether the kind is a clock: its skipped occurrence is handled and does not come due again.
    fn is_clock(self) -> bool {
        matches!(self, Kind::Schedule | Kind::Interval)
    }

    /// Where untrusted text entered, for the taint of the run (`store::run`); `None` for a kind that carries none.
    fn taint_source(self) -> &'static str {
        match self {
            Kind::Github => "github",
            _ => "webhook",
        }
    }
}

/// Who wrote the text of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trust {
    /// The server's own data (a file path, a service log line) or nothing at all (a clock): handed over as is.
    Own,
    /// Text a stranger can write that is still raw (a webhook body): wrapped as untrusted here.
    Raw,
    /// Text a stranger can write, already wrapped (a GitHub event, `untrusted_event`).
    Quoted,
}

/// The finished task a chain trigger starts from, and the crewmates already in the chain.
pub(crate) struct Parent<'a> {
    pub crewmate: &'a str,
    /// The finished task, when the log still has it: the new run descends from it (`Run::derived_from`).
    pub task: Option<&'a Task>,
    pub lineage: &'a [String],
}

impl<'a> Event<'a> {
    fn new(kind: Kind, text: &'a str, trust: Trust) -> Self {
        Self {
            kind,
            source: "",
            key: None,
            text,
            trust,
            whole: None,
            origin: None,
            by_crew: false,
            repo: None,
            parent: None,
        }
    }

    /// An event the server itself noticed: a tick, a file, a service.
    pub(crate) fn own(kind: Kind, text: &'a str) -> Self {
        Self::new(kind, text, Trust::Own)
    }

    /// Raw text a stranger wrote (`source`: where from); `whole` when `text` is only its start.
    pub(crate) fn stranger(
        kind: Kind,
        source: &'a str,
        text: &'a str,
        whole: Option<&'a str>,
    ) -> Self {
        Self {
            source,
            whole,
            ..Self::new(kind, text, Trust::Raw)
        }
    }

    /// A GitHub event: its text already wrapped by `untrusted_event`, the repository it is about, and where the
    /// crewmate replies (none for an event with no issue or PR, such as a release).
    pub(crate) fn github(text: &'a str, repo: &'a str, origin: Option<GithubOrigin>) -> Self {
        Self {
            repo: Some(repo),
            origin,
            ..Self::new(Kind::Github, text, Trust::Quoted)
        }
    }

    /// Another crewmate's task finished.
    pub(crate) fn chain(text: &'a str, parent: Parent<'a>) -> Self {
        Self {
            parent: Some(parent),
            ..Self::new(Kind::Chain, text, Trust::Own)
        }
    }

    /// The GitHub event was set off by the crew's own account or a bot (`github_events::Fired::by_crew`).
    pub(crate) fn by_crew(mut self, yes: bool) -> Self {
        self.by_crew = yes;
        self
    }

    pub(crate) fn keyed(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }
}

/// What the gate did with an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// A task was stored and queued: its id.
    Fired(String),
    Skipped(Reason),
    /// The server, the crewmate's group or the crewmate is held (`CrewHub::may_start`): nothing started.
    Held,
    /// The crewmate or the trigger is gone, or the trigger is off.
    Gone,
    /// The key could not be claimed or the task could not be stored (logged): nothing started.
    Failed(String),
}

/// Why an event started nothing, as `trigger_skipped {reason}` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Duplicate,
    Cooldown,
    Rate,
    Missed,
    Budget,
    Plan,
    Cap,
    RepoOutsideGroup,
    AlreadyQueued,
    OwnCreation,
}

impl Reason {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Reason::Duplicate => "duplicate",
            Reason::Cooldown => "cooldown",
            Reason::Rate => "rate",
            Reason::Missed => "missed",
            Reason::Budget => "budget",
            Reason::Plan => "plan",
            Reason::Cap => "cap",
            Reason::RepoOutsideGroup => "repo_outside_group",
            Reason::AlreadyQueued => "already_queued",
            Reason::OwnCreation => "own_creation",
        }
    }
}

/// Steps 2 to the queue are one step: two events that arrive together are counted one after the other, so a cap of
/// one lets exactly one through. Held only around hostd's own short file work, never across an await.
static ONE_AT_A_TIME: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Decide whether `event` starts a task of `trigger_id` of `crewmate_id` at `now_s`, and start it.
pub(crate) fn gate(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    trigger_id: &str,
    now_s: u64,
    event: Event<'_>,
) -> Verdict {
    if let Err(hold) = hub.crew.may_start(crewmate_id) {
        // i18n-ignore: log
        eprintln!("atlas crew: held ({hold:?}): trigger {trigger_id} of {crewmate_id} not fired");
        return Verdict::Held;
    }
    let _one = ONE_AT_A_TIME.lock();
    let store = &hub.crew.store;
    let Ok(crewmate) = store.load_crewmate(crewmate_id) else {
        return Verdict::Gone;
    };
    let Some(trigger) = crewmate
        .triggers
        .iter()
        .find(|t| t.id == trigger_id && t.enabled)
    else {
        return Verdict::Gone;
    };
    let verdict = decide(hub, &crewmate, trigger, now_s, &event);
    // A clock's occurrence that was skipped is handled: the next tick does not ask again.
    if event.kind.is_clock() && matches!(verdict, Verdict::Skipped(_)) {
        stamp_last_fired(hub, crewmate_id, trigger_id, now_s);
    }
    verdict
}

/// The gate for a delegation (`crew::delegation`, #694): `task` is the child, made by the delegating crewmate's route
/// (source `delegation`, its run record, its prompt) and either `queued` or the owner's card (`waiting_action` with a
/// [`TaskAction::Delegation`]). It has no trigger, so there is no dedupe key, cooldown or hourly count of a trigger (the
/// delegation's own rate is checked by the route); what holds for every start holds here: the server, group and crewmate
/// holds (`CrewHub::may_start`), the recipient's daily budget and its queue cap, one at a time with the other starts.
/// A card is stored and the owner told; it takes no queue place and spends nothing until the owner allows it.
pub(crate) fn gate_delegation(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    now_s: u64,
    mut task: Task,
) -> Result<(), crate::crew::delegation::Refusal> {
    use crate::crew::delegation::Refusal;
    if let Err(hold) = hub.crew.may_start(crewmate_id) {
        return Err(Refusal::Unavailable(format!(
            "delegate: that crewmate takes no work now ({hold:?}). Try later, or ask another crewmate."
        )));
    }
    let _one = ONE_AT_A_TIME.lock();
    let store = &hub.crew.store;
    let crewmate = store
        .load_crewmate(crewmate_id)
        .map_err(|_| Refusal::Recipient(format!("delegate: crewmate {crewmate_id} is gone")))?;
    let card = matches!(task.action, Some(TaskAction::Delegation { .. }));
    if !card {
        if let Some(stop) = crate::crew::budget::exhausted(hub, crewmate_id, now_s, None) {
            return Err(Refusal::Budget {
                who: "recipient",
                limit: stop.limit.name().to_string(),
            });
        }
        let cap = store.crewmate_limits(crewmate_id).queue_cap();
        let queued = hub.crew.runners.queue_len(crewmate_id);
        if queued >= cap {
            hub.crew.audit.record(
                Some(crewmate_id),
                "task_dropped",
                json!({"source": "delegation", "cap": cap, "queued": queued}),
            );
            return Err(Refusal::QueueFull { cap });
        }
    }
    task.ts = now_s;
    if let Err(e) = store.append_task(crewmate_id, &task) {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {crewmate_id} task {}: a delegation cannot be stored: {e}",
            task.id
        );
        return Err(Refusal::Unavailable(format!(
            "delegate: the task cannot be stored ({e})"
        )));
    }
    if card {
        // The owner is told through the one notification path, like any parked card.
        if let Some(action) = &task.action {
            crate::crew::notify::notify(
                hub,
                crate::crew::notify::Report::parked(crewmate_id, &crewmate.name, &task, action),
            );
        }
        hub.broadcast(events::task(crewmate_id, Some(&task)));
    } else {
        crate::crew::runner::enqueue(hub, store, &crewmate, task);
        hub.broadcast(events::task(crewmate_id, None));
    }
    Ok(())
}

/// Count a skipped occurrence of a clock that the missed-run policy let go: `trigger_skipped {reason: "missed"}`, and
/// the occurrence is handled. `count` is how many came due and were not run.
pub(crate) fn skip_missed(
    hub: &Hub,
    crewmate_id: &str,
    trigger_id: &str,
    now_s: u64,
    count: usize,
) {
    audit_skip(
        hub,
        crewmate_id,
        trigger_id,
        Reason::Missed,
        json!({"missed": count}),
    );
    let _one = ONE_AT_A_TIME.lock();
    stamp_last_fired(hub, crewmate_id, trigger_id, now_s);
}

fn audit_skip(hub: &Hub, crewmate_id: &str, trigger_id: &str, reason: Reason, extra: Value) {
    let mut fields = json!({"trigger_id": trigger_id, "reason": reason.name()});
    if let (Some(f), Value::Object(e)) = (fields.as_object_mut(), extra) {
        f.extend(e);
    }
    hub.crew
        .audit
        .record(Some(crewmate_id), "trigger_skipped", fields);
}

fn decide(
    hub: &Arc<Hub>,
    crewmate: &crate::crew::store::Crewmate,
    trigger: &Trigger,
    now_s: u64,
    event: &Event<'_>,
) -> Verdict {
    let (store, crewmate_id, trigger_id) =
        (&hub.crew.store, crewmate.id.as_str(), trigger.id.as_str());
    let skip = |reason: Reason, extra: Value| {
        audit_skip(hub, crewmate_id, trigger_id, reason, extra);
        Verdict::Skipped(reason)
    };

    if let Some(key) = event.key {
        if event.kind == Kind::Webhook {
            crate::crew::claims::absorb_legacy_webhook_log(store, crewmate);
        }
        match Claims::of_trigger(store, crewmate_id, trigger_id).claim(key) {
            Ok(true) => {}
            Ok(false) => return skip(Reason::Duplicate, json!({})),
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: crewmate {crewmate_id}: cannot record {key} of trigger {trigger_id}: {e}; not fired"
                );
                return Verdict::Failed(e.to_string());
            }
        }
    }
    if let Some(repo) = event.repo
        && super::skipped_outside_group(hub, crewmate_id, trigger_id, repo)
    {
        return Verdict::Skipped(Reason::RepoOutsideGroup);
    }
    if let Some(origin) = &event.origin
        && let Some(number) = origin.number
        && is_own_creation(origin.kind, event.by_crew)
        && crate::crew::created::made(store, crewmate_id, &origin.repo, number)
    {
        return skip(
            Reason::OwnCreation,
            json!({"repo": origin.repo, "number": number}),
        );
    }

    let gate = &trigger.gate;
    let hour_ago = now_s.saturating_sub(3600);
    let (last_hour, latest) = store.trigger_fires(crewmate_id, trigger_id, hour_ago);
    if let (Some(cooldown), Some(latest)) = (gate.cooldown_s.filter(|c| *c > 0), latest)
        && now_s < latest.saturating_add(cooldown)
    {
        return skip(
            Reason::Cooldown,
            json!({"cooldown_s": cooldown, "last": latest}),
        );
    }
    if let Some(max) = gate.max_per_hour
        && last_hour >= max as usize
    {
        return skip(Reason::Rate, json!({"max_per_hour": max}));
    }

    if let Some(max) = gate.queued_limit(&trigger.kind) {
        let queued = hub.crew.runners.queued_of_trigger(crewmate_id, trigger_id);
        if queued >= max {
            return skip(
                Reason::AlreadyQueued,
                json!({"queued": queued, "max_queued": max}),
            );
        }
    }

    // The owner's share of the plan (`plan_hold_pct`): what starts by the clock or from GitHub leaves it alone.
    if matches!(event.kind, Kind::Schedule | Kind::Interval | Kind::Github)
        && crate::crew::plan_usage::holds_automations(hub, crewmate, now_s)
    {
        return skip(Reason::Plan, json!({}));
    }

    if let Some(stop) = crate::crew::budget::exhausted(hub, crewmate_id, now_s, None) {
        crate::crew::budget::announce(hub, crewmate, "", &stop, now_s);
        return skip(
            Reason::Budget,
            json!({"limit": stop.limit.name(), "used": stop.used, "max": stop.max, "day": stop.day}),
        );
    }

    let cap = store.crewmate_limits(crewmate_id).queue_cap();
    let queued = hub.crew.runners.queue_len(crewmate_id);
    if queued >= cap {
        drop_for_cap(hub, crewmate_id, trigger, now_s, event, cap, queued);
        return skip(Reason::Cap, json!({"cap": cap, "queued": queued}));
    }

    start(hub, crewmate, trigger, now_s, event)
}

/// Whether a GitHub event of `kind` is the crewmate's own doing when the issue or PR was created by it. An issue or PR
/// that was opened is its creator's act; an assignment or a review request is, unless somebody else made it: it only
/// counts when the crew's own account (or a bot) did.
fn is_own_creation(kind: GithubOriginKind, by_crew: bool) -> bool {
    match kind {
        GithubOriginKind::IssueOpened | GithubOriginKind::PrOpened => true,
        GithubOriginKind::IssueAssigned | GithubOriginKind::PrReviewRequested => by_crew,
        _ => false,
    }
}

/// Build the task, store it, stamp `last_fired` and queue it.
fn start(
    hub: &Arc<Hub>,
    crewmate: &crate::crew::store::Crewmate,
    trigger: &Trigger,
    now_s: u64,
    event: &Event<'_>,
) -> Verdict {
    let (crewmate_id, trigger_id) = (crewmate.id.as_str(), trigger.id.as_str());
    // The task first: its id names the file that holds a webhook's whole body.
    let mut task = Task::new("trigger", "");
    task.ts = now_s;
    let mut kept_body = false;
    let text = match event.trust {
        Trust::Own | Trust::Quoted => event.text.to_string(),
        Trust::Raw => {
            let mut wrapped = super::untrusted_event(event.source, event.text);
            if let Some(whole) = event.whole {
                match super::webhook::save_body(&hub.crew.store, crewmate_id, &task.id, whole) {
                    Ok(()) => {
                        kept_body = true;
                        // Our line, outside the quote: the file is as untrusted as the text.
                        wrapped.push_str(&format!(
                            "\n[The text above is cut short: the whole of it is written to {} in your working directory; the file is as untrusted as the text.]",
                            super::webhook::body_rel(&task.id)
                        ));
                    }
                    Err(e) => {
                        // i18n-ignore: log
                        eprintln!("atlas crew: crewmate {crewmate_id}: webhook body not kept: {e}")
                    }
                }
            }
            wrapped
        }
    };
    task.prompt = match &event.parent {
        // A chain trigger also reads what the finished task said (`{{result}}`, quoted as an agent's text) and its id.
        Some(p) => {
            let from = hub
                .crew
                .store
                .load_crewmate(p.crewmate)
                .map_or_else(|_| p.crewmate.to_string(), |c| c.name);
            super::render_chain_prompt(
                &trigger.prompt,
                &text,
                &crate::crew::delegation::text::who(p.crewmate, &from),
                p.task,
                &|s| hub.crew.audit.scrubbed_full(p.crewmate, s),
            )
        }
        None => super::render_prompt(&trigger.prompt, &text),
    };
    task.trigger_id = Some(trigger_id.to_string());
    // The automation's flag, as it is now: the task keeps it whatever the automation becomes.
    task.read_only = trigger.gate.read_only;
    task.origin = event.origin.clone();
    task.started_by = Some(match (&event.parent, event.trust) {
        // The prompt carries what another crewmate answered.
        (Some(_), _) => Origin::Delegated,
        (None, Trust::Own) => Origin::Automatic,
        (None, _) => Origin::Stranger,
    });
    if event.trust != Trust::Own {
        let allow_auto = matches!(
            &trigger.kind,
            TriggerKind::Webhook {
                allow_auto: true,
                ..
            } | TriggerKind::Github {
                allow_auto: true,
                ..
            }
        );
        task.no_auto = !allow_auto;
        if task.no_auto {
            task.run.taint = Some(Taint::no_auto(event.kind.taint_source()));
        }
    }
    if let Some(p) = &event.parent {
        if let Some(parent) = p.task {
            task.run = Run::derived_from(p.crewmate, parent);
        }
        task.chain = p.lineage.to_vec();
        // What the finished task said may be a stranger's text: the rail follows the taint (`Task::untrusted`), and the
        // flag older readers look at agrees.
        task.no_auto |= task.run.taint.is_some();
    }
    if let Err(e) = hub.crew.store.append_task(crewmate_id, &task) {
        if kept_body {
            super::webhook::discard_body(&hub.crew.store, crewmate_id, &task.id);
        }
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {crewmate_id} task {}: trigger {trigger_id} fired but the task cannot be stored: {e}",
            task.id
        );
        return Verdict::Failed(e.to_string());
    }
    let queued =
        stamp_last_fired(hub, crewmate_id, trigger_id, now_s).unwrap_or_else(|| crewmate.clone());
    let id = task.id.clone();
    crate::crew::runner::enqueue(hub, &hub.crew.store, &queued, task);
    hub.broadcast(events::task(crewmate_id, None));
    Verdict::Fired(id)
}

/// Change `last_fired` of the trigger only: `crewmate` may have been loaded before an edit of the triggers
/// (`crewmate_triggers_set`) was saved, and writing it back would revert the edit. Reloaded under the lock the
/// edit takes. The crewmate as saved, for the caller to queue the task with.
fn stamp_last_fired(
    hub: &Hub,
    crewmate_id: &str,
    trigger_id: &str,
    now_s: u64,
) -> Option<crate::crew::store::Crewmate> {
    let _update = hub.crew.store.lock_crewmate_update();
    let mut fresh = hub.crew.store.load_crewmate(crewmate_id).ok()?;
    if let Some(t) = fresh.triggers.iter_mut().find(|t| t.id == trigger_id) {
        t.last_fired = Some(now_s);
    }
    if let Err(e) = hub.crew.store.save_crewmate(&fresh) {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {crewmate_id}: cannot save last_fired of trigger {trigger_id}: {e}"
        );
    }
    Some(fresh)
}

/// The queue is full: say so in the audit and leave the owner one card per automation, counting what was dropped since
/// it was shown (a 60-second interval must not stack a card a minute).
fn drop_for_cap(
    hub: &Hub,
    crewmate_id: &str,
    trigger: &Trigger,
    now_s: u64,
    event: &Event<'_>,
    cap: usize,
    queued: usize,
) {
    hub.crew.audit.record(
        Some(crewmate_id),
        "task_dropped",
        json!({"trigger_id": trigger.id, "source": format!("{:?}", event.kind).to_lowercase(), "cap": cap, "queued": queued}),
    );
    let store = &hub.crew.store;
    let open = store
        .read_tasks(crewmate_id, crate::crew::store::default_task_limit())
        .into_iter()
        .find(|t| {
            t.state == TaskState::WaitingAction
                && matches!(&t.action, Some(TaskAction::Dropped { trigger_id, .. }) if *trigger_id == trigger.id)
        });
    let card = match open {
        Some(open) => store
            .update_task(crewmate_id, &open.id, |t| {
                if let Some(TaskAction::Dropped {
                    dropped, cap: c, ..
                }) = &mut t.action
                {
                    *dropped += 1;
                    *c = cap;
                }
                Ok(())
            })
            .ok()
            .flatten()
            .map(|(t, ())| t),
        None => {
            let mut t = Task::new("trigger", super::render_prompt(&trigger.prompt, event.text));
            t.ts = now_s;
            t.started_by = Some(Origin::Automatic);
            t.state = TaskState::WaitingAction;
            t.action = Some(TaskAction::Dropped {
                trigger_id: trigger.id.clone(),
                cap,
                dropped: 1,
            });
            match store.append_task(crewmate_id, &t) {
                Ok(()) => {
                    // A new card is news; the count on one already shown is not (it would be a message a minute).
                    if let (Some(action), Ok(c)) = (&t.action, store.load_crewmate(crewmate_id)) {
                        crate::crew::notify::notify(
                            hub,
                            crate::crew::notify::Report::parked(crewmate_id, &c.name, &t, action),
                        );
                    }
                    Some(t)
                }
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!(
                        "atlas crew: crewmate {crewmate_id}: cannot store the dropped-start card: {e}"
                    );
                    None
                }
            }
        }
    };
    if let Some(card) = card {
        hub.broadcast_task(crewmate_id, &card);
    }
}
