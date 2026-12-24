use super::*;
use crate::report::tests::{check_fixture, server};

const DAY: u64 = 24 * 3600;

fn off() -> Outbound {
    Outbound::new(None, "curl-must-not-run")
}

#[test]
fn while_off_nothing_is_recorded_and_no_id_exists() {
    let home = tempfile::tempdir().unwrap();
    mark(home.path(), Milestone::StackHealthy);
    send_if_due(home.path(), &off(), WEEK_S);
    assert!(!file(home.path()).exists());
    let shown = signal(home.path(), &load(home.path()));
    assert_eq!(shown.id, NO_ID);
    assert!(shown.milestones.is_empty());
}

#[cfg(unix)]
#[test]
fn a_build_with_the_switch_off_runs_no_request_even_when_turned_on() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let ran = home.path().join("ran");
    let curl = home.path().join("curl");
    std::fs::write(&curl, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Outbound::new(None, &curl);
    set(home.path(), &out, true).unwrap().unwrap();
    send_if_due(home.path(), &out, WEEK_S);
    take_ask(home.path(), &out, WEEK_S);
    assert_eq!(out.available(), crate::outbound::SEND_ENABLED);
    assert_eq!(ran.exists(), crate::outbound::SEND_ENABLED);
}

#[test]
fn one_message_a_week_and_off_deletes_what_was_sent() {
    let home = tempfile::tempdir().unwrap();
    let (url, got) = server(&[(200, "{}"), (200, "{}"), (200, "{}")]);
    let out = Outbound::new(Some(url), "curl");
    set(home.path(), &out, true).unwrap().unwrap();
    mark(home.path(), Milestone::AgentSession);
    let shown = signal(home.path(), &load(home.path()));
    send_if_due(home.path(), &out, 100 * WEEK_S);
    send_if_due(home.path(), &out, 100 * WEEK_S + DAY);
    send_if_due(home.path(), &out, 101 * WEEK_S);
    set(home.path(), &out, false).unwrap().unwrap();

    let first = got.recv().unwrap().1;
    assert_eq!(
        first,
        serde_json::to_string(&shown).unwrap(),
        "show is what is sent"
    );
    assert!(got.recv().unwrap().0.starts_with("POST /api/usage "));
    let (line, body) = got.recv().unwrap();
    assert!(line.starts_with("DELETE /api/usage "), "{line}");
    assert!(body.contains(&shown.id));
    let s = load(home.path());
    assert!(!s.enabled && s.id.is_none() && s.pending_delete.is_none());
}

#[test]
fn a_deletion_that_did_not_get_through_is_tried_again() {
    let home = tempfile::tempdir().unwrap();
    let (url, got) = server(&[(200, "{}"), (503, "{}"), (200, "{}")]);
    let out = Outbound::new(Some(url), "curl");
    set(home.path(), &out, true).unwrap().unwrap();
    send_if_due(home.path(), &out, WEEK_S);
    assert_eq!(
        set(home.path(), &out, false).unwrap(),
        Err(Refusal::Refused(503))
    );
    assert!(load(home.path()).pending_delete.is_some());
    send_if_due(home.path(), &out, 2 * WEEK_S);
    assert!(load(home.path()).pending_delete.is_none());
    assert_eq!(got.iter().count(), 3, "no weekly message after off");
}

#[test]
fn the_app_asks_once_and_never_on_the_first_days() {
    let home = tempfile::tempdir().unwrap();
    let (url, _got) = server(&[]);
    let out = Outbound::new(Some(url), "curl");
    assert!(!take_ask(home.path(), &out, 0), "first run");
    assert!(!take_ask(home.path(), &out, DAY));
    assert!(take_ask(home.path(), &out, ASK_AFTER_S));
    assert!(
        !take_ask(home.path(), &out, ASK_AFTER_S + WEEK_S),
        "never twice"
    );
}

/// `site/functions` reads this file in its tests: the real producer's shape. `UPDATE_FIXTURES=1` writes it.
#[test]
fn the_usage_fixture_is_what_the_client_sends() {
    let home = tempfile::tempdir().unwrap();
    set(home.path(), &off(), true).unwrap().unwrap();
    mark(home.path(), Milestone::StackHealthy);
    let mut sample = signal(home.path(), &load(home.path()));
    sample.id = "0123456789abcdef0123456789abcdef".into();
    sample.version = "1.5.0-alpha.32".into();
    sample.os = "macos".into();
    sample.arch = "aarch64".into();
    sample.channel = "alpha".into();
    check_fixture("usage.json", &serde_json::to_value(&sample).unwrap());
}
