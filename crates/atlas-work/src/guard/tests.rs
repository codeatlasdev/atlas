//! `testdata/agent-guard-cases.json`, the contract the repository's TypeScript guard answers too, on real git.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use super::*;

const TABLE: &str = include_str!("../../../../testdata/agent-guard-cases.json");

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@codeatlas.com.br")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@codeatlas.com.br")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Fixture {
    tmp: tempfile::TempDir,
    base: PathBuf,
    outside: PathBuf,
    temp: PathBuf,
}

impl Fixture {
    fn new(steps: &[&str]) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = atlas_core::paths::canonical(tmp.path()).unwrap();
        let (base, outside) = (root.join("base"), root.join("outside"));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let table: Value = serde_json::from_str(TABLE).unwrap();
        for key in steps {
            for step in table[key].as_array().unwrap() {
                build(&base, step);
            }
        }
        let temp = atlas_core::paths::canonical(&std::env::temp_dir()).unwrap();
        Fixture {
            tmp,
            base,
            outside,
            temp,
        }
    }

    fn fill(&self, text: &str) -> String {
        let home = atlas_core::paths::home_dir();
        [
            ("{base}", &self.base),
            ("{outside}", &self.outside),
            ("{tmp}", &self.temp),
            ("{home}", &home),
        ]
        .into_iter()
        .fold(text.to_string(), |t, (name, dir)| {
            t.replace(name, &dir.to_string_lossy().replace('\\', "/"))
        })
    }

    fn filled(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::from(self.fill(s)),
            Value::Array(a) => a.iter().map(|x| self.filled(x)).collect(),
            Value::Object(o) => {
                Value::Object(o.iter().map(|(k, x)| (k.clone(), self.filled(x))).collect())
            }
            other => other.clone(),
        }
    }

    fn answer(&self, c: &Value) -> Verdict {
        let text = |k: &str| c[k].as_str();
        let mut env: HashMap<String, String> = [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_SYSTEM", "/dev/null"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        for (k, v) in c["env"].as_object().into_iter().flatten() {
            env.insert(k.clone(), v.as_str().unwrap().to_string());
        }
        if let Some(grant) = text("grant") {
            let config = self.tmp.path().join(format!("grant-{grant}"));
            std::fs::write(&config, format!("[atlas]\n\tmaintainerOk = {grant}\n")).unwrap();
            env.insert("GIT_CONFIG_GLOBAL".into(), config.display().to_string());
        }
        let cwd = PathBuf::from(self.fill(text("cwd").unwrap()));
        let mut ctx = Ctx::read(&cwd, env, text("session"));
        if let Some(scratch) = c["scratch"].as_array() {
            ctx.scratch = scratch
                .iter()
                .map(|d| PathBuf::from(self.fill(d.as_str().unwrap())))
                .collect();
        }
        if text("harness") == Some("git") {
            let lines: Vec<&str> = c["push"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l.as_str().unwrap())
                .collect();
            let lines = lines.join("\n");
            let ancestor = c["ancestor"].as_bool().unwrap_or(true);
            return decide_push(&parse_push_lines(&lines), &ctx, &|_, _| ancestor);
        }
        let call = if let Some(command) = text("bash") {
            Some(Call::Bash {
                command: self.fill(command),
                cwd: text("call_cwd").map(|d| PathBuf::from(self.fill(d))),
            })
        } else if let Some(paths) = c["write"].as_array() {
            Some(Call::Write {
                paths: paths
                    .iter()
                    .map(|p| self.fill(p.as_str().unwrap()))
                    .collect(),
            })
        } else if text("harness") == Some("omp") {
            from_omp(&self.filled(&c["payload"]))
        } else {
            from_hook(&self.filled(&c["payload"]))
        };
        call.and_then(|call| decide(&call, &ctx))
    }

    /// Why the answer to `case` is not the table's, if it is not.
    fn wrong(&self, case: &Value) -> Option<String> {
        let main = self.base.join("atlas");
        let deny = case["deny_primary"].as_bool() == Some(true);
        if deny {
            git(&main, &["config", "atlas.agentWrites", "deny"]);
        }
        let got = self.answer(case);
        if deny {
            git(&main, &["config", "--unset", "atlas.agentWrites"]);
        }
        let action = got.as_ref().map_or("allow", |r| r.action.name());
        let slashed = |s: &str| s.replace('\\', "/");
        let said = got
            .as_ref()
            .map(|r| slashed(&r.message))
            .unwrap_or_default();
        let want = case["message"]
            .as_str()
            .map(|m| slashed(&self.fill(m)))
            .unwrap_or_default();
        (case["expect"].as_str() != Some(action) || (got.is_some() && !said.contains(&want)))
            .then(|| format!("{case}\n    got {action}: {said}"))
    }
}

fn build(base: &Path, step: &Value) {
    let text = |k: &str| step[k].as_str();
    if let Some(repo) = text("repo") {
        let dir = base.join(repo);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "base"]);
    } else if let Some(name) = text("worktree") {
        let target = base.join(name);
        let mut args = vec!["worktree", "add", "-q"];
        match text("branch") {
            Some(b) => args.extend(["-b", b]),
            None => args.push("--detach"),
        }
        if let Some(reason) = text("lock") {
            args.extend(["--lock", "--reason", reason]);
        }
        args.push(target.to_str().unwrap());
        git(&base.join("atlas"), &args);
    } else if let Some(dir) = text("dir") {
        std::fs::create_dir_all(base.join(dir)).unwrap();
    } else if let Some(file) = text("file") {
        std::fs::write(base.join(file), text("content").unwrap()).unwrap();
    } else {
        let (link, to) = (
            base.join(text("link").unwrap()),
            base.join(text("to").unwrap()),
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, link).unwrap();
        // A junction needs no privilege; a link to a file that does not exist is Unix-only.
        #[cfg(windows)]
        if step["unix"].as_bool() != Some(true) {
            // `mklink` takes what follows a `/` for a switch.
            let native = |p: PathBuf| p.to_string_lossy().replace('/', "\\");
            let made = Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([native(link), native(to)])
                .status()
                .unwrap();
            assert!(made.success());
        }
    }
}

fn skipped(case: &Value) -> bool {
    let os = case["os"].as_array();
    (cfg!(windows) && case["unix"].as_bool() == Some(true))
        || os.is_some_and(|os| !os.iter().any(|o| o == std::env::consts::OS))
}

/// Every case of `key` against a fixture built from `steps`, spread over threads: each one spawns git.
fn run(key: &str, steps: &[&str]) {
    let fixture = Fixture::new(steps);
    let table: Value = serde_json::from_str(TABLE).unwrap();
    let (serial, parallel): (Vec<&Value>, Vec<&Value>) = table[key]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| !skipped(c))
        // Cases that change the repository's config run alone, after the others.
        .partition(|c| c["deny_primary"].as_bool() == Some(true));
    let fixture = &fixture;
    let mut wrong: Vec<String> = std::thread::scope(|s| {
        let workers: Vec<_> = parallel
            .chunks(parallel.len().div_ceil(4).max(1))
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|c| fixture.wrong(c))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    wrong.extend(serial.iter().filter_map(|c| fixture.wrong(c)));
    let total = wrong.len();
    wrong.truncate(25);
    assert!(total == 0, "{total} cases differ:\n{}", wrong.join("\n"));
}

#[test]
fn a_strict_repository_answers_every_case_of_the_table() {
    run("cases", &["setup", "strict"]);
}

// No atlas.yaml: the rules that keep somebody's work from being lost, and none of the strict ones.
#[test]
fn a_repository_without_atlas_yaml_gets_the_default_rules_only() {
    run("default_cases", &["setup", "default"]);
}

// A repository that trusts its own guard keeps the strict rules for a session outside it, with no key in atlas.yaml,
// until atlas.yaml says `default`.
#[test]
fn the_config_that_trusts_a_repositorys_guard_means_strict_until_atlas_yaml_says_default() {
    let push = |f: &Fixture, expect: &str| {
        let case = serde_json::json!({"cwd": "{outside}", "harness": "claude", "bash": "git -C {base}/atlas push origin main", "expect": expect});
        assert_eq!(f.wrong(&case), None);
    };
    let f = Fixture::new(&["setup"]);
    let main = f.base.join("atlas");
    push(&f, "allow");
    git(&main, &["config", "atlas.agentGuard", "true"]);
    push(&f, "push");
    std::fs::write(main.join("atlas.yaml"), "agents:\n  guard: default\n").unwrap();
    push(&f, "allow");
    std::fs::remove_file(main.join("atlas.yaml")).unwrap();

    // What `scripts/setup.ts` leaves in this repository: the hooks path, in a checkout that carries the guard.
    git(&main, &["config", "--unset", "atlas.agentGuard"]);
    git(&main, &["config", "core.hooksPath", "scripts/git-hooks"]);
    push(&f, "allow");
    std::fs::create_dir_all(main.join("scripts/lib/agent-guard")).unwrap();
    std::fs::write(main.join("scripts/agent-guard.ts"), "").unwrap();
    std::fs::write(main.join("scripts/lib/agent-guard/decide.ts"), "").unwrap();
    push(&f, "push");
}

// An agent may write its own worktree, atlas.yaml included: that must not lift the level the project declares.
#[test]
fn editing_the_worktrees_own_atlas_yaml_does_not_lift_strict() {
    let f = Fixture::new(&["setup", "strict"]);
    std::fs::write(f.base.join("atlas-wt-a/atlas.yaml"), "name: x\n").unwrap();
    let case = serde_json::json!({"cwd": "{base}/atlas-wt-a", "harness": "claude", "bash": "git push origin main", "expect": "push"});
    assert_eq!(f.wrong(&case), None);
}
