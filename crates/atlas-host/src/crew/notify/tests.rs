//! The notifier without a hostd: what [`State`] decides at a given second, what [`policy::Policy`] accepts, and what
//! Telegram reads. Time is a number each call is handed, never a sleep.

use std::collections::BTreeMap;

use serde_json::json;

use super::policy::{Channel, Policy, QuietHours, Settings};
use super::state::{Out, Span, State};
use super::{Body, Category, Report, text};
use crate::crew::store::{Outcome, Task, TaskAction, TaskState};

/// 2026-03-02T00:00:00Z, a Monday midnight UTC.
const MIDNIGHT: u64 = 1_772_409_600;
const HOUR: u64 = 3600;

fn report(category: Category, crewmate: &str, key: &str) -> Report {
    Report {
        category,
        task_id: "t".into(),
        crewmate_id: crewmate.into(),
        crewmate: "Ana".into(),
        title: String::new(),
        decision_required: false,
        key: format!("{crewmate}:{key}"),
        body: Body::Outcome {
            result: Some("ok".into()),
            error: Some("boom".into()),
            ended: None,
            read_only: None,
        },
        addressed: None,
    }
}

fn quiet_hours(from: &str, to: &str, tz: Option<&str>, hold: Option<Vec<Category>>) -> Settings {
    Settings::of(Policy {
        quiet_hours: Some(QuietHours {
            from: from.into(),
            to: to.into(),
            tz: tz.map(String::from),
            hold,
        }),
        ..Default::default()
    })
}

fn counts(out: &[Out]) -> Vec<u32> {
    out.iter().map(|o| o.count).collect()
}

// ── bursts ───────────────────────────────────────────────────────────────────

// Ten failures of one trigger inside a minute: the first is told at once, and one message with the count follows when
// the minute ends. Nothing in between, and nothing after.
#[test]
fn ten_failures_of_one_trigger_in_a_minute_become_one_message_with_a_count() {
    let (s, mut st) = (Settings::default(), State::default());
    let mut now = MIDNIGHT;
    let first = st.admit(&s, report(Category::Failed, "c1", "trigger-a"), now);
    assert_eq!(counts(&first), [1], "the first failure is told at once");
    for _ in 1..10 {
        now += 5;
        assert!(
            st.admit(&s, report(Category::Failed, "c1", "trigger-a"), now)
                .is_empty()
        );
    }
    assert!(st.due(&s, MIDNIGHT + 59).is_empty(), "the window is open");
    let out = st.due(&s, MIDNIGHT + 60);
    assert_eq!(counts(&out), [10], "one message, standing for all ten");
    assert!(out[0].span == Span::Window);
    assert!(
        st.due(&s, MIDNIGHT + 600).is_empty(),
        "and nothing after it"
    );
}

// One failure alone in its window says nothing more when the window ends, and the next window starts clean.
#[test]
fn a_single_failure_is_not_repeated_when_its_window_ends() {
    let (s, mut st) = (Settings::default(), State::default());
    assert_eq!(
        counts(&st.admit(&s, report(Category::Failed, "c1", "k"), MIDNIGHT)),
        [1]
    );
    assert!(st.due(&s, MIDNIGHT + 60).is_empty());
    assert_eq!(
        counts(&st.admit(&s, report(Category::Failed, "c1", "k"), MIDNIGHT + 61)),
        [1],
        "a failure a minute later is news again"
    );
}

// Two automations of one crewmate are two keys: each is told, neither folded into the other.
#[test]
fn different_keys_do_not_fold_into_each_other() {
    let (s, mut st) = (Settings::default(), State::default());
    for key in ["a", "b", "c"] {
        assert_eq!(
            counts(&st.admit(&s, report(Category::Failed, "c1", key), MIDNIGHT)),
            [1],
            "{key}"
        );
    }
}

// A window the clock has passed ends the moment the next report of its key comes, even before anything swept it:
// the count is told, and the new report starts the next window.
#[test]
fn a_report_after_its_window_ends_it() {
    let (s, mut st) = (Settings::default(), State::default());
    st.admit(&s, report(Category::Failed, "c1", "k"), MIDNIGHT);
    st.admit(&s, report(Category::Failed, "c1", "k"), MIDNIGHT + 1);
    let out = st.admit(&s, report(Category::Failed, "c1", "k"), MIDNIGHT + 90);
    assert_eq!(
        counts(&out),
        [2, 1],
        "the old window's count, then the new report"
    );
}

// A crewmate past its rate limit tells no more messages that window, but loses none: they are counted per key and
// told when the window ends. A decision is exempt.
#[test]
fn a_crewmate_past_its_rate_limit_is_counted_not_lost() {
    let s = Settings::of(Policy {
        max_per_window: Some(2),
        ..Default::default()
    });
    let mut st = State::default();
    let mut told = vec![];
    for key in ["a", "b", "c", "d"] {
        told.extend(st.admit(&s, report(Category::Done, "busy", key), MIDNIGHT));
    }
    assert_eq!(told.len(), 2, "two messages in the window, the rest wait");
    // Another crewmate has its own allowance.
    assert_eq!(
        st.admit(&s, report(Category::Done, "calm", "a"), MIDNIGHT)
            .len(),
        1
    );
    // A decision always goes out.
    let mut ask = report(Category::NeedsYou, "busy", "ask-1");
    ask.decision_required = true;
    assert_eq!(st.admit(&s, ask, MIDNIGHT).len(), 1);

    let late = st.due(&s, MIDNIGHT + 60);
    let mut keys: Vec<_> = late.iter().map(|o| o.report.key.clone()).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["busy:c", "busy:d"],
        "each report held back is told once"
    );
    assert_eq!(counts(&late), [1, 1]);
}

// A decision is told once: the same card again inside its window is a replay, a different card is news.
#[test]
fn a_decision_is_told_once_per_key_and_window() {
    let (s, mut st) = (Settings::default(), State::default());
    let ask = |key: &str| {
        let mut r = report(Category::NeedsYou, "c1", key);
        r.decision_required = true;
        r
    };
    assert_eq!(st.admit(&s, ask("card-1"), MIDNIGHT).len(), 1);
    assert!(st.admit(&s, ask("card-1"), MIDNIGHT + 10).is_empty());
    assert_eq!(st.admit(&s, ask("card-2"), MIDNIGHT + 10).len(), 1);
    assert!(
        st.due(&s, MIDNIGHT + 60).is_empty(),
        "a replay is never turned into a count"
    );
    assert_eq!(st.admit(&s, ask("card-1"), MIDNIGHT + 61).len(), 1);
}

// ── quiet hours ──────────────────────────────────────────────────────────────

// Done is held between 22:00 and 07:00 and delivered when the hours end; a decision is told in the middle of them.
#[test]
fn quiet_hours_hold_done_until_they_end_and_never_hold_needs_you() {
    let s = quiet_hours("22:00", "07:00", None, None);
    let mut st = State::default();
    let night = MIDNIGHT + 23 * HOUR;
    assert!(
        st.admit(&s, report(Category::Done, "c1", "task-1"), night)
            .is_empty(),
        "held"
    );
    assert!(
        st.admit(&s, report(Category::Done, "c1", "task-2"), night + 60)
            .is_empty()
    );
    let mut card = report(Category::NeedsYou, "c1", "card");
    card.decision_required = true;
    assert_eq!(
        counts(&st.admit(&s, card, night + 120)),
        [1],
        "a decision is never held"
    );
    // A decision whose category is not needs_you but that says it needs one is not held either.
    let mut budget = report(Category::Budget, "c1", "budget");
    budget.decision_required = true;
    let s_all = quiet_hours(
        "22:00",
        "07:00",
        None,
        Some(vec![Category::Done, Category::Budget]),
    );
    assert_eq!(st.admit(&s_all, budget, night + 180).len(), 1);

    assert!(
        st.due(&s, MIDNIGHT + 24 * HOUR + 6 * HOUR + 59 * 60)
            .is_empty(),
        "06:59 still held"
    );
    let morning = st.due(&s, MIDNIGHT + 24 * HOUR + 7 * HOUR);
    let mut keys: Vec<_> = morning.iter().map(|o| o.report.key.as_str()).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["c1:task-1", "c1:task-2"],
        "one message per key, at 07:00"
    );
    assert!(morning.iter().all(|o| o.span == Span::Held));
    assert!(
        st.due(&s, MIDNIGHT + 48 * HOUR).is_empty(),
        "delivered once"
    );
}

// Reports of one key held through the night are one message that says how many it stands for.
#[test]
fn held_reports_of_one_key_are_one_message_with_their_count() {
    let s = quiet_hours("22:00", "07:00", None, None);
    let mut st = State::default();
    for i in 0..3 {
        st.admit(
            &s,
            report(Category::Done, "c1", "nightly"),
            MIDNIGHT + 23 * HOUR + i * 60,
        );
    }
    let out = st.due(&s, MIDNIGHT + 31 * HOUR);
    assert_eq!(counts(&out), [3]);
}

// The hours are on the clock of `tz`, not UTC; a window inside one day (`from` < `to`) works as well as one over midnight.
#[test]
fn quiet_hours_read_the_clock_of_their_time_zone() {
    // 23:30 in Sao Paulo (UTC-3) is 02:30 UTC.
    let s = quiet_hours("22:00", "07:00", Some("America/Sao_Paulo"), None);
    assert!(s.holds(Category::Done, MIDNIGHT + 2 * HOUR + 30 * 60));
    assert!(
        !s.holds(Category::Done, MIDNIGHT + 12 * HOUR),
        "09:00 in Sao Paulo"
    );
    // The same instant read as UTC is 02:30, inside the hours as well; 22:30 UTC is not 22:30 there.
    assert!(
        !s.holds(Category::Done, MIDNIGHT + 22 * HOUR + 30 * 60),
        "19:30 there"
    );

    let day = quiet_hours("12:00", "13:00", None, None);
    assert!(day.holds(Category::Done, MIDNIGHT + 12 * HOUR + 1));
    assert!(!day.holds(Category::Done, MIDNIGHT + 13 * HOUR));
    assert!(!day.holds(Category::Done, MIDNIGHT + 11 * HOUR + 59 * 60));
}

// What the hours hold is the policy's say; a decision is not up to it.
#[test]
fn quiet_hours_hold_what_the_policy_names() {
    let night = MIDNIGHT + 23 * HOUR;
    let default = quiet_hours("22:00", "07:00", None, None);
    assert!(default.holds(Category::Done, night));
    assert!(default.holds(Category::Digest, night));
    assert!(
        !default.holds(Category::Failed, night),
        "failures reach a person"
    );
    assert!(!default.holds(Category::NeedsYou, night));
    let only_failed = quiet_hours("22:00", "07:00", None, Some(vec![Category::Failed]));
    assert!(only_failed.holds(Category::Failed, night));
    assert!(!only_failed.holds(Category::Done, night));
    assert!(
        !Settings::default().holds(Category::Done, night),
        "no hours, no hold"
    );
}

// ── what is sent, to whom ────────────────────────────────────────────────────

// A quiet end is a report of its own category and reaches nobody; cancelled and running tasks are no report at all.
#[test]
fn a_quiet_end_reaches_nobody_and_only_ends_are_reports() {
    let mut task = Task::new("trigger", "p");
    task.state = TaskState::Done;
    task.outcome = Some(Outcome::Quiet);
    let r = Report::outcome("c1", "Ana", &task).expect("a quiet end is a report");
    assert_eq!(r.category, Category::Quiet);
    let (s, mut st) = (Settings::default(), State::default());
    assert!(s.channels(Category::Quiet).is_empty());
    assert!(
        st.admit(&s, r, MIDNIGHT).is_empty(),
        "and nothing is delivered"
    );

    for state in [
        TaskState::Queued,
        TaskState::Running,
        TaskState::Cancelled,
        TaskState::WaitingAction,
    ] {
        task.state = state;
        task.outcome = None;
        assert!(Report::outcome("c1", "Ana", &task).is_none(), "{state:?}");
    }
    task.state = TaskState::Failed;
    assert_eq!(
        Report::outcome("c1", "Ana", &task).unwrap().category,
        Category::Failed
    );
}

// The default policy is what hostd did, plus failures that push and cards that notify.
#[test]
fn the_default_policy_is_todays_behaviour_plus_failures_and_cards() {
    let s = Settings::default();
    use Channel::{Push, Telegram};
    assert_eq!(s.channels(Category::Done), [Telegram, Push]);
    assert_eq!(
        s.channels(Category::Failed),
        [Telegram, Push],
        "failures push now"
    );
    assert_eq!(s.channels(Category::NeedsYou), [Telegram, Push]);
    assert!(s.channels(Category::Quiet).is_empty());
    let all = Settings::of(Policy {
        channels: BTreeMap::from([(Category::Done, vec![Push])]),
        ..Default::default()
    });
    assert_eq!(
        all.channels(Category::Done),
        [Push],
        "the file overrides one category"
    );
    assert_eq!(
        all.channels(Category::Failed),
        [Telegram, Push],
        "and leaves the others"
    );
}

// One crewmate pushes one kind at most every 30 seconds; another kind, or another crewmate, is not held back.
#[test]
fn a_push_of_one_kind_waits_thirty_seconds_per_crewmate() {
    let mut st = State::default();
    assert!(st.push_allowed("c1", "task_done", MIDNIGHT));
    assert!(!st.push_allowed("c1", "task_done", MIDNIGHT + 29));
    assert!(st.push_allowed("c1", "task_failed", MIDNIGHT + 1));
    assert!(st.push_allowed("c2", "task_done", MIDNIGHT + 1));
    assert!(st.push_allowed("c1", "task_done", MIDNIGHT + 30));
}

// ── the policy section ───────────────────────────────────────────────────────

fn section(v: serde_json::Value) -> Result<Policy, String> {
    let p: Policy = serde_json::from_value(v).map_err(|e| e.to_string())?;
    p.check().map(|()| p)
}

#[test]
fn the_notify_section_is_checked() {
    assert!(section(json!({})).is_ok(), "every field is optional");
    assert!(
        section(json!({
            "channels": {"done": ["telegram"], "failed": ["push", "telegram"], "quiet": []},
            "quiet_hours": {"from": "22:00", "to": "7:30", "tz": "America/Sao_Paulo", "hold": ["done", "budget"]},
            "window_min": 5,
            "max_per_window": 20
        }))
        .is_ok()
    );
    for (bad, why) in [
        (json!({"channels": {"needs_you": []}}), "needs_you"),
        (json!({"channels": {"failed": []}}), "failed"),
        (json!({"channels": {"done": ["sms"]}}), "unknown channel"),
        (json!({"channels": {"loud": ["push"]}}), "unknown category"),
        (
            json!({"quiet_hours": {"from": "25:00", "to": "07:00"}}),
            "hour",
        ),
        (
            json!({"quiet_hours": {"from": "22:00", "to": "07:60"}}),
            "minute",
        ),
        (
            json!({"quiet_hours": {"from": "22-00", "to": "07:00"}}),
            "shape",
        ),
        (
            json!({"quiet_hours": {"from": "22:00", "to": "22:00"}}),
            "empty",
        ),
        (
            json!({"quiet_hours": {"from": "22:00", "to": "07:00", "tz": "Mars/Base"}}),
            "tz",
        ),
        (
            json!({"quiet_hours": {"from": "22:00", "to": "07:00", "hold": ["needs_you"]}}),
            "hold",
        ),
        (json!({"window_min": 0}), "window"),
        (json!({"window_min": 61}), "window"),
        (json!({"max_per_window": 0}), "rate"),
        (json!({"quiet_hours": {"from": "22:00"}}), "to"),
        (json!({"colour": "red"}), "unknown field"),
    ] {
        assert!(section(bad.clone()).is_err(), "{why}: {bad}");
    }
}

// ── what Telegram reads ──────────────────────────────────────────────────────

fn outcome(category: Category, result: &str, error: Option<&str>) -> Report {
    let mut r = report(category, "c1", "k");
    r.body = Body::Outcome {
        result: Some(result.into()),
        error: error.map(String::from),
        ended: None,
        read_only: None,
    };
    r
}

// The crew owner reads `done` / `failed` in the language of the machine running hostd; the words the engine wrote
// (the result, the error) reach the chat exactly as they came, in whatever language they are.
#[test]
fn done_and_failed_speak_the_server_language_and_the_engines_text_is_untouched() {
    let result = "Tudo verde: 12 tests ✅ <b>ok</b> {name}";
    let error = "exit status 1: {error} não compilou";
    for (lang, category, want) in [
        ("en", Category::Done, format!("Ana: done\n\n{result}")),
        ("en", Category::Failed, format!("Ana: failed: {error}")),
        (
            "pt-BR",
            Category::Done,
            format!("Ana: tarefa concluída\n\n{result}"),
        ),
        (
            "pt-BR",
            Category::Failed,
            format!("Ana: tarefa com falha: {error}"),
        ),
    ] {
        let r = outcome(category, result, Some(error));
        assert_eq!(text::single(lang, &r).unwrap(), want, "{lang} {category:?}");
    }
    // No error text at all: the missing reason is said in the same language.
    for (lang, want) in [
        ("en", "Ana: failed: unknown"),
        ("pt-BR", "Ana: tarefa com falha: desconhecido"),
    ] {
        let r = outcome(Category::Failed, "", None);
        assert_eq!(text::single(lang, &r).unwrap(), want, "{lang}");
    }
}

// A call nobody answered is told in the server language; the tool id and the crewmate's name go in as they are.
#[test]
fn an_unanswered_call_is_told_in_the_server_language() {
    let r = Report::unanswered("c1", "Ana", "t1", "Bash");
    assert_eq!(
        text::single("en", &r).unwrap(),
        "Ana waited for approval to run Bash, but nobody answered. The call was denied."
    );
    assert_eq!(
        text::single("pt-BR", &r).unwrap(),
        "Ana aguardou aprovação para executar Bash, mas ninguém respondeu. A chamada foi negada."
    );
}

// "failed 10 times in the last minute", in each language, with the window's length in the plural it needs.
#[test]
fn a_burst_message_says_the_count_and_the_window_in_the_server_language() {
    let failed = |count| {
        Out::of(
            outcome(Category::Failed, "", Some("boom")),
            count,
            Span::Window,
            vec![],
        )
    };
    assert_eq!(
        text::counted("en", &failed(10), 1),
        "Ana: failed 10 times in the last minute"
    );
    assert_eq!(
        text::counted("en", &failed(10), 5),
        "Ana: failed 10 times in the last 5 minutes"
    );
    assert_eq!(
        text::counted("pt-BR", &failed(10), 1),
        "Ana: falhou 10 vezes no último minuto"
    );
    assert_eq!(
        text::counted("pt-BR", &failed(10), 5),
        "Ana: falhou 10 vezes nos últimos 5 minutos"
    );
    let done = Out::of(outcome(Category::Done, "ok", None), 4, Span::Window, vec![]);
    assert_eq!(
        text::counted("en", &done, 1),
        "Ana: 4 tasks done in the last minute"
    );
    // Anything else says what the latest report said, and how many more it stands for.
    let ask = Out::of(
        Report::unanswered("c1", "Ana", "t1", "Bash"),
        3,
        Span::Held,
        vec![],
    );
    let held = text::counted("en", &ask, 1);
    assert!(
        held.starts_with("Ana waited for approval to run Bash"),
        "{held}"
    );
    assert!(
        held.ends_with("+2 more of the same were held for the quiet hours."),
        "{held}"
    );
}

#[test]
fn a_burst_of_failures_names_the_most_common_cause_in_both_languages() {
    use crate::crew::ended::Cause;
    let covered = [
        Cause::WallTime,
        Cause::Budget,
        Cause::Unknown,
        Cause::Unknown,
        Cause::Budget,
    ]
    .into_iter()
    .map(|c| (String::new(), Some(c)))
    .collect();
    let burst = Out::of(
        outcome(Category::Failed, "", Some("boom")),
        5,
        Span::Window,
        covered,
    );
    assert_eq!(
        text::counted("en", &burst, 1),
        "Ana: failed 5 times in the last minute Most common cause: The budget stopped it."
    );
    assert_eq!(
        text::counted("pt-BR", &burst, 1),
        "Ana: falhou 5 vezes no último minuto Causa mais comum: O orçamento interrompeu a tarefa."
    );
}

// Each card that waits for a person has a message of its own, with what the agent asked untouched.
#[test]
fn a_parked_card_tells_what_the_task_waits_for() {
    let task = Task::new("test", "x");
    let parked = |action: TaskAction| {
        let r = Report::parked("c1", "Ana", &task, &action);
        assert_eq!(r.category, Category::NeedsYou);
        assert!(r.decision_required);
        text::single("en", &r)
    };
    let choose = parked(TaskAction::Choose {
        question: "Which target?".into(),
        options: vec!["staging".into(), "production".into()],
    })
    .unwrap();
    assert_eq!(
        choose,
        "Ana needs a choice: Which target?\n\n- staging\n- production\n\nAnswer in the Atlas app."
    );
    assert!(
        parked(TaskAction::Dropped {
            trigger_id: "nightly".into(),
            cap: 20,
            dropped: 1,
        })
        .unwrap()
        .contains("automatic starts of nightly are dropped")
    );
    for action in [
        TaskAction::Input {
            label: "L".into(),
            reason: "R".into(),
            placeholder: None,
        },
        TaskAction::ProvideSecret {
            name: "K".into(),
            label: "L".into(),
            reason: "R".into(),
        },
        TaskAction::ConnectGithub { reason: "R".into() },
        TaskAction::SignInEngine {
            engine: "omp".into(),
        },
    ] {
        let t = parked(action.clone()).unwrap_or_else(|| panic!("{action:?} has a message"));
        assert!(t.starts_with("Ana needs"), "{t}");
    }
    // The two cards with buttons are sent by the bridge, with the agent's images first.
    assert!(
        parked(TaskAction::Refused {
            reasons: vec!["r".into()]
        })
        .is_none()
    );
    assert!(parked(TaskAction::ProveUi { reason: "r".into() }).is_none());
}

// Another card on one task is news; the same card is not.
#[test]
fn a_card_key_names_the_task_and_what_it_asks() {
    let task = Task::new("test", "x");
    let card = |q: &str| {
        Report::parked(
            "c1",
            "Ana",
            &task,
            &TaskAction::Choose {
                question: q.into(),
                options: vec![],
            },
        )
        .key
    };
    assert_eq!(card("A?"), card("A?"));
    assert_ne!(card("A?"), card("B?"));
    let other = Task::new("test", "x");
    let on_other = Report::parked(
        "c1",
        "Ana",
        &other,
        &TaskAction::Choose {
            question: "A?".into(),
            options: vec![],
        },
    );
    assert_ne!(on_other.key, card("A?"), "a task of its own");
}

// Each cause of a failed automation run is one sentence after the error, in each language, then where it stopped (#1229).
#[test]
fn a_failed_automation_run_says_why_and_where_in_the_server_language() {
    use crate::crew::ended::{Cause, Ended};
    let cases: [(Cause, Option<&str>, &str, &str); 11] = [
        (
            Cause::EngineLimit,
            None,
            "The engine reached a usage limit.",
            "O engine atingiu um limite de uso.",
        ),
        (
            Cause::Budget,
            None,
            "The budget stopped it.",
            "O orçamento interrompeu a tarefa.",
        ),
        (
            Cause::WallTime,
            Some("30"),
            "It hit the 30 minute limit.",
            "Atingiu o limite de 30 minutos.",
        ),
        (
            Cause::ApprovalExpired,
            Some("Bash"),
            "An approval for Bash expired.",
            "Uma aprovação para Bash expirou.",
        ),
        (
            Cause::ApprovalDenied,
            None,
            "A request was denied.",
            "Um pedido foi negado.",
        ),
        (
            Cause::PolicyRefused,
            Some("No pushes"),
            "The policy rule \"No pushes\" refused a call.",
            "A regra de política \"No pushes\" recusou uma chamada.",
        ),
        (
            Cause::OomOrCgroup,
            None,
            "It ran out of memory.",
            "Faltou memória.",
        ),
        (
            Cause::EngineError,
            None,
            "The engine reported an error.",
            "O engine informou um erro.",
        ),
        (Cause::Paused, None, "It was paused.", "Foi pausada."),
        (
            Cause::ServerRestart,
            None,
            "The server restarted too many times.",
            "O servidor reiniciou vezes demais.",
        ),
        (Cause::Unknown, None, "", ""),
    ];
    for (class, detail, en, pt) in cases {
        let mut task = crate::crew::store::Task::new("test", "go");
        task.state = crate::crew::store::TaskState::Failed;
        task.error = Some("boom".into());
        task.trigger_id = Some("iv".into());
        let mut ended = Ended::new(class, detail.map(str::to_string));
        ended.stopped_at = Some("Update the changelog".into());
        (ended.item, ended.of) = (Some(3), Some(5));
        task.ended_because = Some(ended);
        let r = Report::outcome("c1", "Ana", &task).unwrap();
        for (lang, head, cause, at) in [
            (
                "en",
                "Ana: failed: boom",
                en,
                "Stopped at: Update the changelog (3 of 5)",
            ),
            (
                "pt-BR",
                "Ana: tarefa com falha: boom",
                pt,
                "Parou em: Update the changelog (3 de 5)",
            ),
        ] {
            let want: Vec<&str> = [head, cause, at]
                .into_iter()
                .filter(|l| !l.is_empty())
                .collect();
            assert_eq!(
                text::single(lang, &r).unwrap(),
                want.join("\n"),
                "{class:?} {lang}"
            );
        }
        // A task somebody typed keeps today's message: they are looking at the card.
        task.trigger_id = None;
        let r = Report::outcome("c1", "Ana", &task).unwrap();
        assert_eq!(text::single("en", &r).unwrap(), "Ana: failed: boom");
    }
}
