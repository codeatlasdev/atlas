//! The parsers against each engine's recorded answer, and what a reading becomes over time.

use super::read::{Reason, parse};
use super::{Key, Plans, STALE_AFTER};

const CLAUDE: &str = include_str!("testdata/claude-2.1.340.jsonl");
const CLAUDE_OUT: &str = include_str!("testdata/claude-2.1.340-signed-out.jsonl");
const CODEX: &str = include_str!("testdata/codex-0.179.0.jsonl");
const CODEX_OUT: &str = include_str!("testdata/codex-0.179.0-signed-out.jsonl");
const OMP: &str = include_str!("testdata/omp-19.8.10.json");

fn summary(engine: &str, out: &str) -> Vec<(String, u32, Option<u64>)> {
    parse(engine, out)
        .unwrap()
        .into_iter()
        .map(|w| (w.name, w.used_pct, w.resets_at))
        .collect()
}

#[test]
fn claude_says_its_five_hour_and_weekly_windows() {
    assert_eq!(
        summary("claude", CLAUDE),
        [
            ("5h".to_string(), 56, Some(1_797_998_400)),
            ("week".to_string(), 85, Some(1_798_333_200)),
        ]
    );
}

#[test]
fn codex_names_a_window_by_its_length() {
    assert_eq!(
        summary("codex", CODEX),
        [("month".to_string(), 0, Some(1_800_583_469))]
    );
}

#[test]
fn omp_says_the_shared_windows_of_each_provider_and_no_model_tier() {
    let w = parse("omp", OMP).unwrap();
    assert_eq!(
        w.iter()
            .map(|w| (w.provider.as_deref().unwrap(), w.name.as_str(), w.used_pct))
            .collect::<Vec<_>>(),
        [("anthropic", "5h", 56), ("anthropic", "week", 85)]
    );
    assert_eq!(w[0].resets_at, Some(1_797_998_400));
}

// Both are what omp 19.8.10 printed on a machine that runs on an API key through a proxy, with one old OAuth login that
// expired: the sign-in check says signed in, so the plan reading must not say signed out.
#[test]
fn omp_on_an_api_key_is_signed_in_and_has_no_plan_to_report() {
    assert!(crate::crew::engine_login::signed_in_output(
        "omp",
        include_str!("testdata/omp-19.8.10-api-key-models.json")
    ));
    let miss = parse(
        "omp",
        include_str!("testdata/omp-19.8.10-api-key-usage.json"),
    )
    .unwrap_err();
    assert_eq!(miss.reason, Reason::NoPlan, "{}", miss.why);
}

#[test]
fn an_engine_without_a_number_says_why() {
    fn why(engine: &str, out: &str) -> Reason {
        parse(engine, out).unwrap_err().reason
    }
    assert_eq!(why("claude", CLAUDE_OUT), Reason::NoPlan);
    assert_eq!(why("codex", CODEX_OUT), Reason::SignedOut);
    assert_eq!(why("opencode", ""), Reason::Unsupported);
    assert_eq!(why("claude", ""), Reason::Failed);
    assert_eq!(
        why(
            "claude",
            &CLAUDE.replace("\"utilization\":56", "\"utilization\":\"half\"")
        ),
        Reason::Unreadable
    );
    assert_eq!(
        why("codex", &CODEX.replace("usedPercent", "used")),
        Reason::Unreadable
    );
    assert_eq!(why("omp", "{\"other\":1}"), Reason::Unreadable);
}

fn key() -> Key {
    Key {
        engine: "claude".into(),
        account: "default".into(),
        crewmate: None,
    }
}

fn row(plans: &Plans, now: u64) -> serde_json::Value {
    plans.row(&key(), "", &[], now)
}

#[test]
fn a_reading_ages_into_stale_and_a_failed_read_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let plans = Plans::new(dir.path());
    let now = 1_797_990_000;
    assert_eq!(row(&plans, now)["state"], "not_available");

    plans.record(&key(), now, parse("claude", CLAUDE));
    assert_eq!(row(&plans, now)["state"], "ok");
    let old = row(&plans, now + STALE_AFTER + 1);
    assert_eq!(
        (old["state"].as_str(), old["read_at"].as_u64()),
        (Some("stale"), Some(now))
    );

    // The engine does not answer: the last good value stands, stale, with the reason.
    plans.record(&key(), now + 60, parse("claude", ""));
    let kept = row(&plans, now + 60);
    assert_eq!(kept["state"], "stale");
    assert_eq!(kept["reason"], "failed");
    assert_eq!(kept["windows"][1]["used_pct"], 85);
    assert_eq!(kept["read_at"], now);

    // The source disappears (signed out): no number is left behind.
    plans.record(&key(), now + 120, parse("claude", CLAUDE_OUT));
    let gone = row(&plans, now + 120);
    assert_eq!(gone["state"], "not_available");
    assert_eq!(gone["reason"], "no_plan");
    assert_eq!(gone["windows"], serde_json::json!([]));
}

#[test]
fn a_change_is_pushed_when_it_moves_a_few_percent() {
    let dir = tempfile::tempdir().unwrap();
    let plans = Plans::new(dir.path());
    let at = |pct: u32| {
        parse(
            "claude",
            &CLAUDE.replace("\"utilization\":56", &format!("\"utilization\":{pct}")),
        )
    };
    assert!(plans.record(&key(), 100, at(56)));
    assert!(!plans.record(&key(), 160, at(57)));
    assert!(!plans.record(&key(), 220, at(58)));
    // Against what was pushed last (56), not against the previous read.
    assert!(plans.record(&key(), 280, at(59)));
}

#[test]
fn what_was_read_survives_a_restart_and_a_key_is_read_once_a_minute() {
    let dir = tempfile::tempdir().unwrap();
    let plans = Plans::new(dir.path());
    assert!(plans.claim(&key(), 1_000, 60));
    assert!(!plans.claim(&key(), 1_059, 60));
    assert!(plans.claim(&key(), 1_060, 60));
    plans.record(&key(), 1_060, parse("claude", CLAUDE));
    assert_eq!(
        row(&Plans::new(dir.path()), 1_061)["windows"][0]["used_pct"],
        56
    );
}

#[test]
fn a_report_of_ninety_percent_is_made_once_per_window() {
    let dir = tempfile::tempdir().unwrap();
    let plans = Plans::new(dir.path());
    let high = parse(
        "claude",
        &CLAUDE.replace("\"utilization\":85", "\"utilization\":92"),
    )
    .unwrap();
    let now = 1_797_990_000;
    let first = plans.crossed(&key(), &high, now);
    assert_eq!(
        first.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(),
        ["week"]
    );
    assert!(plans.crossed(&key(), &high, now + 300).is_empty());
    // The next window (a later reset) is news again.
    let mut next = high.clone();
    next[1].resets_at = next[1].resets_at.map(|r| r + 7 * 86_400);
    assert_eq!(plans.crossed(&key(), &next, now + 8 * 86_400).len(), 1);
}
