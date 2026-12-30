//! Real git, checks that are `sh` lines.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use atlas_core::heavy::{Dir, Gates};

use super::*;

const CHECKS: &str = "affected:
  checks:
    - { id: lint, run: 'test ! -f broken || { echo lint: broken is here; exit 1; }', match: ['**'] }
";
const HEAVY: &str = "    - { id: full, run: 'touch ran-heavy', match: ['src/**'], heavy: true }\n";

struct Fx {
    tmp: tempfile::TempDir,
    root: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@codeatlas.com.br")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@codeatlas.com.br")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Fx {
    fn new(config: &str) -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("atlas.yaml"), config).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "base"]);
        Fx { tmp, root }
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.root.join(file), text).unwrap();
    }

    fn stop_within(&self, continued: bool, transcript: Option<&Path>, budget: Duration) -> Answer {
        stop(Turn {
            cwd: &self.root,
            session: "s1",
            continued,
            transcript,
            until: Instant::now() + budget,
            queue: Queue {
                dir: Dir::new(self.tmp.path().join("queue")),
                gates: Gates::from_env(),
                slots: 1,
            },
        })
    }

    fn stop(&self) -> Answer {
        self.stop_within(false, None, Duration::from_secs(20))
    }

    /// The turn after being sent back: the transcript holds what was said.
    fn again(&self, said: &str) -> Answer {
        let transcript = self.tmp.path().join("transcript.jsonl");
        let line = serde_json::json!({"type": "user", "message": {"content": said}});
        std::fs::write(&transcript, format!("{line}\n")).unwrap();
        self.stop_within(true, Some(&transcript), Duration::from_secs(20))
    }
}

fn sent_back(answer: Answer) -> String {
    match answer {
        Answer::SendBack(said) => said,
        other => panic!("not sent back: {other:?}"),
    }
}

#[test]
fn a_turn_that_breaks_a_light_check_is_sent_back_once_and_stops_when_it_passes() {
    let fx = Fx::new(CHECKS);
    begin(&fx.root, "s1");
    fx.write("broken", "1");
    let said = sent_back(fx.stop());
    assert!(said.contains("round 1 of 2"), "{said}");
    assert!(said.contains("lint: broken is here"), "{said}");
    assert!(
        said.contains("Repeat it: atlas work check --only lint"),
        "{said}"
    );
    std::fs::remove_file(fx.root.join("broken")).unwrap();
    fx.write("fixed", "1");
    assert_eq!(fx.again(&said), Answer::Silent);
}

#[test]
fn a_turn_is_sent_back_twice_at_most_and_an_unreadable_transcript_stops_it() {
    let fx = Fx::new(CHECKS);
    begin(&fx.root, "s1");
    fx.write("broken", "1");
    let first = sent_back(fx.stop());
    fx.write("try", "1");
    let second = sent_back(fx.again(&first));
    assert!(second.contains("round 2 of 2"), "{second}");
    fx.write("try", "2");
    assert_eq!(fx.again(&second), Answer::Silent);
    // A new turn starts over; a continuation whose earlier words cannot be read does not.
    fx.write("try", "3");
    assert_eq!(
        fx.stop_within(true, None, Duration::from_secs(20)),
        Answer::Silent
    );
    fx.write("try", "4");
    assert!(sent_back(fx.stop()).contains("round 1 of 2"));
}

#[test]
fn a_turn_that_edited_nothing_is_not_judged_even_when_the_tree_is_broken() {
    let fx = Fx::new(CHECKS);
    fx.write("broken", "before the session");
    begin(&fx.root, "s1");
    assert_eq!(fx.stop(), Answer::Silent);
    fx.write("other", "1");
    assert!(sent_back(fx.stop()).contains("lint"));
    // Nothing since: neither the failure nor anything else again.
    assert_eq!(fx.stop(), Answer::Silent);
}

#[test]
fn a_heavy_check_is_named_once_per_tree_and_never_started() {
    let fx = Fx::new(&format!("{CHECKS}{HEAVY}"));
    begin(&fx.root, "s1");
    fx.write("src/a", "1");
    let said = sent_back(fx.stop());
    assert!(said.contains("not proven for this tree: full"), "{said}");
    assert!(!fx.root.join("ran-heavy").exists());
    fx.write("src/a", "2");
    assert!(sent_back(fx.stop()).contains("full"));
    fx.write("src/a", "1");
    assert_eq!(fx.stop(), Answer::Silent, "that tree was already named");
}

#[test]
fn a_tree_atlas_check_already_proved_is_silent() {
    let fx = Fx::new(CHECKS);
    begin(&fx.root, "s1");
    fx.write("src/a", "1");
    let report = check::check(&Request {
        root: &fx.root,
        base: None,
        all: false,
        only: &[],
        resume: false,
        dry_run: false,
        ci: false,
        light_until: None,
        queue: Queue {
            dir: Dir::new(fx.tmp.path().join("queue")),
            gates: Gates::from_env(),
            slots: 1,
        },
        on_start: &|_| {},
        on_done: &|_| {},
    });
    assert!(report.proved, "{report:?}");
    assert_eq!(fx.stop(), Answer::Silent);
}

#[test]
fn a_missing_install_is_said_with_its_setup_and_does_not_send_back() {
    let fx = Fx::new(
        "affected:\n  checks:\n    - { id: lint, run: 'exit 1', match: ['**'], needs: [node_modules], setup: bun install }\n",
    );
    begin(&fx.root, "s1");
    fx.write("src/a", "1");
    let Answer::Notice(line) = fx.stop() else {
        panic!("not a notice");
    };
    assert!(
        line.contains("node_modules") && line.contains("Set it up: bun install"),
        "{line}"
    );
}

#[test]
fn a_check_past_the_budget_is_killed_and_named_not_failed() {
    let fx = Fx::new(
        "affected:\n  checks:\n    - { id: slow, run: 'sleep 30 & wait; touch late', match: ['**'] }\n",
    );
    begin(&fx.root, "s1");
    fx.write("src/a", "1");
    let started = Instant::now();
    let said = sent_back(fx.stop_within(false, None, Duration::from_millis(500)));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        said.contains("not proven for this tree: slow") && !said.contains("failed"),
        "{said}"
    );
    assert!(!fx.root.join("late").exists());
}

#[test]
fn nothing_is_said_without_checks_with_the_gate_off_or_outside_a_repository() {
    for config in [
        "name: x\n".to_string(),
        format!("agents:\n  stop_gate: false\n{CHECKS}"),
        "affected:\n  checks:\n    - { id: a, run: 'exit 1', match: ['**'] }\n    - { id: a, run: 'exit 1', match: ['**'] }\n".to_string(),
    ] {
        let fx = Fx::new(&config);
        begin(&fx.root, "s1");
        fx.write("broken", "1");
        assert_eq!(fx.stop(), Answer::Silent, "{config}");
    }
    let fx = Fx::new(CHECKS);
    std::fs::remove_dir_all(fx.root.join(".git")).unwrap();
    fx.write("broken", "1");
    assert_eq!(fx.stop(), Answer::Silent);
}

#[test]
fn a_failed_service_is_told_once_per_time_it_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let logs = tmp.path();
    std::fs::write(
        logs.join("api.log"),
        "boot\n\u{1b}[31mError: port 3000 in use\u{1b}[0m\nshutting down\n",
    )
    .unwrap();
    let said = service_notice(logs, "s1", &["api"]).unwrap();
    assert_eq!(
        said,
        "atlas dev: service 'api' failed. Last error: Error: port 3000 in use Read more: atlas_logs(service=\"api\")"
    );
    assert_eq!(service_notice(logs, "s1", &["api"]), None);
    // Another service: only the news.
    let said = service_notice(logs, "s1", &["api", "web"]).unwrap();
    assert!(said.contains("'web'") && !said.contains("'api'"), "{said}");
    assert_eq!(service_notice(logs, "s1", &[]), None);
    assert!(
        service_notice(logs, "s1", &["api"]).is_some(),
        "it failed again"
    );
    assert!(
        service_notice(logs, "s2", &["api"]).is_some(),
        "another session"
    );
}
