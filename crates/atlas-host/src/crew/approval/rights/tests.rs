//! Command × power (`super::rights`): what an agent may do with the crew of a person's computer.

use serde_json::{Value, json};

use super::{Asker, Crew, rights};
use crate::protocol::HostCmd;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Got {
    Ok,
    OnlyLooks,
    Refused,
}
use Got::{Ok as Yes, OnlyLooks as Looks, Refused as No};

fn crew(server: bool) -> Crew {
    Crew {
        server,
        hosting: true,
        mates: vec![("ask".into(), 0), ("edits".into(), 1), ("bypass".into(), 2)],
        default_level: 0,
    }
}

fn run(asker: Asker, crew: &Crew, name: &str, args: &Value) -> Got {
    let mut cmd = HostCmd::crew_inner(name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
    match rights(asker, &mut cmd, crew) {
        Err(_) => No,
        Ok(()) => match cmd {
            HostCmd::CrewmateTask {
                read_only: true, ..
            } => Looks,
            _ => Yes,
        },
    }
}

#[test]
fn rights_follow_the_power_the_agent_already_has() {
    let task = |id: &str| json!({"id": id, "prompt": "p", "source": "cli"});
    let create =
        |mode: &str| json!({"name": "n", "role": "r", "agent": "claude", "approval": mode});
    // command, arguments, then what each asker gets: unknown, asks, edits, bypass.
    #[rustfmt::skip]
    let table: Vec<(&str, Value, [Got; 4])> = vec![
        ("crewmate_list", json!({}), [Yes, Yes, Yes, Yes]),
        ("crewmate_tasks", json!({"id": "bypass"}), [Yes, Yes, Yes, Yes]),
        ("crewmate_task", task("ask"), [Yes, Yes, Yes, Yes]),
        ("crewmate_task", task("edits"), [Looks, Looks, Yes, Yes]),
        ("crewmate_task", task("bypass"), [Looks, Looks, Looks, Yes]),
        ("crewmate_task", task("nobody"), [Looks, Looks, Looks, Yes]),
        ("crew_send", json!({"prompt": "p", "source": "cli"}), [No, No, No, Yes]),
        ("crewmate_create", create("ask"), [Yes, Yes, Yes, Yes]),
        ("crewmate_create", create("edits"), [No, No, Yes, Yes]),
        ("crewmate_create", create("bypass"), [No, No, No, Yes]),
        ("crewmate_create", create("full"), [No, No, No, Yes]),
        ("crewmate_set_approval", json!({"id": "ask", "mode": "bypass"}), [No, No, No, Yes]),
        ("crewmate_update", json!({"id": "ask", "approval": "bypass"}), [No, No, No, Yes]),
        ("crewmate_delete", json!({"id": "ask"}), [No, No, No, Yes]),
        ("crewmate_cancel", json!({"id": "ask", "task": "t"}), [No, No, No, Yes]),
        ("crewmate_answer", json!({"id": "ask", "ask_id": "a", "text": "y"}), [No, No, No, Yes]),
        ("crewmate_triggers_set", json!({"id": "ask", "triggers": []}), [No, No, No, Yes]),
        ("crew_settings_set", json!({"allow_bypass": true}), [No, No, No, Yes]),
        ("crew_pause", json!({}), [No, No, No, Yes]),
        ("crewmate_secret_set", json!({"id": "ask", "key": "A", "value": "v"}), [No, No, No, Yes]),
        ("push_register", json!({"token": "t", "platform": "ios"}), [No, No, No, Yes]),
        ("mobile_pair_start", json!({}), [No, No, No, Yes]),
        ("invite_create", json!({"name": "x", "role": "owner"}), [No, No, No, Yes]),
        ("member_add", json!({"name": "x", "role": "owner"}), [No, No, No, Yes]),
        ("member_project_set", json!({"id": "m", "group": "g", "role": "operator"}), [No, No, No, Yes]),
    ];
    let askers = [None, Some(0), Some(1), Some(2)];
    let mine = crew(false);
    for (name, args, wanted) in &table {
        for (level, wanted) in askers.into_iter().zip(wanted) {
            let got = run(Asker::Agent(level), &mine, name, args);
            assert_eq!(got, *wanted, "{name} {args} for an agent at {level:?}");
        }
    }
}

#[test]
fn reach_and_hosting_are_a_persons_everywhere_and_a_server_keeps_its_own_rules() {
    let server = crew(true);
    let asks = Asker::Agent(Some(0));
    let pair = json!({});
    assert_eq!(run(asks, &server, "mobile_pair_start", &pair), No);
    let set = json!({"id": "ask", "mode": "bypass"});
    assert_eq!(run(asks, &server, "crewmate_set_approval", &set), Yes);
    // A crewmate hands out no reach, even in Bypass.
    let mate = Asker::Crewmate(Some(2));
    assert_eq!(run(mate, &crew(false), "mobile_pair_start", &pair), No);
    let mut not_yet = crew(false);
    not_yet.hosting = false;
    assert_eq!(run(asks, &not_yet, "crew_host_start", &pair), No);
    assert_eq!(
        run(Asker::Agent(Some(2)), &not_yet, "crew_host_start", &pair),
        Yes
    );
    // Asked again where crewmates already live, it changes nothing: `atlas crew create` sends it every time.
    assert_eq!(run(asks, &crew(false), "crew_host_start", &pair), Yes);
}

/// A refusal says what was refused, in a code the screens have words for.
#[test]
fn a_refusal_carries_the_code_of_what_was_refused() {
    let code = |asker: Asker, name: &str, args: Value| {
        let mut cmd = HostCmd::crew_inner(name, &args).unwrap();
        rights(asker, &mut cmd, &crew(false)).unwrap_err().code
    };
    let asks = Asker::Agent(Some(0));
    let answer = json!({"id": "ask", "ask_id": "a", "text": "y"});
    let mode = json!({"id": "ask", "mode": "bypass"});
    for (name, args) in [("crewmate_answer", answer), ("crewmate_set_approval", mode)] {
        assert_eq!(code(asks, name, args), "crew.approval.forbidden", "{name}");
    }
    let pair = json!({});
    assert_eq!(
        code(asks, "mobile_pair_start", pair.clone()),
        "crew.member.forbidden"
    );
    let mate = Asker::Crewmate(Some(0));
    assert_eq!(
        code(mate, "mobile_pair_start", pair),
        "crew.approval.forbidden"
    );
}
