//! `atlas work check` on real temporary repositories, with fake checks that write one line per run.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use atlas_core::heavy::{Dir, Gates};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;

mod computed;

fn quiet(_: &Outcome) {}

struct Project {
    _tmp: TempDir,
    root: PathBuf,
    runs: PathBuf,
    heavy: PathBuf,
}

impl Project {
    /// `checks` is the body of `affected:`; `$RUNS` in it is a folder outside the repository.
    fn new(affected: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (root, runs) = (tmp.path().join("repo"), tmp.path().join("runs"));
        let heavy = tmp.path().join("heavy");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&runs).unwrap();
        let p = Self {
            _tmp: tmp,
            root,
            runs,
            heavy,
        };
        p.git(&["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "no-hooks"),
        ] {
            p.git(&["config", k, v]);
        }
        let affected = affected.replace("$RUNS", &p.runs.display().to_string());
        p.write(
            "atlas.yaml",
            &format!("name: demo\nservices:\n  api: {{ command: run }}\n{affected}"),
        );
        p.write("a/code.txt", "one");
        p.write("b/code.txt", "one");
        p.commit("init");
        p.git(&["checkout", "-q", "-b", "feature"]);
        p
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn run_with<'a>(&'a self, set: impl FnOnce(&mut Request<'a>)) -> Report {
        let mut req = Request {
            light_until: None,
            root: &self.root,
            base: None,
            all: false,
            only: &[],
            resume: false,
            dry_run: false,
            ci: false,
            queue: Queue {
                dir: Dir::new(&self.heavy),
                gates: Gates {
                    max_load: None,
                    min_mem_pct: None,
                    wait_s: 0,
                },
                slots: 1,
            },
            on_start: &|_| {},
            on_done: &quiet,
        };
        set(&mut req);
        check(&req)
    }

    fn run(&self) -> Report {
        self.run_with(|_| {})
    }

    /// How many times the check `id` really ran.
    fn ran(&self, id: &str) -> usize {
        std::fs::read_to_string(self.runs.join(id)).map_or(0, |s| s.lines().count())
    }

    fn gate(&self, tree: &str) -> Option<Value> {
        let file = self
            .root
            .join(format!(".git/atlas-proofs/gate-{tree}.json"));
        std::fs::read(file)
            .ok()
            .map(|b| serde_json::from_slice(&b).unwrap())
    }
}

const TWO: &str = "affected:
  checks:
    - { id: a, run: 'echo x >> \"$RUNS/a\"', match: ['a/**'] }
    - { id: b, run: 'echo x >> \"$RUNS/b\"', match: ['b/**'], heavy: true }
  ignore: ['**/*.md']
";

fn ids(r: &Report) -> Vec<(&str, Status)> {
    r.checks.iter().map(|c| (c.id.as_str(), c.status)).collect()
}

#[test]
fn only_the_touched_area_runs_and_the_same_tree_is_not_run_again() {
    let p = Project::new(TWO);
    p.write("a/code.txt", "two");
    let first = p.run();
    assert!(first.ok && first.proved, "{first:?}");
    assert_eq!(ids(&first), [("a", Status::Passed)]);
    let tree = first.tree.clone().unwrap();
    let gate = p.gate(&tree).unwrap();

    let second = p.run();
    assert!(second.ok && second.proved);
    assert_eq!(ids(&second), [("a", Status::Resumed)]);
    assert_eq!((p.ran("a"), p.ran("b")), (1, 0));
    assert_eq!(
        p.gate(&tree).unwrap(),
        gate,
        "nothing ran: the proof keeps its age"
    );
}

/// The proof `scripts/pr-merge.ts` reads: `proof.ts` asks for `by`, `at`, `id` and `base`, the merge base.
#[test]
fn the_whole_proof_names_the_worktree_the_time_the_command_and_the_base() {
    let p = Project::new(TWO);
    let base = p.git(&["rev-parse", "main"]);
    p.write("a/code.txt", "two");
    p.commit("change");
    let r = p.run();
    let tree = p.git(&["rev-parse", "HEAD^{tree}"]);
    assert_eq!(r.tree.as_deref(), Some(tree.as_str()));
    let gate = p.gate(&tree).unwrap();
    let top = p.git(&["rev-parse", "--show-toplevel"]);
    assert_eq!(gate["by"], json!(top));
    assert_eq!(gate["base"], json!(base));
    assert_eq!(gate["id"], json!("atlas work check"));
    let at: jiff::Timestamp = gate["at"].as_str().unwrap().parse().unwrap();
    assert!(jiff::Timestamp::now().duration_since(at).as_secs() < 60);

    let all = p.run_with(|r| r.all = true);
    assert!(all.proved);
    assert_eq!(p.gate(&tree).unwrap()["base"], Value::Null);
}

#[test]
fn an_edit_of_the_same_size_in_the_same_second_is_another_tree() {
    let p = Project::new(TWO);
    // Only size and whole-second mtime can tell the edit, as for git's racy entries.
    p.git(&["config", "core.trustctime", "false"]);
    p.git(&["config", "core.checkStat", "minimal"]);
    let second = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let stamp = |path: &Path| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(second)
            .unwrap();
    };
    p.write("a/code.txt", "two");
    stamp(&p.root.join("a/code.txt"));
    p.git(&["add", "-A"]);
    stamp(&p.root.join(".git/index"));
    let before = p.run();
    p.write("a/code.txt", "six");
    stamp(&p.root.join("a/code.txt"));
    let after = p.run();
    assert_ne!(before.tree, after.tree);
    assert_eq!(p.ran("a"), 2);
}

#[test]
fn a_failure_runs_the_rest_takes_the_proof_back_and_resume_repeats_only_it() {
    let p = Project::new(
        "affected:
  checks:
    - { id: flaky, run: 'echo x >> \"$RUNS/flaky\"; echo boom; test ! -e \"$RUNS/break\"', match: ['**'] }
    - { id: good, run: 'echo x >> \"$RUNS/good\"', match: ['**'] }
",
    );
    p.write("a/code.txt", "two");
    let tree = p.run().tree.unwrap();
    assert!(p.gate(&tree).is_some());

    std::fs::write(p.runs.join("break"), "").unwrap();
    assert!(p.run().ok, "the same tree, proven: nothing runs");
    let only = ["flaky".to_string()];
    let failed = p.run_with(|r| r.only = &only);
    assert_eq!(failed.code, Some("check.failed"));
    assert_eq!(
        failed.next.as_deref(),
        Some("atlas work check --only flaky")
    );
    assert_eq!(failed.checks[0].tail.as_deref(), Some("boom"));
    let log = std::fs::read_to_string(failed.checks[0].log.as_ref().unwrap()).unwrap();
    assert_eq!(log, "boom\n");
    assert!(p.gate(&tree).is_none(), "a failure removes the proof");

    let again = p.run();
    assert_eq!(
        ids(&again),
        [("flaky", Status::Failed), ("good", Status::Passed)],
        "a plain run after a failure repeats everything, and one failure stops nothing"
    );
    std::fs::remove_file(p.runs.join("break")).unwrap();
    let resumed = p.run_with(|r| r.resume = true);
    assert_eq!(
        ids(&resumed),
        [("flaky", Status::Passed), ("good", Status::Resumed)]
    );
    assert!(resumed.proved);
}

#[test]
fn an_unknown_path_runs_everything_and_an_ignored_one_nothing() {
    let p = Project::new(TWO);
    p.write("README.md", "x");
    let ignored = p.run();
    assert!(ignored.ok && ignored.proved && ignored.checks.is_empty());

    p.write("new.cfg", "x");
    let unknown = p.run_with(|r| r.dry_run = true);
    assert_eq!(
        unknown.everything.as_deref(),
        Some("new.cfg matches no check")
    );
    assert_eq!(
        ids(&unknown),
        [("a", Status::Planned), ("b", Status::Planned)]
    );
    assert_eq!((p.ran("a"), p.ran("b")), (0, 0));
}

/// A rename must reach the checks of where the file was, not only of where it went.
#[test]
fn a_file_moved_out_of_an_area_still_reaches_it() {
    let p = Project::new(TWO);
    p.git(&["mv", "a/code.txt", "b/moved.txt"]);
    p.commit("move");
    assert_eq!(
        ids(&p.run()),
        [("a", Status::Passed), ("b", Status::Passed)]
    );
}

#[test]
fn a_change_outside_the_projects_folder_runs_everything() {
    let p = Project::new(TWO);
    let yaml = std::fs::read_to_string(p.root.join("atlas.yaml")).unwrap();
    p.write("sub/atlas.yaml", &yaml);
    p.commit("subproject");
    p.git(&["branch", "-f", "main"]);
    p.write("shared.txt", "x");
    let quiet = p.run_with(|r| r.dry_run = true);
    assert!(quiet.ok);
    let sub = p.root.join("sub");
    let r = p.run_with(|r| {
        r.root = &sub;
        r.dry_run = true;
    });
    assert_eq!(
        r.everything.as_deref(),
        Some("shared.txt is outside the project")
    );
    assert_eq!(r.checks.len(), 2);
}

#[test]
fn a_tree_that_changed_while_the_checks_ran_proves_nothing() {
    let p = Project::new(
        "affected:
  checks:
    - { id: writes, run: 'echo x >> \"$RUNS/writes\"; echo more >> a/code.txt', match: ['**'] }
",
    );
    p.write("a/code.txt", "two");
    let r = p.run();
    assert_eq!(r.code, Some("check.tree_changed"));
    assert!(!r.ok && !r.proved && p.gate(r.tree.as_ref().unwrap()).is_none());
    p.write("a/code.txt", "two");
    p.run_with(|r| r.resume = true);
    assert_eq!(p.ran("writes"), 2, "its pass was not recorded");
}

#[test]
fn a_part_of_the_checks_leaves_no_proof() {
    let p = Project::new(TWO);
    p.write("a/code.txt", "two");
    let only = ["a".to_string()];
    let r = p.run_with(|r| r.only = &only);
    assert!(r.ok && !r.proved && p.gate(r.tree.as_ref().unwrap()).is_none());

    let nope = ["nope".to_string()];
    let r = p.run_with(|r| r.only = &nope);
    assert_eq!(r.code, Some("check.unknown_id"));
}

#[test]
fn a_missing_need_or_command_is_cannot_run_with_the_setup_and_no_proof() {
    let p = Project::new(
        "affected:
  checks:
    - { id: needs, run: 'echo x >> \"$RUNS/needs\"', match: ['**'], needs: [node_modules], setup: bun install }
    - { id: tool, run: 'atlas-no-such-tool --x', match: ['**'], setup: make tools }
",
    );
    p.write("a/code.txt", "two");
    let r = p.run();
    assert_eq!(r.code, Some("check.cannot_run"));
    assert_eq!(r.next.as_deref(), Some("bun install"));
    assert_eq!(
        ids(&r),
        [("needs", Status::CannotRun), ("tool", Status::CannotRun)]
    );
    assert_eq!(r.checks[1].exit, Some(127));
    assert_eq!(r.checks[1].next.as_deref(), Some("make tools"));
    assert_eq!(p.ran("needs"), 0);
    assert!(p.gate(r.tree.as_ref().unwrap()).is_none());
}

#[test]
fn over_budget_passes_says_so_and_names_the_five_slowest_tests() {
    let p = Project::new(
        "affected:
  checks:
    - { id: slow, run: 'cat out.txt; sleep 1.1', match: ['**'], budget: 1 }
",
    );
    let mut out = String::new();
    for i in 1..=4 {
        out.push_str(&format!(
            "        PASS [   {i}.000s] ({i}/4) crate nextest_{i}\n"
        ));
    }
    out.push_str("(pass) bun slow [7000.00ms]\n\u{2713} bun quick [2.00ms]\n");
    p.write("out.txt", &out);
    let r = p.run();
    assert!(r.ok && r.proved, "a slow machine is not a failure: {r:?}");
    assert_eq!(ids(&r), [("slow", Status::Passed)]);
    assert_eq!(r.checks[0].code, Some("check.over_budget"));
    assert!(r.checks[0].seconds > 1.0);
    let names: Vec<&str> = r.checks[0]
        .slowest
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "bun slow",
            "crate nextest_4",
            "crate nextest_3",
            "crate nextest_2",
            "crate nextest_1"
        ]
    );
    assert!(p.gate(r.tree.as_ref().unwrap()).is_some());
}

#[test]
fn a_volatile_check_and_a_ci_machine_are_never_resumed() {
    let p = Project::new(
        "affected:
  checks:
    - { id: net, run: 'echo x >> \"$RUNS/net\"', match: ['**'], volatile: true }
    - { id: pure, run: 'echo x >> \"$RUNS/pure\"', match: ['**'] }
",
    );
    p.write("a/code.txt", "two");
    p.run();
    assert!(p.run_with(|r| r.resume = true).proved);
    assert_eq!((p.ran("net"), p.ran("pure")), (2, 1));
    p.run_with(|r| {
        r.resume = true;
        r.ci = true;
    });
    assert_eq!((p.ran("net"), p.ran("pure")), (3, 2));
}

#[test]
fn nothing_declared_is_refused_with_an_example_from_the_project() {
    let p = Project::new("");
    p.write(
        "package.json",
        r#"{"scripts":{"test":"bun test","dev":"vite"}}"#,
    );
    p.write("bun.lock", "");
    let r = p.run();
    assert_eq!(r.code, Some("check.not_declared"));
    assert!(r.checks.is_empty());
    // The example is one the project can paste as it is.
    let yaml = r.example.unwrap();
    let block = atlas_config::affected_of(&yaml).unwrap().unwrap();
    assert!(atlas_config::affected_check_problems(&block).is_empty());
    let runs: Vec<&str> = block.checks.iter().map(|c| c.run.as_str()).collect();
    assert_eq!(runs, ["bun run test"]);
}

#[test]
fn affected_answers_from_the_declared_checks() {
    let p = Project::new(TWO);
    p.write("b/code.txt", "two");
    let v = affected(&p.root, None, None).unwrap();
    assert_eq!(v["source"], "checks");
    assert_eq!(v["files"], json!(["b/code.txt"]));
    assert_eq!(v["tasks"], json!(["b"]));
}

#[test]
fn a_known_failure_says_since_when_and_still_fails() {
    let p = Project::new("affected:\n  checks:\n    - { id: unit, run: 'false', match: ['**'] }\n");
    let by = crate::board::By {
        name: "ana".into(),
        computer: "linux".into(),
        ..Default::default()
    };
    // The board needs a remote: the repository itself, as its own origin.
    p.git(&["remote", "add", "origin", &p.root.to_string_lossy()]);
    crate::board::known(&p.root, &by, "unit", "flaky on Linux", Some(7), 3600).unwrap();
    p.write("a/code.txt", "two");
    let r = p.run_with(|_| {});
    assert!(!r.ok);
    assert_eq!(r.checks[0].status, Status::Failed);
    let known = r.checks[0].known.as_ref().unwrap();
    assert_eq!(
        (known.why.as_str(), known.issue),
        ("flaky on Linux", Some(7))
    );
    assert!(known.since.starts_with("20"), "{}", known.since);
}
