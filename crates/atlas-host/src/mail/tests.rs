use super::directory::Row;
use super::send::{held_ms, may_write};
use super::store::Party;
use super::wire::{AgentMail, WHYS};
use super::*;

fn row(name: &str, key: &str, state: &'static str, draft: bool) -> Row {
    Row {
        name: name.into(),
        key: key.into(),
        engine: name.rsplit('/').next().unwrap().into(),
        worktree: "shop-cli".into(),
        cwd: "/work/shop-cli".into(),
        state,
        now: "Fixing the login test".into(),
        needs: None,
        level: 0,
        pane: Some("pane-1".into()),
        pty: Some(format!("pty-{key}")),
        conversation: None,
        draft,
        far: None,
        crewmate: None,
        title: String::new(),
        since: 0,
    }
}

fn message(from: Party, to: &Row, state: State) -> Message {
    Message {
        channel: None,
        id: "9f2c11aa".into(),
        client_id: None,
        from,
        to: Party {
            name: to.name.clone(),
            key: Some(to.key.clone()),
        },
        kind: Kind::Say,
        text: "main is red: do not land yet".into(),
        reply_to: None,
        sent_at: 1_798_588_800_000,
        expires_at: 1_798_675_200_000,
        state,
        reason: None,
        level: None,
        not_before: 0,
        nudged: false,
        delivered_at: None,
        read_at: None,
        tries: 0,
        task: None,
        read_only: false,
    }
}

// The app's tests read this file: it is what hostd really sends (`UPDATE_FIXTURES=1` rewrites it).
#[test]
fn the_app_reads_what_hostd_sends() {
    let claude = row("shop-cli/claude", "pane:a:claude", "idle", false);
    let omp = row("shop-cli/omp", "pane:b:omp", "waiting", false);
    let rows = vec![claude.clone(), omp.clone()];
    let from = Party {
        name: claude.name.clone(),
        key: Some(claude.key.clone()),
    };
    let mail: Vec<Value> = [
        State::Waiting,
        State::Delivered,
        State::Read,
        State::Answered,
        State::Refused,
        State::Expired,
    ]
    .into_iter()
    .map(|state| {
        let mut m = message(from.clone(), &omp, state);
        if state == State::Refused {
            m.reason = Some("more_power".into());
        }
        if state == State::Answered {
            (m.kind, m.reply_to) = (Kind::Ask, Some("01aa22bb".into()));
        }
        json!(AgentMail::of(&m, &rows, false))
    })
    .collect();
    assert_eq!(mail[0]["why"], "permission");
    assert_eq!(mail[4]["why"], "more_power");
    assert!(mail[2].get("why").is_none());
    let live = serde_json::to_string_pretty(
        &json!({"mail": mail, "names": [claude.wire("k51q", false)], "whys": WHYS}),
    )
    .unwrap()
        + "\n";
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src/lib/__fixtures__/agent-mail.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&file, &live).unwrap();
    }
    let kept: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("UPDATE_FIXTURES=1")).unwrap();
    assert_eq!(kept, serde_json::from_str::<Value>(&live).unwrap());
}

#[test]
fn each_cause_has_its_own_code() {
    let from = Party {
        name: "wt/claude".into(),
        key: Some("pane:a:claude".into()),
    };
    let to = row("wt/omp", "pane:b:omp", "idle", false);
    let why = |state: State, reason: Option<&str>, rows: &[Row]| {
        let mut m = message(from.clone(), &to, state);
        m.reason = reason.map(str::to_string);
        AgentMail::of(&m, rows, false).why
    };
    let listed = std::slice::from_ref(&to);
    for (reason, code) in [
        ("more_power", "more_power"),
        ("members", "members"),
        ("failed", "failed"),
        ("cancelled", "cancelled"),
        ("chat.sign_in", "engine"),
    ] {
        assert_eq!(why(State::Refused, Some(reason), listed), Some(code));
    }
    for (reason, code) in [("unknown", "unknown"), ("taken", "taken")] {
        assert_eq!(why(State::Waiting, Some(reason), listed), Some(code));
    }
    for (state, code) in [("off", "away"), ("paused", "paused"), ("unknown", "silent")] {
        let rows = [row("wt/omp", "pane:b:omp", state, false)];
        assert_eq!(why(State::Waiting, None, &rows), Some(code));
    }
    assert_eq!(why(State::Waiting, None, &[]), Some("silent"));
}

#[test]
fn a_waiting_message_says_what_holds_it() {
    let from = Party::person();
    for (state, draft, quiet, why) in [
        ("idle", true, false, Some("draft")),
        ("working", false, false, Some("busy")),
        ("waiting", true, false, Some("permission")),
        ("idle", false, true, None),
    ] {
        let to = row("wt/omp", "pane:b:omp", state, draft);
        let m = message(from.clone(), &to, State::Waiting);
        assert_eq!(AgentMail::of(&m, &[to], quiet).why, why, "{state} {draft}");
    }
}

fn sent(store: &mut Store, from: &str, to: &str, text: &str, at: u64) -> Message {
    let party = |name: &str| Party {
        name: name.into(),
        key: Some(format!("pane:{name}")),
    };
    let omp = row("wt/omp", "pane:b:omp", "idle", false);
    let mut m = message(party(from), &omp, State::Delivered);
    (m.id, m.to, m.text, m.sent_at) = (format!("{at}"), party(to), text.into(), at);
    store.messages.insert(m.id.clone(), m.clone());
    m
}

fn reason(r: Result<(), Failure>) -> Option<String> {
    match r {
        Err(Failure::Coded(c)) => c.args["reason"].as_str().map(str::to_string),
        _ => None,
    }
}

// Two agents that worked together for a day were told "the limit of messages between the two reached".
#[test]
fn days_of_talk_are_never_held_and_only_a_runaway_is_slowed() {
    let mut store = Store::default();
    let now = 100_000_000;
    // Five hundred messages, one a minute, back and forth: work, not a loop.
    for i in 1..=500_u64 {
        let (from, to) = if i % 2 == 0 { ("b", "a") } else { ("a", "b") };
        sent(&mut store, from, to, &format!("n{i}"), now - i * 60_000);
    }
    let mut next = sent(&mut store, "a", "b", "hello", now - REPEAT_MS);
    next.id = "new".into();
    next.text = "one more".into();
    assert_eq!(held_ms(&store, &next, now), 0);
    // The same text again waits, longer each time.
    sent(&mut store, "a", "b", "one more", now - 60_000);
    assert_eq!(held_ms(&store, &next, now), 30_000);
    sent(&mut store, "a", "b", "one more", now - 59_000);
    assert_eq!(held_ms(&store, &next, now), 60_000);
    // A burst in seconds waits, both directions counted; another pair does not.
    next.text = "new words".into();
    for i in 0..BURST {
        sent(&mut store, "b", "a", &format!("x{i}"), now - 100 - i);
    }
    assert_eq!(held_ms(&store, &next, now), 2_000);
    let mut other = next.clone();
    other.to.key = Some("pane:c".into());
    other.to.name = "c".into();
    assert_eq!(held_ms(&store, &other, now), 0);
}

#[test]
fn a_more_powerful_agent_takes_nothing_from_a_weaker_one() {
    let store = Store::default();
    let mut asks = row("wt/claude", "a", "idle", false);
    let mut bypass = row("wt/omp", "b", "idle", false);
    bypass.level = 2;
    assert_eq!(
        reason(may_write(&store, &asks, &bypass)),
        Some("more_power".into())
    );
    assert_eq!(reason(may_write(&store, &bypass, &asks)), None);
    asks.level = 2;
    assert_eq!(reason(may_write(&store, &asks, &bypass)), None);
}

#[test]
fn what_was_kept_is_read_back_by_the_next_hostd() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::load(dir.path(), 0);
    let to = row("wt/omp", "pane:b:omp", "idle", false);
    store
        .put(message(Party::person(), &to, State::Waiting))
        .unwrap();
    store.set_quiet(true, PERSON).unwrap();
    let again = Store::load(dir.path(), 1_798_588_800_000);
    assert!(again.quiet);
    assert_eq!(again.messages["9f2c11aa"].state, State::Waiting);
    assert_eq!(
        again.messages["9f2c11aa"].text,
        "main is red: do not land yet"
    );
}

// Agents talk with no limit, so ended messages are forgotten while hostd runs, not only when it loads.
#[test]
fn ended_messages_do_not_pile_up_while_hostd_runs() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::load(dir.path(), 0);
    let to = row("wt/omp", "pane:b:omp", "idle", false);
    let now = 100 * 24 * 3_600_000;
    for i in 0..2_100_u64 {
        let mut m = message(Party::person(), &to, State::Read);
        (m.id, m.sent_at) = (format!("r{i}"), now - 10_000 + i);
        store.put(m).unwrap();
    }
    let mut old = message(Party::person(), &to, State::Read);
    (old.id, old.sent_at) = ("old".into(), now - 8 * 24 * 3_600_000);
    store.put(old.clone()).unwrap();
    let mut open = old;
    (open.id, open.state) = ("open".into(), State::Waiting);
    store.put(open).unwrap();
    store.prune(now);
    assert_eq!(store.messages.len(), 2_001);
    assert!(store.messages.contains_key("open") && store.messages.contains_key("r2099"));
    assert!(!store.messages.contains_key("old") && !store.messages.contains_key("r0"));
    assert_eq!(Store::load(dir.path(), now).messages.len(), 2_001);
}
