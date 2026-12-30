//! `affected.command` answering the list, and the golden of this repository's plugin.

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use super::*;

/// `affected.command` whose answer is the file `answer` outside the repository; its arguments go to `$RUNS/args`.
fn computed(extra: &str) -> Project {
    let p = Project::new(&format!("affected:\n  command: 'sh plan.sh'\n{extra}"));
    let runs = p.runs.display();
    p.write(
        "plan.sh",
        &format!("cat > \"{runs}/stdin\"; echo \"$@\" >> \"{runs}/args\"; cat \"{runs}/answer\"\n"),
    );
    p.commit("plugin");
    p.git(&["branch", "-f", "main"]);
    p.write("a/code.txt", "two");
    p
}

impl Project {
    fn answers(&self, v: &Value) {
        std::fs::write(self.runs.join("answer"), v.to_string()).unwrap();
    }
}

#[test]
fn a_command_that_answers_checks_is_the_list() {
    let p = computed("");
    let run = format!("echo x >> \"{}/n\"", p.runs.display());
    p.answers(&json!({"checks": [{"id": "n", "run": run, "why": ["because"], "heavy": true}]}));
    let r = p.run();
    assert!(r.ok && r.proved, "{r:?}");
    assert_eq!(ids(&r), [("n", Status::Passed)]);
    assert_eq!(r.checks[0].why, ["because"]);
    let read = |f: &str| std::fs::read_to_string(p.runs.join(f)).unwrap();
    assert_eq!(read("stdin"), "a/code.txt\n");
    assert_eq!(read("args"), "\n");

    let all = p.run_with(|r| r.all = true);
    assert_eq!(all.checks[0].rerun, "atlas work check --all --only n");
    assert_eq!(read("args"), "\n--all\n");
}

#[test]
fn a_computed_list_is_validated_like_the_configuration() {
    let p = computed("");
    for (answer, says) in [
        (
            json!({"checks": [{"id": "a b", "run": "true"}]}),
            "checks[0].id",
        ),
        (
            json!({"checks": [{"id": "a", "run": " "}]}),
            "checks[0].run",
        ),
        (
            json!({"checks": [{"id": "a", "run": "true", "hevy": true}]}),
            "hevy",
        ),
        (json!({"checks": "all"}), "checks"),
    ] {
        p.answers(&answer);
        let r = p.run();
        assert_eq!(r.code, Some("check.bad_config"), "{answer}");
        assert!(r.message.as_ref().unwrap().contains(says), "{r:?}");
    }
    p.answers(&json!({"tests": ["x"]}));
    assert_eq!(p.run().code, Some("check.not_declared"));
}

#[test]
fn checks_from_both_the_command_and_the_file_are_refused() {
    let p = computed("  checks:\n    - { id: a, run: 'true', match: ['**'] }\n");
    p.answers(&json!({"checks": []}));
    assert_eq!(p.run().code, Some("check.bad_config"));
    p.answers(&json!({"tests": []}));
    assert_eq!(ids(&p.run()), [("a", Status::Passed)]);
}

#[test]
fn a_check_that_writes_the_tree_runs_after_every_other_and_alone() {
    let p = Project::new(
        "affected:
  checks:
    - { id: first, run: 'test -e \"$RUNS/scanned\" -a -e \"$RUNS/built\" && touch \"$RUNS/wrote\" && sleep 0.3 && rm \"$RUNS/wrote\"', match: ['**'], heavy: true, writes: true }
    - { id: second, run: 'test ! -e \"$RUNS/wrote\"', match: ['**'], writes: true }
    - { id: build, run: 'sleep 0.3; touch \"$RUNS/built\"', match: ['**'], heavy: true }
    - { id: scan, run: 'sleep 0.3; touch \"$RUNS/scanned\"', match: ['**'] }
",
    );
    p.write("a/code.txt", "two");
    let r = p.run();
    assert!(r.ok, "{r:?}");
}

/// The golden of #1027: this repository's plugin gives `atlas work check` the plan `bun run check:changed` prints, in a
/// temporary copy of its scripts beside a small crate workspace.
#[test]
fn the_plugin_of_this_repository_plans_what_check_changed_plans() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let p = Project::new(
        "affected:\n  command: 'bun scripts/check-changed.ts --json --stdin --no-windows'\n",
    );
    let copied = Command::new("cp")
        .arg("-R")
        .args([repo.join("scripts"), p.root.join("scripts")])
        .status()
        .unwrap();
    assert!(copied.success());
    p.write(
        "Cargo.toml",
        "[workspace]\nmembers = ['crates/*']\nresolver = '3'\n",
    );
    for (name, deps) in [
        ("atlas-core", ""),
        ("atlas-cli", "atlas-core = { path = '../atlas-core' }\n"),
    ] {
        p.write(
            &format!("crates/{name}/Cargo.toml"),
            &format!("[package]\nname = '{name}'\nversion = '0.0.0'\nedition = '2024'\n[dependencies]\n{deps}"),
        );
        p.write(&format!("crates/{name}/src/lib.rs"), "");
    }
    p.write(".gitignore", "target/\nCargo.lock\n");
    p.commit("scripts");
    p.git(&["branch", "-f", "main"]);

    let prints = |args: &[&str]| -> Vec<(String, String)> {
        let out = Command::new("bun")
            .current_dir(&p.root)
            .args(["scripts/check-changed.ts", "--dry-run", "--no-windows"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.strip_prefix("\u{25b6} "))
            .map(|l| {
                let (id, cmd) = l.split_once(": ").unwrap();
                (
                    id.to_string(),
                    cmd.trim_end_matches(" (heavy queue)").to_string(),
                )
            })
            .collect()
    };
    let plans = |all: bool| -> Vec<(String, String)> {
        let r = p.run_with(|r| {
            r.dry_run = true;
            r.all = all;
        });
        assert!(r.ok, "{r:?}");
        r.checks.into_iter().map(|c| (c.id, c.command)).collect()
    };
    for (file, expects) in [
        ("crates/atlas-core/src/lib.rs", "clippy"),
        ("apps/desktop/src/lib/x.ts", "desktop"),
        ("docs/a.md", "i18n"),
        ("brand-new/thing.bin", "site-build"),
    ] {
        p.write(file, "// changed");
        let want = prints(&["--base", "main"]);
        assert!(want.iter().any(|(id, _)| id == expects), "{file}: {want:?}");
        assert_eq!(plans(false), want, "{file}");
        p.git(&["checkout", "-q", "--", "."]);
        p.git(&["clean", "-qfd"]);
    }
    // Everything: what the plugin is told by `--all`.
    let want = prints(&["--all"]);
    assert!(want.len() > 10);
    assert_eq!(plans(true), want);
}
