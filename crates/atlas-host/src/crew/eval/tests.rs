//! The suite as a test: every scenario runs, none fails, no bullet falls below the baseline.

use std::collections::BTreeMap;

use super::{BASELINE, Suite, run};

fn baseline() -> BTreeMap<String, String> {
    serde_json::from_str(BASELINE).expect("baseline.json is a map of bullet to result")
}

fn path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/crew/eval/baseline.json")
}

#[tokio::test(flavor = "multi_thread")]
async fn all_scenarios_run_and_none_regresses_below_the_baseline() {
    let suite = run(None).await.unwrap();
    println!("{}", suite.table());
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&suite.results()).unwrap() + "\n";
        std::fs::write(path(), text).unwrap();
        return;
    }
    let (bad, better) = suite.against(&baseline());
    assert!(bad.is_empty(), "scenarios regressed:\n{}", bad.join("\n"));
    assert!(
        better.is_empty(),
        "update baseline.json in this change (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::eval):\n{}",
        better.join("\n")
    );
    assert_eq!(suite.total, 53, "the RFC lists 6+7+6+7+5+5+5+12 bullets");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_report_names_the_item_every_pending_bullet_waits_for() {
    let suite = run(Some('A')).await.unwrap();
    assert_eq!(suite.scenarios.len(), 1);
    assert_eq!((suite.pass, suite.total), (2, 6));
    let result = |id: &str| {
        suite.scenarios[0]
            .bullets
            .iter()
            .find(|b| b.id == id)
            .unwrap()
            .result
            .clone()
    };
    assert_eq!(result("A1"), "pending(R6)");
    assert_eq!(result("A5"), "pass");
    assert!(suite.table().contains("A1 (R6)"), "{}", suite.table());
    // Organizational memory has nothing pending any more: G5 was the last (#1085).
    let g = run(Some('G')).await.unwrap();
    assert_eq!((g.pass, g.total), (5, 5));
}

// A scenario whose check does not hold scores less and the suite refuses it: the baseline cannot hide a failure.
#[test]
fn a_failing_bullet_is_a_regression_and_a_lost_pass_is_too() {
    let mut suite: Suite = fake();
    suite.scenarios[0].bullets[0].result = "fail".into();
    suite.scenarios[0].bullets[1].result = "pending(R1)".into();
    let base: BTreeMap<String, String> = [
        ("X1".to_string(), "pass".to_string()),
        ("X2".to_string(), "pass".to_string()),
    ]
    .into();
    let (bad, better) = suite.against(&base);
    assert_eq!(bad.len(), 2, "{bad:?}");
    assert!(better.is_empty());
}

fn fake() -> Suite {
    use super::{BulletResult, ScenarioResult};
    let b = |id| BulletResult {
        id,
        text: "t",
        result: "pass".into(),
        detail: None,
    };
    Suite {
        suite: 1,
        pass: 2,
        total: 2,
        scenarios: vec![ScenarioResult {
            id: "X".into(),
            title: "x",
            pass: 2,
            total: 2,
            bullets: vec![b("X1"), b("X2")],
        }],
    }
}
