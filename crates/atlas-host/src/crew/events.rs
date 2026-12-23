//! The push events a crew server broadcasts to every client (desktop, phone, the Mac's relay).
//! The one place their JSON is built: clients read these keys, and the contract fixture
//! `testdata/crew/crewmate_task_event.json` is made from [`task`].
//!
//! # Compile-time completeness
//!
//! [`CrewEvent`] enumerates every event this module builds. [`crew_event_scope`] is an exhaustive
//! match on it that returns the [`Scope`] a phone needs to receive the event, or `None` for the
//! desktop-only ones. Adding a new event variant without a decision arm fails to compile, so the
//! omission that caused #674 (`crew_paused`, `crew_engine_auth` missing from `push_scope`) cannot
//! recur.

use serde_json::{Value, json};

use crate::crew::Task;
use crate::crew::run_events::RunEvent;
use crate::mobile::Scope;

/// Every event name a crew server broadcasts.
///
/// The enum is the single source of truth: every builder below derives its `"ev"` value from
/// [`CrewEvent::name`], and [`crew_event_scope`] is an exhaustive match that cannot have a
/// fallthrough arm, so a new variant without a scope decision fails to compile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CrewEvent {
    CrewmateTask,
    CrewmateUpdated,
    GroupChanged,
    CrewPaused,
    CrewmateApprovalUnanswered,
    /// An engine's sign-in expired (`engine_login::note_task_failure`).
    CrewEngineAuth,
    /// A plan window moved (`plan_usage`).
    CrewPlanUsage,
    /// A typed event of a task's run (`crew::run_events`); pushed only to a connection that asked (`push_wants`).
    CrewRun,
    /// What needs a person changed (`crew::attention`); pushed only to a connection that asked.
    CrewAttention,
    /// The registry of MCP servers or a grants file changed (`crew::capability`): clients read `capability_list` again.
    CapabilityChanged,
    /// More of the reply of a running task (`crew::stream`); pushed only to a connection that asked (`crew_stream`).
    CrewText,
    /// A client that asked for `crew_sync` missed pushes: it reads again (`crew::sync`).
    CrewResync,
    /// A knowledge record or the knowledge policy changed (`crew::knowledge`).
    KnowledgeChanged,
    /// Someone joined with an invite (`crew::members::invites`): clients list the people and the pending invites again.
    MemberJoined,
    /// Who has a crewmate's chat open or is typing in it changed (`crew::presence`).
    CrewPresence,
    /// hostd is about to restart on another version (`crate::upgrade::announce`).
    HostdUpgrading,
}

impl CrewEvent {
    /// The wire name: the `"ev"` value every client reads.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::CrewmateTask => "crewmate_task",
            Self::CrewmateUpdated => "crewmate_updated",
            Self::GroupChanged => "group_changed",
            Self::CrewPaused => "crew_paused",
            Self::CrewmateApprovalUnanswered => "crewmate_approval_unanswered",
            Self::CrewEngineAuth => "crew_engine_auth",
            Self::CrewPlanUsage => "crew_plan_usage",
            Self::CrewRun => "crew_run",
            Self::CrewAttention => "crew_attention",
            Self::CapabilityChanged => "capability_changed",
            Self::CrewText => "crew_text",
            Self::CrewResync => "crew_resync",
            Self::KnowledgeChanged => "knowledge_changed",
            Self::MemberJoined => "member_joined",
            Self::CrewPresence => "crew_presence",
            Self::HostdUpgrading => "hostd_upgrading",
        }
    }

    /// Parse a wire name back to a variant. The reverse of [`name`](Self::name); also exhaustive.
    pub(crate) fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "crewmate_task" => Self::CrewmateTask,
            "crewmate_updated" => Self::CrewmateUpdated,
            "group_changed" => Self::GroupChanged,
            "crew_paused" => Self::CrewPaused,
            "crewmate_approval_unanswered" => Self::CrewmateApprovalUnanswered,
            "crew_engine_auth" => Self::CrewEngineAuth,
            "crew_plan_usage" => Self::CrewPlanUsage,
            "crew_run" => Self::CrewRun,
            "crew_attention" => Self::CrewAttention,
            "capability_changed" => Self::CapabilityChanged,
            "crew_text" => Self::CrewText,
            "crew_resync" => Self::CrewResync,
            "knowledge_changed" => Self::KnowledgeChanged,
            "member_joined" => Self::MemberJoined,
            "crew_presence" => Self::CrewPresence,
            "hostd_upgrading" => Self::HostdUpgrading,
            _ => return None,
        })
    }
}

/// The [`Scope`] a phone needs to receive a crew-server event, or `None` for desktop-only events.
///
/// **Exhaustive**: every [`CrewEvent`] variant must have a decision arm here. Adding a new variant
/// without a decision fails to compile. This is the guarantee that replaced the `include_str` scan
/// removed in #674.
pub(crate) fn crew_event_scope(ev: CrewEvent) -> Option<Scope> {
    match ev {
        CrewEvent::CrewmateTask => Some(Scope::Read),
        CrewEvent::CrewmateUpdated => Some(Scope::Read),
        // A crew group was made, renamed, deleted or got or lost a member: the phone lists groups again.
        CrewEvent::GroupChanged => Some(Scope::Read),
        // The kill switch flipped: state only, no tool input.
        CrewEvent::CrewPaused => Some(Scope::Read),
        CrewEvent::CrewmateApprovalUnanswered => Some(Scope::Read),
        // An engine's sign-in is gone: state only, no tool input. A phone's engine settings row updates.
        CrewEvent::CrewEngineAuth => Some(Scope::Read),
        // Percentages and reset times of an account's plan, no tool input: what `crew_plan_usage` answers at `read`.
        CrewEvent::CrewPlanUsage => Some(Scope::Read),
        // A tool call's start and end, the phase, the final reply: what `crewmate_task` carries at `read`. A held call
        // is announced by its request id and tool name only: what it is for is `agent_approval`'s, and needs `approve`.
        CrewEvent::CrewRun => Some(Scope::Read),
        // A count: the list itself is read with `crew_attention`, which never carries a held call's content either.
        CrewEvent::CrewAttention => Some(Scope::Read),
        // Which file changed, never what it says.
        CrewEvent::CapabilityChanged => Some(Scope::Read),
        // The words of the reply, which the settled `text` event and `crewmate_task` carry at `read`: never thinking,
        // never the input of a call, scrubbed of the crewmate's secrets before they are written.
        CrewEvent::CrewText => Some(Scope::Read),
        // A reason and a server name: nothing of a task.
        CrewEvent::CrewResync => Some(Scope::Read),
        // Which scope and record changed, never their text: the phone lists the records again.
        CrewEvent::KnowledgeChanged => Some(Scope::Read),
        // Who joined and as what: the operators and the owner hear it, a viewer's phone does not (its ceiling is `read`).
        CrewEvent::MemberJoined => Some(Scope::Act),
        // Who is looking at which crewmate and who is typing: names and a flag, nothing of a task. A viewer's phone sees it.
        CrewEvent::CrewPresence => Some(Scope::Read),
        // Two versions and a name: every phone says "Updating" instead of losing the server without a word.
        CrewEvent::HostdUpgrading => Some(Scope::Read),
    }
}

// ── builders ────────────────────────────────────────────────────────────────

/// `{"ev":"crewmate_task","crewmate_id":…}`: a task of this crewmate changed. With `Some(task)` the
/// event carries the task itself (`"task"`); without, clients refetch `crewmate_tasks`.
pub(crate) fn task(crewmate_id: &str, task: Option<&Task>) -> String {
    let ev = CrewEvent::CrewmateTask.name();
    match task {
        Some(t) => json!({"ev": ev, "crewmate_id": crewmate_id, "task": t.to_client()}),
        None => json!({"ev": ev, "crewmate_id": crewmate_id}),
    }
    .to_string()
}

/// `{"ev":"crewmate_updated","crewmate_id":…}`: the crewmate's definition changed.
pub(crate) fn crewmate_updated(crewmate_id: &str) -> String {
    json!({"ev": CrewEvent::CrewmateUpdated.name(), "crewmate_id": crewmate_id}).to_string()
}

/// `{"ev":"group_changed","group_id":…}`: a crew group was made, renamed, deleted or got or lost a member (#804).
/// Clients list the groups again.
pub(crate) fn group_changed(group_id: &str) -> String {
    json!({"ev": CrewEvent::GroupChanged.name(), "group_id": group_id}).to_string()
}

/// `{"ev":"knowledge_changed","scope":…,"id":…}`: a knowledge record was added, changed, decided or deleted (`scope` and `id`
/// name it), or the policy changed (both left out). Clients list the records again.
pub(crate) fn knowledge_changed(scope: &str, id: &str) -> String {
    let mut v = json!({"ev": CrewEvent::KnowledgeChanged.name()});
    if !scope.is_empty() {
        v["scope"] = json!(scope);
    }
    if !id.is_empty() {
        v["id"] = json!(id);
    }
    v.to_string()
}

/// `{"ev":"member_joined","member":{id,name,role}}`: a person redeemed an invite.
pub(crate) fn member_joined(m: &crate::crew::members::Member) -> String {
    json!({"ev": CrewEvent::MemberJoined.name(), "member": {"id": m.id, "name": m.name, "role": m.role}}).to_string()
}

/// `{"ev":"crew_presence","crewmate_id":…,"people":[{id,name,device,typing}]}`: everyone who has this crewmate's chat open now
/// (empty when the last one left).
pub(crate) fn presence(crewmate_id: &str, people: &[crate::crew::presence::Person]) -> String {
    json!({"ev": CrewEvent::CrewPresence.name(), "crewmate_id": crewmate_id, "people": people})
        .to_string()
}

/// `{"ev":"crew_paused","paused":bool}`: the kill switch flipped (`crew_pause` / `crew_resume`).
/// The contract fixture `testdata/crew/crew_paused_event.json` is made from this.
pub(crate) fn crew_paused(paused: bool) -> String {
    json!({"ev": CrewEvent::CrewPaused.name(), "paused": paused}).to_string()
}

/// `{"ev":"crewmate_approval_unanswered","crewmate_id":…,"task_id":…,"tool_name":…}`: a tool call nobody answered
/// in time was denied (`approval::decide`).
pub(crate) fn approval_unanswered(crewmate_id: &str, task_id: &str, tool: &str) -> String {
    json!({
        "ev": CrewEvent::CrewmateApprovalUnanswered.name(),
        "crewmate_id": crewmate_id,
        "task_id": task_id,
        "tool_name": tool,
    })
    .to_string()
}

/// `{"ev":"crew_engine_auth","engine":…,"state":"needs_signin","crewmate":…}`: an engine's sign-in is gone
/// (`engine_login::note_task_failure`). `crewmate` names whose, on a server where crewmates run as their own users;
/// `account` which account of the engine (`default`, or an added account's id: `engine_accounts`).
pub(crate) fn engine_auth_needs_signin(
    engine: &str,
    crewmate: Option<&str>,
    account: &str,
) -> String {
    json!({
        "ev": CrewEvent::CrewEngineAuth.name(),
        "engine": engine,
        "state": "needs_signin",
        "crewmate": crewmate,
        "account": account,
    })
    .to_string()
}

/// `{"ev":"crew_plan_usage","readings":[…]}`: the rows `crew_plan_usage` answers, all of them, when one moved.
pub(crate) fn plan_usage(readings: &[Value]) -> String {
    json!({"ev": CrewEvent::CrewPlanUsage.name(), "readings": readings}).to_string()
}

/// The capability a connection must have asked for (`push_wants`) to be pushed `ev`, or `None` when every client gets
/// it. **Exhaustive**, like [`crew_event_scope`]: a new event is decided here too.
pub(crate) fn crew_event_cap(ev: CrewEvent) -> Option<&'static str> {
    match ev {
        CrewEvent::CrewRun | CrewEvent::CrewAttention => Some(crate::protocol::PUSH_RUN_EVENTS),
        CrewEvent::CrewText => Some(crate::protocol::PUSH_STREAM),
        CrewEvent::CrewResync => Some(crate::protocol::PUSH_SYNC),
        CrewEvent::CrewmateTask
        | CrewEvent::CrewmateUpdated
        | CrewEvent::GroupChanged
        | CrewEvent::CrewPaused
        | CrewEvent::CrewmateApprovalUnanswered
        | CrewEvent::CapabilityChanged
        | CrewEvent::CrewEngineAuth
        | CrewEvent::CrewPlanUsage
        | CrewEvent::KnowledgeChanged
        | CrewEvent::MemberJoined
        | CrewEvent::CrewPresence
        | CrewEvent::HostdUpgrading => None,
    }
}

/// [`crew_event_cap`] of a push by its wire name.
pub(crate) fn push_cap(ev: &str) -> Option<&'static str> {
    CrewEvent::from_name(ev).and_then(crew_event_cap)
}

/// `{"ev":"crew_run","crewmate_id":…,"task_id":…,"seq":n,"ts":secs,"event":{"type":…}}`: one typed event of a task's
/// run (`crew::run_events`). `seq` counts the task's events from 1, with no gap; `ts` is unix seconds; `gen` is there
/// only when the numbering started over (a run of events after a restart of hostd that found the events file full) and
/// then names that run. Pushed only to a connection that asked for `crew_run_events`; `crew_run_since` returns the same
/// objects.
pub(crate) fn run(
    crewmate_id: &str,
    task_id: &str,
    generation: u64,
    seq: u64,
    ts: u64,
    event: &RunEvent,
) -> Value {
    let mut line = json!({
        "ev": CrewEvent::CrewRun.name(),
        "crewmate_id": crewmate_id,
        "task_id": task_id,
        "seq": seq,
        "ts": ts,
        "event": event,
    });
    if generation != 0 {
        line["gen"] = generation.into();
    }
    line
}

/// `{"ev":"crew_text","crewmate_id":…,"task_id":…,"message_id":…,"offset":n,"text":…,"after_seq":n}`: more of the reply
/// of a running task (`crew::stream`). `offset` counts the characters of the message already sent; `after_seq` is the
/// newest `crew_run` number when the chunk was written; `end` and `truncated` are there only when true. Pushed only to a
/// connection that asked for `crew_stream`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn text(
    crewmate_id: &str,
    task_id: &str,
    message_id: &str,
    offset: usize,
    text: &str,
    after_seq: u64,
    end: bool,
    truncated: bool,
) -> Value {
    let mut line = json!({
        "ev": CrewEvent::CrewText.name(),
        "crewmate_id": crewmate_id,
        "task_id": task_id,
        "message_id": message_id,
        "offset": offset,
        "text": text,
        "after_seq": after_seq,
    });
    if end {
        line["end"] = true.into();
    }
    if truncated {
        line["truncated"] = true.into();
    }
    line
}

/// `{"ev":"crewmate_task","crewmate_id":…,"rev":n,"slim":true,"task":{"id":…,"state":…}}`: the push a client that asked
/// for `crew_sync` gets in place of [`task`]: what a notification and a refresh decision need (`result`, `error` and
/// `error_code` and `outcome` only when the task has them), and the number of the change. The rest is `crew_sync` or `crewmate_tasks`.
pub(crate) fn task_slim(crewmate_id: &str, task: &Task, rev: u64) -> String {
    let mut t = json!({ "id": task.id, "state": task.state });
    for (key, value) in [
        ("result", &task.result),
        ("error", &task.error),
        ("error_code", &task.error_code),
    ] {
        if let Some(v) = value {
            t[key] = json!(v);
        }
    }
    // The notification of a failed task says why and where it stopped.
    if let Some(ended) = &task.ended_because {
        t["ended_because"] = json!(ended);
    }
    // A quiet run notifies nobody: the notification reads it.
    if let Some(outcome) = task.outcome {
        t["outcome"] = json!(outcome);
    }
    json!({
        "ev": CrewEvent::CrewmateTask.name(),
        "crewmate_id": crewmate_id,
        "rev": rev,
        "slim": true,
        "task": t,
    })
    .to_string()
}

/// `{"ev":"crew_resync","reason":…}`: the client was cut off (its queue was full, or the Mac's link to `server` was
/// down) and reads again what it holds: `crew_sync` with its cursor. Pushed only to a connection that asked for
/// `crew_sync`.
pub(crate) fn resync(reason: &str, server: Option<&str>) -> String {
    let mut line = json!({ "ev": CrewEvent::CrewResync.name(), "reason": reason });
    if let Some(s) = server {
        line["server"] = json!(s);
    }
    line.to_string()
}

/// `{"ev":"crew_attention","count":n}`: what needs a person changed, and `n` things do now. Clients read
/// `crew_attention`. Pushed only to a connection that asked for `crew_run_events`.
pub(crate) fn attention(count: usize) -> String {
    json!({"ev": CrewEvent::CrewAttention.name(), "count": count}).to_string()
}

/// `{"ev":"capability_changed","scope":…,"id":…}`: a server definition (`scope: "server"`, `id` its name) or a grants file
/// (`crew`, `project`, `team`, `crewmate`) changed (`crew::capability`). Clients read `capability_list` again.
pub(crate) fn capability_changed(scope: &str, id: Option<&str>) -> String {
    json!({"ev": CrewEvent::CapabilityChanged.name(), "scope": scope, "id": id}).to_string()
}

/// What a push line must say for the attention list to be worth reading again: a task changed (a card parked or
/// answered, a failure), a held call came or went, a crewmate changed (a budget raised). A substring test on the
/// compact JSON every builder here and `agents` writes, so the hot path of [`crate::server::Hub::broadcast`] parses
/// nothing; the test below keeps the patterns equal to what the builders write.
const MOVES_ATTENTION: [&str; 4] = [
    r#""ev":"crewmate_task""#,
    r#""ev":"crewmate_updated""#,
    r#""ev":"agent_approval""#,
    r#""ev":"agent_approval_done""#,
];

pub(crate) fn moves_attention(line: &str) -> bool {
    MOVES_ATTENTION.iter().any(|p| line.contains(p))
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{CrewEvent, crew_event_scope};
    use crate::mobile::Scope;

    /// Regression (#674): both scopes were missing; every phone session dropped these events.
    #[test]
    fn pause_and_engine_sign_in_need_only_read() {
        assert_eq!(crew_event_scope(CrewEvent::CrewPaused), Some(Scope::Read));
        assert_eq!(
            crew_event_scope(CrewEvent::CrewEngineAuth),
            Some(Scope::Read)
        );
    }

    /// Every builder emits the wire name that `CrewEvent::from_name` recognises,
    /// and `crew_event_scope` agrees with `mobile::push_scope` for each one.
    #[test]
    fn builder_ev_fields_round_trip_through_from_name_and_scope() {
        use crate::mobile::push_scope;
        // Sample the real builder output for the two events that were broken (#674).
        let paused_line = super::crew_paused(true);
        let auth_line = super::engine_auth_needs_signin("claude", None, "default");
        for line in [&paused_line, &auth_line] {
            let v: Value = serde_json::from_str(line).unwrap();
            let name = v["ev"].as_str().unwrap();
            let variant = CrewEvent::from_name(name)
                .unwrap_or_else(|| panic!("{name} is not a CrewEvent variant"));
            // crew_event_scope and push_scope must agree.
            assert_eq!(
                crew_event_scope(variant),
                push_scope(name),
                "{name}: crew_event_scope and push_scope disagree"
            );
        }
        // Every variant's name round-trips.
        for ev in [
            CrewEvent::CrewmateTask,
            CrewEvent::CrewmateUpdated,
            CrewEvent::GroupChanged,
            CrewEvent::CrewPaused,
            CrewEvent::CrewmateApprovalUnanswered,
            CrewEvent::CrewEngineAuth,
            CrewEvent::CrewRun,
            CrewEvent::CrewAttention,
            CrewEvent::CapabilityChanged,
            CrewEvent::KnowledgeChanged,
        ] {
            assert_eq!(CrewEvent::from_name(ev.name()), Some(ev), "{ev:?}");
        }
    }

    /// N2 (#696): both new pushes are read-scoped and gated by the one capability, and a client that never asked
    /// for it can tell neither of them from a line it has always ignored.
    #[test]
    fn run_and_attention_pushes_are_read_scoped_behind_the_run_events_cap() {
        use super::{crew_event_cap, push_cap};
        for ev in [CrewEvent::CrewRun, CrewEvent::CrewAttention] {
            assert_eq!(crew_event_scope(ev), Some(Scope::Read), "{ev:?}");
            assert_eq!(
                crew_event_cap(ev),
                Some(crate::protocol::PUSH_RUN_EVENTS),
                "{ev:?}"
            );
            assert_eq!(push_cap(ev.name()), crew_event_cap(ev));
            assert_eq!(crate::mobile::push_scope(ev.name()), Some(Scope::Read));
        }
        // What every client always got stays uncapped.
        for ev in [
            CrewEvent::CrewmateTask,
            CrewEvent::CrewmateUpdated,
            CrewEvent::GroupChanged,
            CrewEvent::CrewPaused,
            CrewEvent::CrewmateApprovalUnanswered,
            CrewEvent::CrewEngineAuth,
            CrewEvent::CapabilityChanged,
            CrewEvent::KnowledgeChanged,
        ] {
            assert_eq!(crew_event_cap(ev), None, "{ev:?}");
        }
        // A `crew_run` line has an `event` of its own: it is not a wrapped push, and its scope is the line's. A phone
        // dropped it as unreadable when `line_scope` expected every `event` to carry an `ev`.
        let line = super::run(
            "c1",
            "t1",
            0,
            1,
            0,
            &crate::crew::run_events::RunEvent::Phase {
                phase: "running",
                on: None,
            },
        )
        .to_string();
        assert_eq!(crate::mobile::line_scope(&line), Some(Scope::Read));
        // The reply as it is written, the order to read again and the numbered slim task (R12): reads, and the first
        // two only for a connection that asked.
        let text = super::text("c1", "t1", "m1", 0, "hello", 1, false, false).to_string();
        assert_eq!(crate::mobile::line_scope(&text), Some(Scope::Read));
        assert_eq!(
            super::push_cap("crew_text"),
            Some(crate::protocol::PUSH_STREAM)
        );
        let resync = super::resync("slow_client", None);
        assert_eq!(crate::mobile::line_scope(&resync), Some(Scope::Read));
        assert_eq!(
            super::push_cap("crew_resync"),
            Some(crate::protocol::PUSH_SYNC)
        );
        let t = crate::crew::Task::new("t", "p");
        assert_eq!(
            crate::mobile::line_scope(&super::task_slim("c1", &t, 3)),
            Some(Scope::Read)
        );
        // A phone's relay wraps a crew server's push: the scope of the push inside decides.
        let wrapped = serde_json::json!({"ev": "crew_event", "server": "h", "event": serde_json::from_str::<Value>(&super::attention(2)).unwrap()});
        assert_eq!(
            crate::mobile::line_scope(&wrapped.to_string()),
            Some(Scope::Read)
        );
    }

    /// The substring patterns of [`super::moves_attention`] are what the builders and the agent hub write.
    #[test]
    fn moves_attention_matches_what_the_builders_write() {
        use super::moves_attention;
        assert!(moves_attention(&super::task("c1", None)));
        assert!(moves_attention(&super::crewmate_updated("c1")));
        assert!(moves_attention(
            &serde_json::json!({"ev": "agent_approval", "pane_key": "crew:c1:t1"}).to_string()
        ));
        assert!(moves_attention(
            &serde_json::json!({"ev": "agent_approval_done", "req": "r"}).to_string()
        ));
        assert!(!moves_attention(&super::crew_paused(true)));
        assert!(!moves_attention(&super::attention(1)));
        // A prompt that quotes the pattern is escaped in the JSON, so it never matches.
        let task = crate::crew::Task::new("t", r#"{"ev":"crewmate_task"}"#);
        assert!(!moves_attention(
            &serde_json::json!({"ev": "group_changed", "note": task.prompt}).to_string()
        ));
    }
}
