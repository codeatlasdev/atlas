//! The pure parts of `crew::budget`: what a file may say, which limit wins, where a day ends and what a raise gives.
//! The behavior through a real hostd (parking, waking, the clock, notices) is in `crew/tests/budget.rs`.

use std::collections::HashSet;

use super::ledger::DayState;
use super::*;
use crate::crew::store::budget_day::DayFile;

fn limits(tokens: Option<u64>, usd: Option<f64>, wall: Option<u32>, tasks: Option<u32>) -> Limits {
    Limits {
        tokens_per_day: tokens,
        usd_per_day: usd,
        wall_minutes_per_task: wall,
        tasks_per_day: tasks,
        tz: None,
    }
}

#[test]
fn a_file_with_a_limit_that_would_stop_everything_or_make_no_sense_is_refused() {
    for (bad, why) in [
        (limits(Some(0), None, None, None), "tokens_per_day"),
        (limits(None, Some(0.0), None, None), "usd_per_day"),
        (limits(None, Some(-1.0), None, None), "usd_per_day"),
        (limits(None, Some(f64::NAN), None, None), "usd_per_day"),
        (limits(None, Some(f64::INFINITY), None, None), "usd_per_day"),
        (limits(None, None, Some(0), None), "wall_minutes_per_task"),
        (
            limits(None, None, Some(24 * 60 + 1), None),
            "wall_minutes_per_task",
        ),
        (limits(None, None, None, Some(0)), "tasks_per_day"),
    ] {
        let e = bad.check().unwrap_err();
        assert!(e.contains(why), "{bad:?}: {e}");
    }
    let tz = Limits {
        tz: Some("Mars/Olympus".into()),
        ..Default::default()
    };
    assert!(tz.check().unwrap_err().contains("unknown timezone"));
    // The edges that are fine.
    limits(Some(1), Some(0.01), Some(1), Some(1))
        .check()
        .unwrap();
    limits(None, None, Some(24 * 60), None).check().unwrap();
    Limits::default().check().unwrap();
}

#[test]
fn a_field_that_is_not_a_limit_makes_the_section_invalid() {
    // A typo must not leave a crewmate unlimited: `deny_unknown_fields`.
    assert!(serde_json::from_value::<Limits>(serde_json::json!({"token_per_day": 10})).is_err());
    let ok: Limits =
        serde_json::from_value(serde_json::json!({"usd_per_day": 5, "tasks_per_day": 3})).unwrap();
    assert_eq!((ok.usd_per_day, ok.tasks_per_day), (Some(5.0), Some(3)));
}

// The crew's limits bind everyone: a crewmate's own file can only be stricter, field by field.
#[test]
fn the_narrower_of_the_crews_limit_and_the_crewmates_wins_for_each_field() {
    let crew = Limits {
        tz: Some("America/Sao_Paulo".into()),
        ..limits(Some(1000), None, Some(60), Some(5))
    };
    let own = limits(Some(400), Some(2.5), Some(90), Some(9));
    let got = crew.tightest(&own);
    assert_eq!(got.tokens_per_day, Some(400), "tighter than the crew's");
    assert_eq!(
        got.usd_per_day,
        Some(2.5),
        "the crew has none: the crewmate's"
    );
    assert_eq!(
        got.wall_minutes_per_task,
        Some(60),
        "the crewmate cannot loosen the crew's"
    );
    assert_eq!(
        got.tasks_per_day,
        Some(5),
        "the crewmate cannot loosen the crew's"
    );
    assert_eq!(
        got.tz.as_deref(),
        Some("America/Sao_Paulo"),
        "the day is the crew's"
    );
    // And the other way round: a crewmate's own `tz` never moves the crew's day.
    let own_tz = Limits {
        tz: Some("Asia/Tokyo".into()),
        ..Default::default()
    };
    assert_eq!(
        crew.tightest(&own_tz).tz.as_deref(),
        Some("America/Sao_Paulo")
    );
    assert_eq!(
        Limits::default().tightest(&Limits::default()),
        Limits::default()
    );
}

// 2026-03-02T00:00:00Z.
const MIDNIGHT_UTC: u64 = 1_772_409_600;

#[test]
fn a_day_ends_at_midnight_of_the_zone_the_crew_chose() {
    let utc = Day::of(MIDNIGHT_UTC + 3600, None);
    assert_eq!(
        (utc.key.as_str(), utc.start, utc.end),
        ("2026-03-02", MIDNIGHT_UTC, MIDNIGHT_UTC + 86_400)
    );
    // The last second before midnight is still the day before; midnight itself is the next day.
    assert_eq!(Day::of(MIDNIGHT_UTC - 1, None).key, "2026-03-01");
    assert_eq!(Day::of(MIDNIGHT_UTC, None).key, "2026-03-02");
    // São Paulo is UTC-3 all year: its March 2 starts at 03:00Z, so 02:30Z is still March 1 there.
    let sp = |ts| Day::of(ts, Some("America/Sao_Paulo"));
    assert_eq!(sp(MIDNIGHT_UTC + 2 * 3600 + 1800).key, "2026-03-01");
    assert_eq!(sp(MIDNIGHT_UTC + 3 * 3600).key, "2026-03-02");
    assert_eq!(sp(MIDNIGHT_UTC + 3 * 3600).start, MIDNIGHT_UTC + 3 * 3600);
    // A zone that is not known is UTC, never a panic (a file edited by hand).
    assert_eq!(
        Day::of(MIDNIGHT_UTC + 5, Some("Nowhere/Land")).key,
        "2026-03-02"
    );
}

#[test]
fn a_day_of_a_zone_that_changes_its_clock_is_23_or_25_hours_long() {
    // New York: clocks go forward on 2026-03-08 and back on 2026-11-01.
    let ny = |ts| Day::of(ts, Some("America/New_York"));
    let spring = ny(1_772_960_400); // 2026-03-08T09:00Z, 05:00 in New York, after the change
    assert_eq!(spring.key, "2026-03-08");
    assert_eq!(spring.end - spring.start, 23 * 3600);
    let fall = ny(1_793_545_200); // 2026-11-01T15:00Z
    assert_eq!(fall.key, "2026-11-01");
    assert_eq!(fall.end - fall.start, 25 * 3600);
    // Neighbouring days meet with no second lost or counted twice.
    assert_eq!(ny(spring.end).start, spring.end);
    assert_eq!(ny(spring.start - 1).end, spring.start);
}

fn day_state(tokens: u64, usd: f64, started: &[&str]) -> DayState {
    DayState {
        day: Day::of(MIDNIGHT_UTC, None),
        tokens,
        usd,
        started: started
            .iter()
            .map(|s| s.to_string())
            .collect::<HashSet<_>>(),
        file: DayFile {
            day: "2026-03-02".into(),
            ..Default::default()
        },
    }
}

#[test]
fn a_limit_is_used_up_when_what_is_used_reaches_it_not_one_unit_later() {
    let l = limits(Some(100), Some(1.0), None, Some(2));
    assert!(day_state(99, 0.99, &["a"]).all_stops(&l).is_empty());
    let at = day_state(100, 1.0, &["a", "b"]).all_stops(&l);
    let names: Vec<_> = at.iter().map(|s| s.limit.name()).collect();
    assert_eq!(names, ["tokens_per_day", "usd_per_day", "tasks_per_day"]);
    assert_eq!((at[2].used, at[2].max), (2.0, 2.0));
}

// A task that resumes (a restart, an answered card) already counted: it is not "one more".
#[test]
fn a_task_that_already_started_today_is_not_counted_again() {
    let l = limits(None, None, None, Some(1));
    let d = day_state(0, 0.0, &["running"]);
    assert!(d.first_stop(&l, Some("running")).is_none());
    assert_eq!(
        d.first_stop(&l, Some("new")).unwrap().limit,
        Limit::TasksPerDay
    );
    assert_eq!(
        d.first_stop(&l, None).unwrap().limit,
        Limit::TasksPerDay,
        "a start the gate has no task for"
    );
}

// "Raise for today" gives one more allowance on top of what is used now: a turn that overshot a small limit by more
// than one allowance must still leave room, or the owner would answer the same card again and again.
#[test]
fn a_raise_allows_what_is_used_plus_one_more_allowance_of_each_limit_that_is_used_up() {
    let l = limits(Some(50), Some(0.05), None, Some(1));
    let mut d = day_state(106, 0.09, &["t1"]);
    let raised = d.raise(&l);
    // Dollars are floats: compared to the cent.
    let cents = |f: f64| (f * 1000.0).round() / 1000.0;
    let got: Vec<_> = raised
        .iter()
        .map(|r| (r.limit.name(), cents(r.from), cents(r.to)))
        .collect();
    assert_eq!(
        got,
        [
            ("tokens_per_day", 50.0, 156.0),
            ("usd_per_day", 0.05, 0.14),
            ("tasks_per_day", 1.0, 2.0),
        ]
    );
    assert!(d.all_stops(&l).is_empty(), "room to work after the raise");
    // The next one is a second raise of what is used up then, not a doubling of the first.
    d.tokens = 156;
    d.started.insert("t2".into());
    let again = d.raise(&l);
    let got: Vec<_> = again
        .iter()
        .map(|r| (r.limit.name(), r.from, r.to))
        .collect();
    assert_eq!(
        got,
        [
            ("tokens_per_day", 156.0, 206.0),
            ("tasks_per_day", 2.0, 3.0)
        ]
    );
}

#[test]
fn a_raise_touches_only_the_limits_that_are_used_up() {
    let l = limits(Some(1000), None, None, Some(1));
    let mut d = day_state(10, 0.0, &["t1"]);
    let raised = d.raise(&l);
    assert_eq!(raised.len(), 1);
    assert_eq!(raised[0].limit, Limit::TasksPerDay);
    assert_eq!(
        d.file.extra.tokens, 0,
        "tokens were not used up: no allowance added"
    );
    // Nothing used up, nothing raised.
    assert!(day_state(0, 0.0, &[]).raise(&l).is_empty());
}

#[test]
fn the_reason_is_a_sentence_in_the_limits_own_unit() {
    let stop = |limit, used, max| Stop {
        limit,
        used,
        max,
        day: "2026-03-02".into(),
    };
    assert!(
        stop(Limit::TokensPerDay, 106.0, 50.0)
            .reason()
            .contains("106 of 50 tokens")
    );
    assert!(
        stop(Limit::UsdPerDay, 0.0922742, 0.05)
            .reason()
            .contains("$0.09 of $0.05")
    );
    assert!(
        stop(Limit::TasksPerDay, 1.0, 1.0)
            .reason()
            .contains("1 of 1 tasks")
    );
}
