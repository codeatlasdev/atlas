//! The push events a crew server broadcasts to every client (desktop, phone, the Mac's relay).
//! The one place their JSON is built: clients read these keys, and the contract fixture
//! `apps/mobile/test/fixtures/crewmate_task_event.json` is made from [`task`].
//!
//! # Compile-time completeness
//!
//! [`CrewEvent`] enumerates every event this module builds. [`crew_event_scope`] is an exhaustive
//! match on it that returns the [`Scope`] a phone needs to receive the event, or `None` for the
//! desktop-only ones. Adding a new event variant without a decision arm fails to compile, so the
//! omission that caused #674 (`crew_paused`, `crew_engine_auth` missing from `push_scope`) cannot
//! recur.

use serde_json::json;

use crate::crew::Task;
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
    }
}

// ── builders ────────────────────────────────────────────────────────────────

/// `{"ev":"crewmate_task","crewmate_id":…}`: a task of this crewmate changed. With `Some(task)` the
/// event carries the task itself (`"task"`); without, clients refetch `crewmate_tasks`.
pub(crate) fn task(crewmate_id: &str, task: Option<&Task>) -> String {
    let ev = CrewEvent::CrewmateTask.name();
    match task {
        Some(t) => json!({"ev": ev, "crewmate_id": crewmate_id, "task": t}),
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

/// `{"ev":"crew_paused","paused":bool}`: the kill switch flipped (`crew_pause` / `crew_resume`).
/// The contract fixture `apps/desktop/src/__fixtures__/crew_paused_event.json` is made from this.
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
/// (`engine_login::note_task_failure`). `crewmate` names whose, on a server where crewmates run as their own users.
pub(crate) fn engine_auth_needs_signin(engine: &str, crewmate: Option<&str>) -> String {
    json!({
        "ev": CrewEvent::CrewEngineAuth.name(),
        "engine": engine,
        "state": "needs_signin",
        "crewmate": crewmate,
    })
    .to_string()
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
        let auth_line = super::engine_auth_needs_signin("claude", None);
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
        ] {
            assert_eq!(CrewEvent::from_name(ev.name()), Some(ev), "{ev:?}");
        }
    }
}
