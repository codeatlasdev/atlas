//! `atlas work land` on real repositories: a bare origin, the author's clone and a `gh` that is a script over that origin.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use atlas_core::heavy::{Dir, Gates};
use tempfile::TempDir;

use super::*;

mod holds;
mod seams;

/// `pr view`, `api` and `pr merge`, over the real origin. `$GH/pr/<n>` holds `branch state draft`.
const GH: &str = r#"#!/bin/sh
set -e
O="$GH/../origin.git"
tip() { git -C "$O" rev-parse "refs/heads/$1" 2>/dev/null; }
view() {
  read -r branch state draft < "$GH/pr/$1"
  head=$(cat "$GH/stale" 2>/dev/null || tip "$branch" || cat "$GH/head-$1")
  [ -f "$GH/head-$1" ] && head=$(cat "$GH/head-$1")
  printf '{"number":%s,"state":"%s","isDraft":%s,"headRefName":"%s","headRefOid":"%s","baseRefName":"main","isCrossRepository":false}\n' "$1" "$state" "$draft" "$branch" "$head"
}
case "$1 $2" in
  "pr view")
    for f in "$GH"/pr/*; do
      [ -e "$f" ] || break
      read -r branch state draft < "$f"
      n=${f##*/}
      if [ "$3" = "$n" ] || [ "$3" = "$branch" ]; then view "$n"; exit 0; fi
    done
    echo "no pull requests found for branch \"$3\"" >&2; exit 1;;
  "pr list")
    echo x >> "$GH/listed"
    printf '['; sep=
    for f in "$GH"/pr/*; do
      [ -e "$f" ] || break
      printf '%s' "$sep"; view "${f##*/}"; sep=,
    done
    printf ']';;
  "pr merge")
    if [ -f "$GH/refuse" ]; then echo "Pull request is not mergeable: review required" >&2; exit 1; fi
    read -r branch state draft < "$GH/pr/$3"
    head=$(tip "$branch")
    [ "$head" = "$6" ] || { echo "head is not $6" >&2; exit 1; }
    squash=$(git -C "$O" -c user.name=gh -c user.email=gh@h commit-tree "$head^{tree}" -p "$(tip main)" -m "squash #$3")
    git -C "$O" update-ref refs/heads/main "$squash"
    echo "$head" > "$GH/head-$3"
    echo "$branch MERGED false" > "$GH/pr/$3"
    echo "$3 $head" >> "$GH/merged";;
  *)
    case "$*" in
      *check-runs*) sha=${3#*commits/}; sha=${sha#--paginate}; for a; do case "$a" in *check-runs*) sha=${a#*commits/}; sha=${sha%%/*};; esac; done
        cat "$GH/runs-$sha" 2>/dev/null || cat "$GH/runs" 2>/dev/null || true;;
      *statuses*|*actions/runs*|*rules/branches*) ;;
      *) echo demo/demo;;
    esac;;
esac
"#;

struct World {
    tmp: TempDir,
    repo: PathBuf,
    events: Mutex<Vec<String>>,
}

fn sh(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

impl World {
    /// `yaml` goes after the name in the base's atlas.yaml; `$T` in it is the temporary folder.
    fn new(yaml: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let origin = t.join("origin.git");
        let repo = t.join("repo");
        sh(t, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        sh(t, &["clone", "-q", &origin.to_string_lossy(), "repo"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "no-hooks"),
        ] {
            sh(&repo, &["config", k, v]);
        }
        std::fs::create_dir_all(t.join("gh/pr")).unwrap();
        std::fs::create_dir_all(t.join("bin")).unwrap();
        std::fs::write(t.join("bin/gh"), GH).unwrap();
        std::fs::set_permissions(t.join("bin/gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = Self {
            tmp,
            repo,
            events: Mutex::default(),
        };
        let yaml = yaml.replace("$T", &w.tmp.path().to_string_lossy());
        w.write("atlas.yaml", &format!("name: demo\n{yaml}"));
        w.write("shared.txt", "one\n");
        w.commit("init");
        sh(&w.repo, &["push", "-q", "origin", "main"]);
        w
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.repo.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn commit(&self, message: &str) {
        sh(&self.repo, &["add", "-A"]);
        sh(&self.repo, &["commit", "-q", "-m", message]);
    }

    /// A branch off main with these files, back on main afterwards.
    fn branch(&self, name: &str, files: &[(&str, &str)]) {
        sh(&self.repo, &["checkout", "-q", "-b", name, "main"]);
        for (f, text) in files {
            self.write(f, text);
        }
        self.commit(name);
        sh(&self.repo, &["checkout", "-q", "main"]);
    }

    /// The branch, pushed, with pull request `n`.
    fn pr(&self, n: u64, name: &str, files: &[(&str, &str)]) {
        self.branch(name, files);
        sh(&self.repo, &["push", "-q", "origin", name]);
        self.gh(&format!("pr/{n}"), &format!("{name} OPEN false\n"));
    }

    fn gh(&self, file: &str, text: &str) {
        std::fs::write(self.tmp.path().join("gh").join(file), text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.tmp.path().join(file)).unwrap_or_default()
    }

    fn origin(&self, args: &[&str]) -> String {
        sh(&self.tmp.path().join("origin.git"), args)
    }

    /// `caller` is the environment of whoever asks; this machine's git config grants nothing.
    fn land_with(&self, changes: &[&str], caller: &[(&str, &str)], dry_run: bool) -> Report {
        let changes: Vec<String> = changes.iter().map(|c| (*c).to_string()).collect();
        let env = [
            (
                "PATH".to_string(),
                format!(
                    "{}:{}",
                    self.tmp.path().join("bin").display(),
                    std::env::var("PATH").unwrap()
                ),
            ),
            (
                "GH".to_string(),
                self.tmp.path().join("gh").display().to_string(),
            ),
        ];
        let on_event = |e: Event| self.events.lock().unwrap().push(format!("{e:?}"));
        let global = self.tmp.path().join("gitconfig");
        let mut who = HashMap::from([(
            "GIT_CONFIG_GLOBAL".to_string(),
            global.display().to_string(),
        )]);
        who.extend(
            caller
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string())),
        );
        land(&Request {
            cwd: &self.repo,
            changes: &changes,
            dry_run,
            parent: self.tmp.path().join("landings"),
            caller: &who,
            env: &env,
            queue: Queue {
                dir: Dir::new(self.tmp.path().join("heavy")),
                gates: Gates {
                    max_load: None,
                    min_mem_pct: None,
                    wait_s: 0,
                },
                slots: 1,
            },
            poll: Duration::from_millis(20),
            patience: Duration::from_millis(200),
            on_event: &on_event,
        })
    }

    fn land(&self, changes: &[&str]) -> Report {
        self.land_with(changes, &[], false)
    }

    fn on_main(&self, file: &str) -> bool {
        self.origin(&["ls-tree", "-r", "--name-only", "main"])
            .lines()
            .any(|l| l == file)
    }
}

const CHECKS: &str =
    "affected:\n  checks:\n    - { id: unit, run: 'sh check.sh', match: ['**'] }\n";

/// A project whose check is `check.sh` (the base's, `script`), landing with `how`.
fn world(how: &str, script: &str) -> World {
    let w = World::new(&format!("{CHECKS}land:\n  how: {how}\n"));
    w.write(
        "check.sh",
        &script.replace("$T", &w.tmp.path().to_string_lossy()),
    );
    w.commit("check");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    w
}

fn statuses(r: &Report) -> Vec<(&str, Status)> {
    r.changes
        .iter()
        .map(|c| (c.branch.as_str(), c.status))
        .collect()
}

#[test]
fn three_land_in_order_and_a_second_run_after_a_kill_does_only_the_rest() {
    let w = world("merge", "echo x >> $T/runs\n");
    for (n, name) in [(1, "a"), (2, "b"), (3, "c")] {
        w.pr(n, name, &[(&format!("{name}.txt"), "x")]);
    }
    let first = w.land(&["a"]);
    assert_eq!(statuses(&first), [("a", Status::Landed)], "{first:?}");
    // What a kill in the middle of `b` leaves: its worktree, with a merge open and a stray file.
    let half = w.tmp.path().join("landings/land-b");
    sh(&w.repo, &["fetch", "-q", "origin"]);
    sh(
        &w.repo,
        &[
            "worktree",
            "add",
            "-q",
            "--lock",
            "--reason",
            "owner=app:atlas-land landing b",
            "--detach",
            &half.to_string_lossy(),
            "b",
        ],
    );
    sh(&half, &["merge", "--no-commit", "--no-ff", "origin/main"]);
    std::fs::write(half.join("stray"), "x").unwrap();

    let r = w.land(&["1", "b", "#3"]);
    assert!(r.ok, "{r:?}");
    assert_eq!(
        statuses(&r),
        [
            ("a", Status::AlreadyLanded),
            ("b", Status::Landed),
            ("c", Status::Landed)
        ]
    );
    assert!(w.on_main("a.txt") && w.on_main("b.txt") && w.on_main("c.txt") && !w.on_main("stray"));
    assert_eq!(w.read("gh/merged").lines().count(), 3);
    assert!(!half.exists(), "a landed change leaves no worktree");
}

#[test]
fn two_that_pass_alone_and_break_together_land_one() {
    let w = world("merge", "test ! -e a.txt -o ! -e b.txt\n");
    w.pr(1, "a", &[("a.txt", "x")]);
    w.pr(2, "b", &[("b.txt", "x")]);
    let r = w.land(&["a", "b"]);
    assert!(!r.ok);
    assert_eq!(
        statuses(&r),
        [("a", Status::Landed), ("b", Status::Stopped)]
    );
    assert_eq!(r.code, Some("land.check_failed"));
    assert!(!w.on_main("b.txt"));
}

#[test]
fn a_conflict_in_a_generated_file_is_written_again_by_its_command() {
    let w = World::new(
        "affected:\n  checks:\n    - { id: index, run: 'ls items | cmp - index.txt', match: ['**'] }\nland:\n  how: merge\n  generated: { index.txt: 'ls items > index.txt' }\n",
    );
    w.write("items/base", "");
    w.write("index.txt", "base\n");
    w.commit("items");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    w.pr(1, "a", &[("items/a", ""), ("index.txt", "a\nbase\n")]);
    w.pr(2, "b", &[("items/b", ""), ("index.txt", "b\nbase\n")]);
    let r = w.land(&["a", "b"]);
    assert!(r.ok, "{r:?}");
    assert_eq!(w.origin(&["show", "main:index.txt"]), "a\nb\nbase");
}

#[test]
fn a_conflict_stops_that_change_with_its_files_and_the_command_and_the_others_go_on() {
    let w = world("merge", "true\n");
    w.pr(1, "a", &[("shared.txt", "a\n")]);
    w.pr(2, "b", &[("shared.txt", "b\n")]);
    w.pr(3, "c", &[("c.txt", "x")]);
    let r = w.land(&["a", "b", "c"]);
    assert_eq!(
        statuses(&r),
        [
            ("a", Status::Landed),
            ("b", Status::Stopped),
            ("c", Status::Landed)
        ]
    );
    let b = &r.changes[1];
    assert_eq!(b.code, Some("land.conflict"));
    assert_eq!(b.files, ["shared.txt"]);
    assert_eq!(
        b.next.as_deref(),
        Some("git switch b && git merge origin/main")
    );
    assert!(!r.ok);
}

#[test]
fn a_base_that_moves_during_the_check_starts_the_change_again_three_times_at_most() {
    // Each run of the check while `$T/moves` has a line pushes a commit to the base.
    let script = "if [ -s $T/moves ]; then sed -i.bak 1d $T/moves; n=$(date +%s%N)$$; git clone -q $T/origin.git $T/o$n && cd $T/o$n && echo $n > moved-$n && git add -A && git -c user.name=o -c user.email=o@o -c commit.gpgsign=false commit -qm moved && git push -q origin main; fi\n";
    let w = world("merge", script);
    w.pr(1, "a", &[("a.txt", "x")]);
    std::fs::write(w.tmp.path().join("moves"), "1\n").unwrap();
    let r = w.land(&["a"]);
    assert!(r.ok, "{r:?}");
    assert!(
        w.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.starts_with("Restarting"))
    );

    w.pr(2, "b", &[("b.txt", "x")]);
    std::fs::write(w.tmp.path().join("moves"), "1\n2\n3\n4\n").unwrap();
    let r = w.land(&["b"]);
    assert_eq!(r.code, Some("land.moving"), "{r:?}");
    assert_eq!(w.read("moves"), "4\n");
    assert!(!w.on_main("b.txt"));
}

#[test]
fn only_green_checks_of_the_exact_head_merge() {
    let w = world("merge", "true\n");
    w.pr(1, "a", &[("a.txt", "x")]);
    // The pull request still shows an older head, green or not.
    w.gh("stale", &w.origin(&["rev-parse", "main"]));
    let r = w.land(&["a"]);
    assert_eq!(r.code, Some("land.checks_pending"), "{r:?}");
    std::fs::remove_file(w.tmp.path().join("gh/stale")).unwrap();

    let run = |id: u32, conclusion: &str| {
        format!(
            "{{\"id\":{id},\"name\":\"ci\",\"status\":\"completed\",\"conclusion\":\"{conclusion}\",\"app\":{{\"slug\":\"actions\"}},\"check_suite\":{{\"id\":1}}}}\n"
        )
    };
    w.gh("runs", &run(1, "failure"));
    let r = w.land(&["a"]);
    assert_eq!(r.code, Some("land.checks_failed"), "{r:?}");
    assert!(w.read("gh/merged").is_empty());

    // The rerun of the same check replaces the red one.
    w.gh("runs", &(run(1, "failure") + &run(2, "success")));
    assert!(w.land(&["a"]).ok);
}

#[test]
fn a_repository_that_checks_commits_waits_for_the_first_check_of_the_head() {
    let w = world("merge", "true\n");
    w.write(".github/workflows/ci.yml", "on: push\n");
    w.commit("ci");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    w.pr(1, "a", &[("a.txt", "x")]);
    assert_eq!(w.land(&["a"]).code, Some("land.checks_pending"));
    assert!(w.read("gh/merged").is_empty());
}

#[test]
fn a_refusal_of_the_merge_command_is_the_landings_with_its_words() {
    let w = world("merge", "true\n");
    w.pr(1, "a", &[("a.txt", "x")]);
    w.gh("refuse", "");
    let r = w.land(&["a"]);
    assert_eq!(r.code, Some("land.merge_refused"));
    assert!(r.message.unwrap().contains("review required"));
}

#[test]
fn ready_is_the_default_and_the_branch_cannot_change_how_it_lands() {
    let w = World::new(CHECKS.replace("sh check.sh", "true").as_str());
    w.pr(
        1,
        "a",
        &[(
            "atlas.yaml",
            &format!(
                "name: demo\n{}land:\n  how: push\n",
                CHECKS.replace("sh check.sh", "true")
            ),
        )],
    );
    let r = w.land(&["a"]);
    assert_eq!(statuses(&r), [("a", Status::Ready)], "{r:?}");
    assert!(!w.on_main("a.txt") && w.read("gh/merged").is_empty());
    let head = w.origin(&["rev-parse", "a"]);
    assert_eq!(r.changes[0].head.as_deref(), Some(head.as_str()));
    assert_eq!(
        r.changes[0].next,
        Some(format!("gh pr merge 1 --squash --match-head-commit {head}"))
    );

    let w = strict("merge", "true\n");
    w.pr(1, "a", &[("a.txt", "x")]);
    let r = w.land_with(&["a"], AGENT, false);
    assert_eq!(statuses(&r), [("a", Status::Ready)]);
    assert_eq!(r.changes[0].code, Some("land.no_grant"));
    assert!(w.read("gh/merged").is_empty());
}

#[test]
fn push_fast_forwards_the_base_of_a_repository_without_pull_requests_once() {
    let w = world("push", "true\n");
    w.branch("a", &[("a.txt", "x")]);
    let planned = w.land_with(&["a"], &[], true);
    assert_eq!(statuses(&planned), [("a", Status::Planned)]);
    assert!(!w.on_main("a.txt"));
    let r = w.land(&["a"]);
    assert_eq!(statuses(&r), [("a", Status::Landed)], "{r:?}");
    assert!(w.on_main("a.txt"));
    assert_eq!(statuses(&w.land(&["a"])), [("a", Status::AlreadyLanded)]);
}

#[test]
fn uncommitted_work_of_the_author_is_not_left_behind() {
    let w = world("push", "true\n");
    w.branch("a", &[("a.txt", "x")]);
    sh(&w.repo, &["checkout", "-q", "a"]);
    w.write("a.txt", "not committed");
    let r = w.land(&[]);
    assert_eq!(r.code, Some("land.dirty"), "{r:?}");
}

#[test]
fn a_pass_after_a_failure_on_the_same_tree_is_flaky_with_both_logs() {
    let w = world("push", "echo run; test ! -e $T/break\n");
    w.branch("a", &[("a.txt", "x")]);
    std::fs::write(w.tmp.path().join("break"), "").unwrap();
    assert_eq!(w.land(&["a"]).code, Some("land.check_failed"));
    std::fs::remove_file(w.tmp.path().join("break")).unwrap();
    let r = w.land(&["a"]);
    assert!(r.ok, "{r:?}");
    let flaky = &r.changes[0].flaky[0];
    assert_eq!(flaky.id, "unit");
    for log in [&flaky.failed_log, &flaky.passed_log] {
        assert_eq!(std::fs::read_to_string(log).unwrap(), "run\n");
    }
}

#[test]
fn two_callers_take_turns_and_the_second_says_who_holds_it() {
    let w = world("push", "sleep 0.5\n");
    w.branch("a", &[("a.txt", "x")]);
    w.branch("b", &[("b.txt", "x")]);
    std::thread::scope(|s| {
        let first = s.spawn(|| w.land(&["a"]));
        let second = s.spawn(|| w.land(&["b"]));
        for r in [first.join().unwrap(), second.join().unwrap()] {
            assert!(r.ok, "{r:?}");
        }
    });
    assert!(w.on_main("a.txt") && w.on_main("b.txt"));
    let events = w.events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.starts_with("Waiting") && e.contains("landing ")),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|e| e.starts_with("Restarting")),
        "{events:?}"
    );
}

const AGENT: &[(&str, &str)] = &[("CLAUDECODE", "1")];

/// [`world`] at the strict level of the guard.
fn strict(how: &str, script: &str) -> World {
    let w = world(how, script);
    let yaml = w.read("repo/atlas.yaml");
    w.write("atlas.yaml", &format!("{yaml}agents:\n  guard: strict\n"));
    w.commit("strict");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    w
}
