//! Who is told what, on a server with members (#1315).
//!
//! Until members, every channel was the owner's: one Telegram bot, every linked chat saw every result and could answer every
//! card. With members ([`super::members`]) [`route`] says, for each [`Report`](super::notify::Report), whom it is for, and
//! [`super::notify`] tells each of them under their own notification settings, in their own chats and on their own phones:
//!
//! | report | goes to |
//! |---|---|
//! | a task's end (`done`, `failed`) | the member who made the task, whoever follows the crewmate or the task (`Member::follows`), and whoever the reply mentions with `@Name`; the owner when the task has no creator (a schedule, a GitHub event) |
//! | a held call, a card | every member whose role can answer it (`Ability::Answer`; a guard's hold needs `Rails`, a budget `Budgets`...), the owner among them |
//! | a question (`ask_user`) | the member it is addressed to (`ask_user {member}`), else the creator of the task, and the owner as well when that person has no channel |
//! | a budget stop, a digest, anything about the server | the owner |
//!
//! A decision is an **offer**: the first answer wins and every other chat that was shown it is edited to "Answered by
//! Luan · 14:02" ([`settled`]); a tap that came second is told the same ([`approval_answered`], [`card_answered`], the coded
//! `crew.card.answered`). With an `escalation` in the notify policy ([`Settings::escalation`]) the offer is made to one person at a
//! time instead: the creator first, then the people of the order who can answer it and have a channel, the owner last, each
//! after `after_min` minutes without an answer ([`sweep`]) or at once when everyone asked so far has been removed. The
//! earlier messages stay live: a late answer still wins. The card's own timeout still ends the wait.
//!
//! A server with no member never gets here: the audience is the owner, nothing is offered, nothing is recorded.

use std::collections::{HashMap, VecDeque};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::actor::Kind;
use super::author::{Author, AuthorKind, device_of};
use super::members::{Ability, Member, OWNER, card_ability, role_on};
use super::notify::policy::Settings;
use super::notify::{Body, Category, Report};
use super::store::TaskState;
use crate::server::Hub;
use atlas_core::progress::Coded;

/// `crew.card.answered`: somebody answered first. `args: {member, name, at}`.
pub const ANSWERED: &str = "crew.card.answered";

/// `crew.card.end_user_only`: the card is a question to an end user of an app, and only they answer it. `args: {name, via}`.
pub const END_USER_ONLY: &str = "crew.card.end_user_only";

/// The refusal of a member's answer to a card that waits for an end user (#1394).
pub(crate) fn end_user_only(who: &Author) -> Coded {
    Coded::new(
        END_USER_ONLY,
        json!({"name": who.name, "via": who.via}),
        format!(
            "this card is a question to {}: only they can answer it",
            who.name
        ),
    )
}

/// Refuse an answer to the card of `task_id` that did not come from the end user it waits for (`by` is the end user who
/// answered through their app's token, else nobody): a member, the owner included, would put words in their mouth.
pub(crate) fn check_end_user_only(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    by: Option<&Answered>,
) -> Result<(), atlas_core::progress::Failure> {
    if by.is_some_and(Answered::is_end_user) {
        return Ok(());
    }
    match hub
        .crew
        .store
        .task(crewmate_id, task_id)
        .as_ref()
        .and_then(|t| t.end_user_card())
    {
        Some(who) => Err(end_user_only(who).into()),
        None => Ok(()),
    }
}

/// How long an offer is followed before it is forgotten (seconds): a wait never outlasts a card's own timeout by this much.
const OFFER_KEPT_S: u64 = 6 * 3600;
/// How many answers [`card_answered`] remembers.
const ANSWERED_KEPT: usize = 1024;

/// Who answered and when (unix seconds), and from where (`device`: `desktop`, `phone`, `telegram`). `kind` and `via` say an
/// `end_user` (#1317) answered, through an app; they are absent for a member, so a member's record is what it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answered {
    pub member: String,
    pub name: String,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "AuthorKind::is_member")]
    pub kind: AuthorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

impl Answered {
    /// Whether an end user of an app answered (#1317): somebody with no seat and no GitHub identity.
    pub(crate) fn is_end_user(&self) -> bool {
        self.kind == AuthorKind::EndUser
    }

    /// The refusal of a second answer: `crew.card.answered`.
    pub(crate) fn coded(&self) -> Coded {
        Coded::new(
            ANSWERED,
            json!({"member": self.member, "name": self.name, "at": self.at}),
            format!("already answered by {}", self.name),
        )
    }

    pub(crate) fn of_coded(c: &Coded) -> Option<Self> {
        Some(Self {
            member: c.args.get("member")?.as_str()?.to_string(),
            name: c.args.get("name")?.as_str()?.to_string(),
            at: c.args.get("at")?.as_u64()?,
            device: None,
            kind: AuthorKind::Member,
            via: None,
        })
    }
}

/// `HH:MM` on the clock of the machine running hostd, which is the clock of the people it serves.
pub(crate) fn clock(at: u64) -> String {
    jiff::Timestamp::from_second(at as i64)
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()))
        .map(|z| z.strftime("%H:%M").to_string())
        .unwrap_or_default()
}

/// One decision on its way to people.
struct Offer {
    report: Report,
    /// Everyone it may go to, in the order they are asked.
    chain: Vec<String>,
    /// One person at a time (an escalation is set) or everyone in the chain at once.
    sequential: bool,
    /// The next index of `chain` to ask.
    next: usize,
    next_at: u64,
    after_s: u64,
    asked: Vec<String>,
    /// The Telegram messages that carry it: `(chat, message)`.
    messages: Vec<(i64, i64)>,
    opened: u64,
}

/// The offers still waiting and the answers recently given.
#[derive(Default)]
pub(crate) struct Routing {
    offers: Mutex<HashMap<String, Offer>>,
    answered: Mutex<VecDeque<(String, Answered)>>,
}

/// Whom a report is for, and how an offer made of it goes on.
pub(crate) struct Route {
    pub to: Vec<String>,
    plan: Option<Plan>,
}

struct Plan {
    chain: Vec<String>,
    sequential: bool,
    after_s: u64,
}

/// The person `node` (a paired device or a push token's phone) belongs to: a member's id, or `owner`.
pub(crate) fn person_of_node(hub: &Hub, node: &str) -> String {
    hub.mobile
        .member_of(node)
        .unwrap_or_else(|| OWNER.to_string())
}

/// The settings that apply to `who`: the server's with their own `channels` and `quiet_hours` laid over.
pub(crate) fn settings_of(hub: &Hub, server: &Settings, who: &str) -> Settings {
    match hub.crew.members.get(who).and_then(|m| m.notify) {
        Some(mine) if who != OWNER => server.over(&mine),
        _ => server.clone(),
    }
}

/// Whether `who` can be told anything: a linked chat, or a phone registered for push.
fn has_channel(hub: &Hub, who: &str) -> bool {
    !hub.crew.telegram.chats_of(who).is_empty()
        || hub
            .crew
            .push_tokens
            .lock()
            .iter()
            .any(|t| person_of_node(hub, &t.node_id) == who)
}

/// Whether `id` is still somebody here who may hear about `crewmate_id` (a person of some projects: of theirs only).
fn hears_of(hub: &Hub, id: &str, crewmate_id: &str) -> bool {
    let who = hub.crew.members.get(id);
    who.is_some_and(|m| role_on(hub, &m, crewmate_id).is_some())
}

/// Everybody who may hear about `crewmate_id`: the members of the whole server, the owner first, and the people of its project.
pub(crate) fn hearers(hub: &Hub, crewmate_id: &str) -> Vec<Member> {
    let members = &hub.crew.members;
    let mut all = members.list();
    all.extend(members.of_projects());
    all.retain(|m| role_on(hub, m, crewmate_id).is_some());
    all
}

/// Whether `who` may still be told `r`, which may have waited: a project taken away meanwhile takes its news with it.
pub(crate) fn may_hear(hub: &Hub, who: &str, r: &Report) -> bool {
    who == OWNER || hears_of(hub, who, &r.crewmate_id)
}

/// The member who made the task of `r`, `None` for a task nobody made (a schedule, a GitHub event, one from before members).
fn creator(hub: &Hub, r: &Report) -> Option<String> {
    if r.task_id.is_empty() {
        return None;
    }
    hub.crew
        .store
        .task(&r.crewmate_id, &r.task_id)?
        .creator
        .filter(|a| a.kind == Kind::Person)
        .map(|a| a.id)
}

/// Whom the agent of `crewmate_id` means by a name or an id, among those who may hear about it: `owner`, an id, or a name in
/// any case, with or without a leading `@`.
pub(crate) fn member_named(hub: &Hub, crewmate_id: &str, who: &str) -> Option<String> {
    let who = who.trim().trim_start_matches('@');
    hearers(hub, crewmate_id)
        .into_iter()
        .find(|m| m.id == who || m.name.eq_ignore_ascii_case(who))
        .map(|m| m.id)
}

/// The people `text` of `crewmate_id` mentions with `@Name`, among those who may hear about it: whole names, in any case, not the tail of an address (`a@luan.dev`).
fn mentions(hub: &Hub, crewmate_id: &str, text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = vec![];
    for m in hearers(hub, crewmate_id) {
        let tag = format!("@{}", m.name.to_lowercase());
        let mut from = 0;
        while let Some(at) = lower[from..].find(&tag).map(|i| i + from) {
            let before = lower[..at].chars().next_back();
            let after = lower[at + tag.len()..].chars().next();
            if !before.is_some_and(word) && !after.is_some_and(word) {
                out.push(m.id.clone());
                break;
            }
            from = at + tag.len();
        }
    }
    out
}

fn push_unique(into: &mut Vec<String>, id: String) {
    if !into.contains(&id) {
        into.push(id);
    }
}

/// Whom `report` is for. On a server with no member: the owner, as it was.
pub(crate) fn route(hub: &Hub, settings: &Settings, r: &Report) -> Route {
    let only_owner = || Route {
        to: vec![OWNER.to_string()],
        plan: None,
    };
    if !hub.crew.members.active() {
        return only_owner();
    }
    match r.category {
        // Who joined is the owner's news (#1313).
        Category::Budget | Category::Digest | Category::People => only_owner(),
        Category::NeedsYou if r.subject().is_none() => only_owner(),
        Category::NeedsYou => {
            let plan = plan(hub, settings, r);
            let to = if plan.sequential {
                plan.chain[..1].to_vec()
            } else {
                plan.chain.clone()
            };
            Route {
                to,
                plan: Some(plan),
            }
        }
        Category::Done | Category::Quiet | Category::Failed => Route {
            to: results(hub, r),
            plan: None,
        },
    }
}

/// The end of a task: its creator (the owner when it has none, or theirs is gone), the people who follow the crewmate or
/// the task, and the people the reply names with `@`.
fn results(hub: &Hub, r: &Report) -> Vec<String> {
    let mut to = vec![];
    push_unique(
        &mut to,
        creator(hub, r)
            .filter(|id| hears_of(hub, id, &r.crewmate_id))
            .unwrap_or_else(|| OWNER.to_string()),
    );
    let (by_crewmate, by_task) = (
        format!("crewmate:{}", r.crewmate_id),
        format!("task:{}", r.task_id),
    );
    for m in hearers(hub, &r.crewmate_id) {
        if m.follows.iter().any(|f| *f == by_crewmate || *f == by_task) {
            push_unique(&mut to, m.id);
        }
    }
    if let Body::Outcome { result, error, .. } = &r.body {
        for text in [result, error].into_iter().flatten() {
            for id in mentions(hub, &r.crewmate_id, text) {
                push_unique(&mut to, id);
            }
        }
    }
    to
}

/// The order a decision is offered in: who can answer it, creator first when one is escalating.
fn plan(hub: &Hub, settings: &Settings, r: &Report) -> Plan {
    let needed = match &r.body {
        Body::Approval { req, .. } if hub.agents.rail_of(req).is_some() => Ability::Rails,
        Body::Approval { .. } | Body::Ask { .. } => Ability::Answer,
        Body::Card(action) => card_ability(Some(action), ""),
        _ => Ability::Settings,
    };
    let eligible: Vec<String> = hearers(hub, &r.crewmate_id)
        .into_iter()
        .filter(|m| role_on(hub, m, &r.crewmate_id).is_some_and(|r| r >= needed.min_role()))
        .map(|m| m.id)
        .collect();
    let can = |id: &String| eligible.contains(id);
    let lead = r
        .addressed
        .clone()
        .into_iter()
        .chain(creator(hub, r))
        .find(can);
    let mut chain = vec![];
    let escalation = settings.escalation();
    match escalation {
        Some((_, order)) => {
            chain.extend(lead);
            for id in order {
                if can(id) && has_channel(hub, id) {
                    push_unique(&mut chain, id.clone());
                }
            }
            // The owner is last, and always asked: nobody is left holding a card nobody was told of.
            push_unique(&mut chain, OWNER.to_string());
            // A person with no channel is skipped, except the one asked first (a card is in their app) and the owner.
            let first = chain[0].clone();
            chain.retain(|id| *id == first || *id == OWNER || has_channel(hub, id));
        }
        None => match (&r.body, lead) {
            // A question is for the person it names, or the one who asked for the work, and for the owner too when that
            // person cannot be reached.
            (Body::Ask { .. }, Some(lead)) => {
                let reachable = has_channel(hub, &lead);
                chain.push(lead);
                if !reachable {
                    push_unique(&mut chain, OWNER.to_string());
                }
            }
            _ => chain = eligible.clone(),
        },
    }
    if chain.is_empty() {
        chain.push(OWNER.to_string());
    }
    Plan {
        chain,
        sequential: escalation.is_some(),
        after_s: escalation.map_or(0, |(s, _)| s),
    }
}

/// `report` is a decision on its way to `route.to`: remember it so a second answer can be told who was first, and so it can
/// go on to the next person. The audit says who was asked.
pub(crate) fn offered(hub: &Hub, report: &Report, route: &Route, now: u64) {
    let (Some(plan), Some(subject)) = (&route.plan, report.subject()) else {
        return;
    };
    {
        let mut offers = hub.crew.routing.offers.lock();
        if offers.contains_key(subject) {
            return;
        }
        offers.insert(
            subject.to_string(),
            Offer {
                report: report.clone(),
                chain: plan.chain.clone(),
                sequential: plan.sequential,
                next: if plan.sequential { 1 } else { plan.chain.len() },
                next_at: now + plan.after_s,
                after_s: plan.after_s,
                asked: route.to.clone(),
                messages: vec![],
                opened: now,
            },
        );
    }
    hub.crew.audit.record(
        Some(&report.crewmate_id),
        "card_offered",
        json!({"card": kind_of(report), "subject": subject, "task_id": report.task_id,
               "asked": route.to, "escalation": plan.sequential}),
    );
}

fn kind_of(r: &Report) -> &'static str {
    match r.body {
        Body::Approval { .. } => "approval",
        Body::Ask { .. } => "ask",
        _ => "card",
    }
}

/// The subject of `r` while it is an offer.
pub(crate) fn subject_of_offer(hub: &Hub, r: &Report) -> Option<String> {
    r.subject()
        .filter(|s| hub.crew.routing.offers.lock().contains_key(*s))
        .map(str::to_string)
}

/// A Telegram message of the offer `subject` is out there (`message` in `chat`): kept so it can be edited when somebody else
/// answers. An offer answered before its message was sent edits it at once.
pub(crate) fn note_message(hub: &Hub, subject: &str, chat: i64, message: i64) {
    let late = {
        let mut offers = hub.crew.routing.offers.lock();
        match offers.get_mut(subject) {
            Some(o) => {
                o.messages.push((chat, message));
                None
            }
            None => hub
                .crew
                .routing
                .answered
                .lock()
                .iter()
                .rev()
                .find(|(s, _)| s == subject)
                .map(|(_, a)| a.clone()),
        }
    };
    if let Some(a) = late {
        hub.crew
            .telegram
            .edit_message(chat, message, hub.crew.telegram.answered_edit_text(&a));
    }
}

/// Who `origin` is, as the person who answered at `at`.
pub(crate) fn answerer(hub: &Hub, origin: &str, at: u64) -> Answered {
    let who = Author::member(hub, origin);
    Answered {
        member: who.id,
        name: who.name,
        at,
        device: device_of(hub, origin).map(str::to_string),
        kind: AuthorKind::Member,
        via: None,
    }
}

/// `subject` (a request, a task, an ask) was answered by the person behind `origin`, or by `by` when that person is not a member
/// (an end user of an app, #1317): every chat that was shown it, but the one that answered, is edited to say who did.
pub(crate) fn settled(hub: &Hub, subject: &str, origin: &str, by: Option<&Answered>) {
    if !hub.crew.members.active() {
        return;
    }
    let a = by
        .cloned()
        .unwrap_or_else(|| answerer(hub, origin, super::notify::now()));
    let offer = {
        let mut ring = hub.crew.routing.answered.lock();
        if ring.len() >= ANSWERED_KEPT {
            ring.pop_front();
        }
        ring.push_back((subject.to_string(), a.clone()));
        hub.crew.routing.offers.lock().remove(subject)
    };
    let Some(offer) = offer else { return };
    let mine = origin
        .strip_prefix("telegram:")
        .and_then(|c| c.parse::<i64>().ok());
    let tg = &hub.crew.telegram;
    for (chat, message) in offer.messages {
        if Some(chat) != mine {
            tg.edit_message(chat, message, tg.answered_edit_text(&a));
        }
    }
}

/// Who answered the held call `req` first, for a tap that came second. With `pane`, only when the call was that pane's:
/// whoever may ask about one pane does not hear about another's by naming its call.
pub(crate) fn approval_answered(hub: &Hub, pane: Option<&str>, req: &str) -> Option<Answered> {
    if !hub.crew.members.active() {
        return None;
    }
    let (by, at) = hub.agents.settled_by(pane, req)?;
    Some(answerer(hub, &by, at))
}

/// Who answered the card or the question `subject` first.
pub(crate) fn card_answered(hub: &Hub, subject: &str) -> Option<Answered> {
    hub.crew
        .routing
        .answered
        .lock()
        .iter()
        .rev()
        .find(|(s, _)| s == subject)
        .map(|(_, a)| a.clone())
}

/// Whether the decision an offer is about still waits for somebody.
fn waiting(hub: &Hub, subject: &str, r: &Report) -> bool {
    match &r.body {
        Body::Approval { .. } => hub
            .agents
            .pending_approvals()
            .iter()
            .any(|e| e["req"].as_str() == Some(subject)),
        Body::Ask { .. } => hub.crew.ask_waiting(subject),
        _ => hub
            .crew
            .store
            .task(&r.crewmate_id, &r.task_id)
            .is_some_and(|t| t.state == TaskState::WaitingAction),
    }
}

/// The decisions nobody answered: forget the ones that no longer wait, and offer each of the others to the next person when
/// the wait of the last one is over, or at once when everyone asked has been removed.
pub(crate) fn sweep(hub: &Hub, server: &Settings, now: u64) {
    let subjects: Vec<String> = hub.crew.routing.offers.lock().keys().cloned().collect();
    for subject in subjects {
        let next = {
            let mut offers = hub.crew.routing.offers.lock();
            let Some(o) = offers.get_mut(&subject) else {
                continue;
            };
            // A card, a held call or a question is on screen before it is announced here, so anything past a few seconds
            // that does not wait any more was answered, cancelled or timed out.
            if now > o.opened + OFFER_KEPT_S
                || (now > o.opened + 5 && !waiting(hub, &subject, &o.report))
            {
                offers.remove(&subject);
                continue;
            }
            let mate = &o.report.crewmate_id;
            let gone = o.asked.iter().all(|id| !hears_of(hub, id, mate));
            if !gone && !(o.sequential && now >= o.next_at) {
                continue;
            }
            // The next person who is still a member; with no order to follow, a lost audience goes to the owner.
            let mut who = None;
            if o.sequential {
                while o.next < o.chain.len() {
                    let id = o.chain[o.next].clone();
                    o.next += 1;
                    if hears_of(hub, &id, mate) {
                        who = Some(id);
                        break;
                    }
                }
            } else if gone && !o.asked.iter().any(|id| id == OWNER) {
                who = Some(OWNER.to_string());
            }
            let Some(who) = who else { continue };
            o.asked.push(who.clone());
            o.next_at = now + o.after_s;
            (who, o.report.clone(), o.after_s)
        };
        let (who, report, after_s) = next;
        hub.crew.audit.record(
            Some(&report.crewmate_id),
            "card_escalated",
            json!({"card": kind_of(&report), "subject": subject, "task_id": report.task_id,
                   "to": who, "after_s": after_s}),
        );
        super::notify::tell(hub, server, &who, report, now);
    }
}

/// A member was removed: what waits for them moves on now, and their chats are not written to.
pub(crate) fn member_removed(hub: &Hub, id: &str) {
    let _ = hub.crew.telegram.unlink_member(id);
    audience_changed(hub);
}

/// Somebody hears of less than before: what waits for them alone goes on to the next person now.
pub(crate) fn audience_changed(hub: &Hub) {
    let server = hub.crew.policy.notify_settings();
    sweep(hub, &server, super::notify::now());
}
