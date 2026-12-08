//! The push events a crew server broadcasts to every client (desktop, phone, the Mac's relay).
//! The one place their JSON is built: clients read these keys, and the contract fixture
//! `apps/mobile/test/fixtures/crewmate_task_event.json` is made from [`task`].

use serde_json::json;

use crate::crew::Task;

/// `{"ev":"crewmate_task","crewmate_id":…}`: a task of this crewmate changed. With `Some(task)` the
/// event carries the task itself (`"task"`); without, clients refetch `crewmate_tasks`.
pub(crate) fn task(crewmate_id: &str, task: Option<&Task>) -> String {
    match task {
        Some(t) => json!({"ev": "crewmate_task", "crewmate_id": crewmate_id, "task": t}),
        None => json!({"ev": "crewmate_task", "crewmate_id": crewmate_id}),
    }
    .to_string()
}

/// `{"ev":"crewmate_updated","crewmate_id":…}`: the crewmate's definition changed.
pub(crate) fn crewmate_updated(crewmate_id: &str) -> String {
    json!({"ev": "crewmate_updated", "crewmate_id": crewmate_id}).to_string()
}

/// `{"ev":"group_changed","group_id":…}`: a crew group was made, renamed, deleted or got or lost a member (#804).
/// Clients list the groups again.
pub(crate) fn group_changed(group_id: &str) -> String {
    json!({"ev": "group_changed", "group_id": group_id}).to_string()
}

/// `{"ev":"crew_paused","paused":bool}`: the kill switch flipped (`crew_pause` / `crew_resume`).
/// The contract fixture `apps/desktop/src/__fixtures__/crew_paused_event.json` is made from this.
pub(crate) fn crew_paused(paused: bool) -> String {
    json!({"ev": "crew_paused", "paused": paused}).to_string()
}

/// `{"ev":"crewmate_approval_unanswered","crewmate_id":…,"task_id":…,"tool_name":…}`: a tool call nobody answered
/// in time was denied (`approval::decide`).
pub(crate) fn approval_unanswered(crewmate_id: &str, task_id: &str, tool: &str) -> String {
    json!({"ev": "crewmate_approval_unanswered", "crewmate_id": crewmate_id, "task_id": task_id, "tool_name": tool})
        .to_string()
}

/// `{"ev":"crew_engine_auth","engine":…,"state":"needs_signin","crewmate":…}`: an engine's sign-in is gone
/// (`engine_login::note_task_failure`). `crewmate` names whose, on a server where crewmates run as their own users.
pub(crate) fn engine_auth_needs_signin(engine: &str, crewmate: Option<&str>) -> String {
    json!({"ev": "crew_engine_auth", "engine": engine, "state": "needs_signin", "crewmate": crewmate}).to_string()
}

#[cfg(test)]
mod tests {
    use crate::mobile::{Scope, push_scope};

    /// Events a crew server builds that never go to a phone, each with the reason. Everything else a builder in
    /// this module makes needs a `mobile::push_scope` entry: without one the phone session drops the push
    /// (`mobile::line_scope` is `None`), as `crew_paused` and `crew_engine_auth` were before #674.
    const DESKTOP_ONLY: &[(&str, &str)] = &[];

    /// Every `"ev": "<name>"` this module builds, read from the source so a new builder cannot be missed.
    fn built_events() -> Vec<String> {
        let src = include_str!("events.rs");
        let src = &src[..src.find("#[cfg(test)]").unwrap()];
        let mut names: Vec<String> = src
            .split("\"ev\": \"")
            .skip(1)
            .map(|rest| rest[..rest.find('"').unwrap()].to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn every_crew_event_reaches_a_phone_or_is_desktop_only_on_purpose() {
        let built = built_events();
        assert!(built.len() >= 6, "the scan found too few events: {built:?}");
        for ev in &built {
            let desktop_only = DESKTOP_ONLY.iter().find(|(n, _)| n == ev);
            match (push_scope(ev), desktop_only) {
                (Some(_), None) => {}
                (None, Some((_, why))) => assert!(!why.is_empty(), "{ev}: say why"),
                (None, None) => panic!(
                    "{ev}: no mobile::push_scope entry, so no phone ever gets it; add one, or list it in DESKTOP_ONLY with the reason"
                ),
                (Some(_), Some(_)) => {
                    panic!("{ev}: has a push_scope entry and is listed DESKTOP_ONLY; drop one")
                }
            }
        }
        for (ev, _) in DESKTOP_ONLY {
            assert!(built.iter().any(|b| b == ev), "{ev} is no longer built");
        }
    }

    /// Both events carry no tool input, so `read` is enough.
    #[test]
    fn pause_and_engine_sign_in_need_only_read() {
        assert_eq!(push_scope("crew_paused"), Some(Scope::Read));
        assert_eq!(push_scope("crew_engine_auth"), Some(Scope::Read));
    }

    /// The crew's events are built here and nowhere else: an inline `json!({"ev": ..})` in the engine sign-in
    /// module would hide from the scan above.
    #[test]
    fn engine_login_builds_no_event_of_its_own() {
        let src = include_str!("engine_login.rs");
        let src = &src[..src.find("#[cfg(test)]").unwrap()];
        assert!(!src.contains("\"ev\": \""), "build it in crew/events.rs");
    }
}
