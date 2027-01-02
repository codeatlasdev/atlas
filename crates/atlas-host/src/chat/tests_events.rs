//! What each engine says of background commands, helpers, waits, compaction and failed calls, read from what the real
//! ones printed (`testdata/events/`, recorded by `tests_real::record`: claude 2.1.358, codex 0.179.0, omp 19.9.1,
//! `opencode` 2.0.16, against the fake model API).

use std::path::PathBuf;

use serde_json::{Value, json};

use super::adapter;
use super::driver::{Out, Outs};

/// The events a driver of `agent` makes of a recording; `end`: its process then ends well.
fn told(agent: &str, recorded: &str, end: bool) -> Vec<Value> {
    let adapter = adapter::ALL.iter().find(|a| a.agent() == agent).unwrap();
    let mut driver = adapter.driver(PathBuf::from("/tmp/rec/work"), None);
    let mut out = Outs::new();
    for line in recorded.lines() {
        driver.line(&serde_json::from_str(line).unwrap(), &mut out);
    }
    if end {
        driver.eof(true, &mut out);
    }
    out.into_iter()
        .filter_map(|o| match o {
            Out::Event(e) | Out::Detail(e, _) => Some(serde_json::to_value(e).unwrap()),
            _ => None,
        })
        .collect()
}

macro_rules! recorded {
    ($name:literal) => {
        include_str!(concat!("testdata/events/", $name, ".jsonl"))
    };
}

fn children<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["type"] == "child" && e["kind"] == kind)
        .collect()
}

fn notices<'a>(events: &'a [Value], code: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["type"] == "notice" && e["code"] == code)
        .collect()
}

fn states<'a>(of: &[&'a Value]) -> Vec<&'a str> {
    of.iter().map(|c| c["state"].as_str().unwrap()).collect()
}

// claude renamed the row to "Background command … completed (exit code 0)" and left the call beside it.
#[test]
fn claude_keeps_a_background_commands_name_and_stands_it_for_its_call() {
    let events = told("claude", recorded!("claude-jobs"), false);
    let jobs = children(&events, "background");
    assert_eq!(states(&jobs), ["running", "done"]);
    assert!(jobs.iter().all(|j| j["name"] == "slow work"), "{jobs:#?}");
    assert_eq!(jobs[0]["parent"], "toolu_0");
}

// A helper claude started in the background was "done" the moment it started, and stood twice.
#[test]
fn claude_says_a_background_helper_works_until_it_ends() {
    let events = told("claude", recorded!("claude-helper"), false);
    assert_eq!(children(&events, "background"), Vec::<&Value>::new());
    let helper = children(&events, "subagent");
    assert_eq!(states(&helper), ["running", "done"], "{helper:#?}");
    assert_eq!(helper[1]["result"], "done");
    let compaction = notices(&events, "compaction");
    assert_eq!(compaction[0]["params"]["state"], "start", "{compaction:#?}");
    assert!(compaction[1]["params"]["state"].is_null());
}

#[test]
fn claude_says_it_waits_out_an_overloaded_provider() {
    let events = told("claude", recorded!("claude-retry"), false);
    let retry = events.iter().find(|e| e["type"] == "retrying").unwrap();
    assert_eq!(
        (retry["attempt"].as_u64(), retry["max"].as_u64()),
        (Some(1), Some(10))
    );
}

// "Retrying (0 of 0)".
#[test]
fn codex_says_which_attempt_it_is_on() {
    let events = told("codex", recorded!("codex-retry"), false);
    let retry = events.iter().find(|e| e["type"] == "retrying").unwrap();
    assert_eq!(
        (retry["attempt"].as_u64(), retry["max"].as_u64()),
        (Some(1), Some(5)),
        "{retry}"
    );
}

// A command codex left running when its turn ended was cut short on screen, and its end was dropped.
#[test]
fn codex_lists_a_command_left_running_until_it_ends() {
    let events = told("codex", recorded!("codex-left"), false);
    let jobs = children(&events, "background");
    assert_eq!(states(&jobs), ["running", "done"], "{events:#?}");
    assert_eq!(jobs[0]["parent"], "call_0");
    assert_eq!(jobs[0]["name"], "/bin/zsh -lc 'sleep 8; echo finished'");
}

#[test]
fn codex_follows_a_helper_and_says_when_it_compacts() {
    let events = told("codex", recorded!("codex-jobs"), false);
    assert_eq!(states(&children(&events, "subagent")), ["running", "done"]);
    assert_eq!(children(&events, "background"), Vec::<&Value>::new());
    let compaction = told("codex", recorded!("codex-compact"), false);
    assert_eq!(compaction[0]["params"]["state"], "start", "{compaction:#?}");
    assert!(
        compaction[1]["params"]["state"].is_null(),
        "{compaction:#?}"
    );
}

// opencode's helper was a bare call, and a command it left running read as finished.
#[test]
fn opencode_shows_its_helper_and_the_command_it_left_running() {
    let events = told("opencode", recorded!("opencode-jobs"), true);
    let helper = children(&events, "subagent");
    assert_eq!(states(&helper), ["done"], "{events:#?}");
    assert_eq!(helper[0]["title"], "Say hello");
    assert_eq!(helper[0]["brief"], "HELPER: say hello");
    assert_eq!(helper[0]["result"], "done");
    let jobs = children(&events, "background");
    // Its server ends with the turn: how the command ended is never said.
    assert_eq!(states(&jobs), ["running", "unknown"]);
    assert_eq!(jobs[0]["name"], "sleep 5; echo finished");
}

#[test]
fn omp_follows_its_jobs_and_says_what_its_helper_told_it() {
    for (recording, job) in [
        (recorded!("omp-jobs"), "sleep 66; echo finished"),
        (recorded!("omp-delivered"), "sleep 64; echo finished"),
    ] {
        let events = told("omp", recording, false);
        let jobs = children(&events, "background");
        assert_eq!(states(&jobs), ["running", "done"], "{events:#?}");
        assert_eq!(jobs[0]["name"], job);
    }
    // `cmd &`: omp lists it and never says how it ended.
    let events = told("omp", recorded!("omp-ampersand"), false);
    let jobs = children(&events, "background");
    assert_eq!(states(&jobs), ["running", "unknown"], "{events:#?}");
    assert_eq!(jobs[0]["name"], "sleep 5");
    let events = told("omp", recorded!("omp-helper"), false);
    let heard = notices(&events, "heard");
    assert_eq!(heard.len(), 1, "{events:#?}");
    assert_eq!(
        heard[0]["params"],
        json!({"from": "Helper", "message": "hello from the helper"})
    );
}
