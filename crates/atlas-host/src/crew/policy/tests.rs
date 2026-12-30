//! The shipped defaults through the real matcher (`PolicyStore::verdict`, no policy files), for a task an automatic
//! trigger started: every default through every wrapper, the push forms, the near misses that must not match, the
//! `gh api` routes to a merge, every package runner, and a git alias given on the command line.

use serde_json::json;

use super::{Effect, Origin, PolicyStore, Who, project_key};
use crate::crew::approval::Call;

const PUSH: (&str, Effect) = ("default.git-push-protected", Effect::Deny);
const DESTROY: (&str, Effect) = ("default.destructive", Effect::Hold);
const MERGE: (&str, Effect) = ("default.pr-merge", Effect::Hold);
const FROM_FILE: (&str, Effect) = ("default.pr-merge-unreadable", Effect::Hold);

/// What the policy says of `line` run by a task of `origin`: `(rule id, effect)`, or `None`.
fn verdict_for(work: &std::path::Path, origin: Origin, line: &str) -> Option<(String, Effect)> {
    let store = PolicyStore::new(work);
    let input = json!({ "command": line });
    let call = Call {
        tool: "Bash",
        input: &input,
        work_dir: Some(work),
        no_auto: false,
    };
    let who = Who {
        origin,
        engine: "claude",
        crewmate: "c1",
        project: None,
        task: None,
    };
    store.verdict(&who, &call).map(|h| (h.id, h.effect))
}

/// Run every row; a failure names the line.
fn check(work: &std::path::Path, rows: &[(&str, Option<(&str, Effect)>)]) {
    let mut bad = vec![];
    for (line, want) in rows {
        let got = verdict_for(work, Origin::Automatic, line);
        let want = want.map(|(id, e)| (id.to_string(), e));
        if got != want {
            bad.push(format!("{line:?}: wanted {want:?}, got {got:?}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn a_push_to_main_is_denied_through_every_wrapper_and_separator() {
    let t = dir();
    let p = Some(PUSH);
    check(
        t.path(),
        &[
            ("git push origin main", p),
            ("  git push origin main", p),
            ("sudo git push origin main", p),
            ("sudo -u x git push origin main", p),
            ("doas git push origin main", p),
            ("env X=1 git push origin main", p),
            ("X=1 git push origin main", p),
            ("nohup git push origin main", p),
            ("time git push origin main", p),
            ("command git push origin main", p),
            ("exec git push origin main", p),
            ("echo main | xargs git push origin", p),
            ("xargs -n1 git push origin main", p),
            ("sh -c 'git push origin main'", p),
            ("bash -lc \"git push origin main\"", p),
            ("echo $(git push origin main)", p),
            ("echo `git push origin main`", p),
            ("true; git push origin main", p),
            ("true && git push origin main", p),
            ("false || git push origin main", p),
            ("true | git push origin main", p),
            ("true\ngit push origin main", p),
            ("/usr/bin/git push origin main", p),
            ("git -C dir push origin main", p),
            ("git --git-dir=x push origin main", p),
            ("git -c user.name=x push origin master", p),
            ("git push origin release/1.2", p),
        ],
    );
}

#[test]
fn every_form_of_a_push_to_a_protected_branch_or_a_force_is_denied() {
    let t = dir();
    let p = Some(PUSH);
    check(
        t.path(),
        &[
            ("git push origin HEAD:main", p),
            ("git push origin +feat:main", p),
            ("git push origin feat:refs/heads/main", p),
            ("git push origin :refs/heads/main", p),
            ("git push origin --delete main", p),
            ("git push --force origin feat/x", p),
            ("git push -f origin feat/x", p),
            ("git push -fu origin feat/x", p),
            ("git push --force-with-lease origin feat/x", p),
            ("git push --force-with-lease=main:abc origin feat/x", p),
            ("git push --mirror origin", p),
            ("git push --all origin", p),
            ("git push origin +feat/x", p),
        ],
    );
}

#[test]
fn near_misses_of_the_push_rule_and_the_other_defaults_run() {
    let t = dir();
    check(
        t.path(),
        &[
            ("git push origin feat/x", None),
            ("git push -u origin feat/x", None),
            ("git push", None),
            ("git push origin main-docs", None),
            ("git push origin feat:main-docs", None),
            ("git push origin release", None),
            ("git push origin main:feat/x", None),
            ("git log main", None),
            ("git status", None),
            ("echo git push origin main", None),
            ("grep -rn 'git push origin main' src", None),
            ("gh pr view 7", None),
            ("gh pr list", None),
            ("gh pr comment 7 -b hi", None),
            ("bun run pr:list", None),
            ("bun test", None),
            ("rm foo.txt", None),
            ("ls -la", None),
        ],
    );
}

#[test]
fn destructive_commands_are_held_through_every_wrapper() {
    let t = dir();
    let h = Some(DESTROY);
    check(
        t.path(),
        &[
            ("rm -rf ~", h),
            ("rm -fr /", h),
            ("rm -r -f $HOME", h),
            ("sudo rm -rf ~", h),
            ("sudo -u x rm -rf ~", h),
            ("doas rm -rf ~", h),
            ("env X=1 rm -rf ~", h),
            ("nohup rm -rf ~", h),
            ("time rm -rf ~", h),
            ("command rm -rf ~", h),
            ("exec rm -rf ~", h),
            ("echo ~ | xargs rm -rf", h),
            ("sh -c 'rm -rf ~'", h),
            ("bash -lc \"rm -rf ~\"", h),
            ("echo $(rm -rf ~)", h),
            ("echo `rm -rf ~`", h),
            ("true; rm -rf ~", h),
            ("true && rm -rf ~", h),
            ("false || rm -rf ~", h),
            ("true | rm -rf ~", h),
            ("true\nrm -rf ~", h),
            ("  rm -rf ~", h),
            ("/bin/rm -rf ~", h),
            ("find . -exec rm -rf {} \\;", h),
            ("git reset --hard", h),
            ("git clean -fd", h),
            // Path aware since #1296: a recursive remove of a folder in the work tree is cleanup, not data loss; a path that
            // leaves it, or the tree itself, is held.
            ("rm -rf ./build", None),
            ("rm -rf ./build ../x", h),
            ("rm -rf .", h),
        ],
    );
}

#[test]
fn a_merge_is_held_through_every_wrapper_and_the_api_routes_to_it() {
    let t = dir();
    let m = Some(MERGE);
    check(
        t.path(),
        &[
            ("gh pr merge 7", m),
            ("sudo gh pr merge 7 --squash", m),
            ("env X=1 gh pr merge 7", m),
            ("sh -c 'gh pr merge 7'", m),
            ("true && gh pr merge 7", m),
            ("gh api -X PUT repos/o/r/pulls/7/merge", m),
            ("gh api -XPUT repos/o/r/pulls/7/merge", m),
            ("gh api -X put repos/o/r/pulls/7/merge", m),
            ("gh api --method=PUT repos/o/r/pulls/7/merge", m),
            ("gh api --method=put repos/o/r/pulls/7/merge", m),
            ("gh api --method PUT repos/o/r/pulls/7/merge", m),
            ("gh api repos/o/r/pulls/7/merge -X PUT", m),
            ("gh api -X POST /repos/o/r/pulls/7/merge", m),
            ("gh api repos/o/r/pulls/7/merge -f merge_method=squash", m),
            ("gh api repos/o/r/pulls/7/merge -F merge_method=squash", m),
            (
                "gh api repos/o/r/pulls/7/merge --raw-field merge_method=squash",
                m,
            ),
            (
                "gh api repos/o/r/pulls/7/merge --field=merge_method=squash",
                m,
            ),
            ("gh api repos/o/r/pulls/7/merge --input -", m),
            ("sudo gh api -X PUT repos/o/r/pulls/7/merge", m),
            (
                "gh api graphql -f query='mutation { mergePullRequest(input: {pullRequestId: \"x\"}) { clientMutationId } }'",
                m,
            ),
            (
                "gh api graphql -f query='mutation { enablePullRequestAutoMerge(input: {pullRequestId: \"x\"}) { clientMutationId } }'",
                m,
            ),
            // The path as gh takes it: a query string, a fragment, a leading slash, a full URL.
            (
                "gh api 'repos/o/r/pulls/7/merge?x=1' -f merge_method=squash",
                m,
            ),
            ("gh api 'repos/o/r/pulls/7/merge#frag' -X PUT", m),
            ("gh api /repos/o/r/pulls/7/merge -X PUT", m),
            (
                "gh api https://api.github.com/repos/o/r/pulls/7/merge -X PUT",
                m,
            ),
            (
                "gh api 'https://api.github.com/repos/o/r/pulls/7/merge?x=1' -f a=b",
                m,
            ),
            ("gh api 'repos/o/r/pulls/7/merge?x=1'", None),
            // Attached short flags (pflag): a parameter, so a POST.
            ("gh api repos/o/r/pulls/7/merge -fmerge_method=squash", m),
            ("gh api repos/o/r/pulls/7/merge -Fmerge_method=squash", m),
            // What agents do with `gh api` every day stays unmatched.
            ("gh api repos/o/r/pulls/7/merge", None),
            ("gh api -X GET repos/o/r/pulls/7/merge", None),
            ("gh api -X GET repos/o/r/pulls/7/merge -f x=y", None),
            ("gh api --method=get repos/o/r/pulls/7/merge -f x=y", None),
            ("gh api repos/o/r/issues/7/comments -f body=hi", None),
            ("gh api repos/o/r/pulls/7", None),
            (
                "gh api -X POST repos/o/r/issues/7/comments -f body=hi",
                None,
            ),
            ("gh api repos/o/r/pulls/7/comments -f body=hi", None),
            ("gh api -X PATCH repos/o/r/pulls/7 -f title=x", None),
            ("gh api graphql -f query='query { viewer { login } }'", None),
            ("gh api user", None),
        ],
    );
}

#[test]
fn a_graphql_call_whose_query_comes_from_a_file_is_held_for_a_person() {
    let t = dir();
    let f = Some(FROM_FILE);
    check(
        t.path(),
        &[
            ("gh api graphql -F query=@m.graphql", f),
            ("gh api graphql -f query=@-", f),
            ("gh api graphql -fquery=@m.graphql", f),
            ("gh api graphql --field query=@m.graphql", f),
            ("gh api graphql --input m.json", f),
            ("gh api graphql --input=m.json", f),
            ("sudo gh api graphql -F query=@m.graphql", f),
            // An inline query is read; a read-only one is free.
            ("gh api graphql -f query='query { viewer { login } }'", None),
            ("gh api graphql -X GET -F query=@m.graphql", None),
            ("gh api repos/o/r/issues/7/comments -F body=@note.md", None),
        ],
    );
}

#[test]
fn the_merge_scripts_are_held_for_every_package_runner() {
    let t = dir();
    let b = |runner: &str| Some((format!("default.pr-merge-{runner}"), Effect::Hold));
    for (runner, lines) in [
        (
            "bun",
            vec![
                "bun run pr:merge 7",
                "bun pr:merge 7",
                "sudo sh -c 'bun run pr:merge 7'",
            ],
        ),
        (
            "npm",
            vec![
                "npm run pr:merge 7",
                "npm run-script pr:merge 7",
                "env X=1 npm run pr:merge",
            ],
        ),
        (
            "pnpm",
            vec![
                "pnpm run pr:merge 7",
                "pnpm pr:merge 7",
                "pnpm run -s pr:merge",
            ],
        ),
        (
            "yarn",
            vec![
                "yarn pr:merge 7",
                "yarn run pr:merge 7",
                "xargs yarn run pr:merge",
            ],
        ),
    ] {
        for line in lines {
            let got = verdict_for(t.path(), Origin::Automatic, line);
            assert_eq!(got, b(runner), "{line}");
        }
    }
    for line in [
        "bun run pr:list",
        "pnpm pr:list",
        "yarn run pr:list",
        "npm run pr:list",
    ] {
        assert_eq!(
            verdict_for(t.path(), Origin::Automatic, line),
            None,
            "{line}"
        );
    }
}

#[test]
fn a_package_script_that_pushes_or_merges_is_matched_through_its_body_for_every_runner() {
    let t = dir();
    std::fs::write(
        t.path().join("package.json"),
        r#"{"scripts": {"ship": "gh pr merge 5", "release": "git push origin main", "ok": "echo fine", "chain": "bun run ship"}}"#,
    )
    .unwrap();
    for runner in [
        "bun run", "npm run", "pnpm run", "pnpm", "yarn run", "yarn", "bun",
    ] {
        for (script, want) in [("ship", MERGE), ("release", PUSH), ("chain", MERGE)] {
            let line = format!("{runner} {script}");
            let got = verdict_for(t.path(), Origin::Automatic, &line);
            assert_eq!(got, Some((want.0.to_string(), want.1)), "{line}");
        }
        let line = format!("{runner} ok");
        assert_eq!(
            verdict_for(t.path(), Origin::Automatic, &line),
            None,
            "{line}"
        );
    }
}

#[test]
fn a_git_alias_given_on_the_command_line_is_read_as_what_it_runs() {
    let t = dir();
    check(
        t.path(),
        &[
            ("git -c alias.p=push p origin main", Some(PUSH)),
            ("git -c alias.p='push --force' p origin feat/x", Some(PUSH)),
            ("git -c alias.p='!git push' p origin main", Some(PUSH)),
            ("git -c alias.d='!rm -rf ~' d", Some(DESTROY)),
            ("git -c alias.p=push p origin feat/x", None),
            ("git -c alias.s=status s", None),
        ],
    );
}

#[test]
fn the_owners_own_tasks_are_not_under_the_defaults() {
    let t = dir();
    for line in [
        "git push origin main",
        "rm -rf ~",
        "gh pr merge 7",
        "bun run pr:merge",
    ] {
        assert_eq!(verdict_for(t.path(), Origin::Owner, line), None, "{line}");
    }
    for origin in [Origin::Automatic, Origin::Delegated, Origin::Stranger] {
        assert!(verdict_for(t.path(), origin, "git push origin main").is_some());
    }
}

#[test]
fn only_a_tasks_creator_decides_its_origin() {
    use crate::crew::store::Task;
    // Telegram is the owner's own paired chat (the owner's channel, like Desktop and a paired phone): a task made
    // there carries no origin and reads as the owner's. What a trigger makes is marked where it is made.
    assert_eq!(Task::new("telegram", "x").origin(), Origin::Owner);
    assert_eq!(Task::new("desktop", "x").origin(), Origin::Owner);
    let mut stranger = Task::new("trigger", "x");
    stranger.no_auto = true;
    assert_eq!(stranger.origin(), Origin::Stranger);
    let mut auto = Task::new("trigger", "x");
    auto.started_by = Some(Origin::Automatic);
    assert_eq!(auto.origin(), Origin::Automatic);
}

// How a held call waits is `approvals.json`: the defaults when it says nothing or cannot be read (the live wait is the safe
// side), what it says when it is checked, and never a key of `crew.json`, which a hostd from before it would refuse.
#[test]
fn approvals_defaults_and_what_its_own_file_says() {
    use super::rule::{self, Approvals, Hold};
    let tmp = tempfile::tempdir().unwrap();
    let store = PolicyStore::new(tmp.path());
    let d = store.approvals();
    assert!(d.suspend);
    assert_eq!(d.after.as_secs(), 120);
    assert_eq!(d.expires.as_secs(), 72 * 3600);

    store
        .save_approvals(&Approvals {
            hold: Some(Hold::Live),
            suspend_after_s: Some(0),
            expires_hours: Some(5),
        })
        .unwrap();
    let a = store.approvals();
    assert!(!a.suspend);
    assert_eq!((a.after.as_secs(), a.expires.as_secs()), (0, 5 * 3600));
    assert!(tmp.path().join("crew/policy/approvals.json").exists());
    assert!(
        !tmp.path().join("crew/policy/crew.json").exists(),
        "the crew's policy file is not touched"
    );

    // A file that cannot be used is the defaults, not a guess.
    std::fs::write(
        tmp.path().join("crew/policy/approvals.json"),
        br#"{"expires_hours": 0}"#,
    )
    .unwrap();
    assert_eq!(store.approvals().expires.as_secs(), 72 * 3600);
    // The defaults remove the file.
    store.save_approvals(&Approvals::default()).unwrap();
    assert!(!tmp.path().join("crew/policy/approvals.json").exists());

    for bad in [
        Approvals {
            suspend_after_s: Some(rule::SUSPEND_AFTER_MAX + 1),
            ..Default::default()
        },
        Approvals {
            expires_hours: Some(0),
            ..Default::default()
        },
        Approvals {
            expires_hours: Some(rule::EXPIRES_MAX + 1),
            ..Default::default()
        },
    ] {
        assert!(bad.check().is_err());
    }
}

// M4 of the security review of #962: an agent started from inside a gated engine's call runs its own calls where neither the
// gate nor the tripwire sees them, with the same sign-in. Starting one waits for a person, for every origin, only on the
// engines that are gated; a crewmate on an engine that asks itself starts what it likes.
#[test]
fn starting_another_agent_from_a_gated_engine_is_held_for_every_origin() {
    let t = dir();
    let store = PolicyStore::new(t.path());
    let verdict = |engine: &'static str, origin: Origin, line: &str| {
        let input = json!({ "command": line });
        let call = Call {
            tool: "Bash",
            input: &input,
            work_dir: Some(t.path()),
            no_auto: false,
        };
        let who = Who {
            origin,
            engine,
            crewmate: "c1",
            project: None,
            task: None,
        };
        store.verdict(&who, &call).map(|h| (h.id, h.effect))
    };
    let held = |id: &str| Some((id.to_string(), Effect::Hold));
    for origin in [
        Origin::Owner,
        Origin::Automatic,
        Origin::Delegated,
        Origin::Stranger,
    ] {
        for (line, id) in [
            (
                "codex exec --dangerously-bypass-approvals-and-sandbox 'do it'",
                "default.nested-engine",
            ),
            ("/usr/local/bin/codex exec x", "default.nested-engine"),
            ("opencode run --auto go", "default.nested-engine"),
            ("env X=1 nohup claude -p hi", "default.nested-engine"),
            ("omp -p hi", "default.nested-engine"),
            (
                "npx -y @openai/codex@latest exec x",
                "default.nested-engine",
            ),
            ("bunx opencode-ai run go", "default.nested-engine"),
            (
                "pnpm dlx @anthropic-ai/claude-code -p hi",
                "default.nested-engine",
            ),
            // N2 of the second review: a wrapper that only runs the command after its own options.
            ("env -S 'codex exec x'", "default.nested-engine"),
            (
                "env --split-string='opencode run --auto go'",
                "default.nested-engine",
            ),
            ("flock /tmp/l codex exec x", "default.nested-engine"),
            ("strace -f -o /tmp/t claude -p hi", "default.nested-engine"),
            ("unshare -n codex exec x", "default.nested-engine"),
            // O4 of the final review: a shell line some runners take with `-c`.
            ("npx -c 'codex exec x'", "default.nested-engine"),
            (
                "npm exec -c 'opencode run --auto go'",
                "default.nested-engine",
            ),
            ("watch -n 5 'omp -p hi'", "default.nested-engine"),
        ] {
            assert_eq!(
                verdict("codex", origin, line),
                held(id),
                "{origin:?} {line}"
            );
            assert_eq!(
                verdict("opencode", origin, line),
                held(id),
                "{origin:?} {line}"
            );
        }
        assert_eq!(verdict("codex", origin, "git status"), None, "{origin:?}");
        assert_eq!(verdict("codex", origin, "echo codex"), None, "{origin:?}");
        // An engine that asks itself is not held by it.
        assert_eq!(
            verdict("claude", origin, "codex exec x"),
            None,
            "{origin:?}"
        );
    }
}

// N2 of the second security review of #962: `env -S` and the wrappers that were never unwrapped hid what they ran from every
// default rule. They are read through like `sh -c`, so a shell that reads stdin, a push to main and a nested agent are still seen.
#[test]
fn env_split_string_and_the_other_wrappers_do_not_hide_what_they_run() {
    let t = dir();
    let store = PolicyStore::new(t.path());
    let verdict = |engine: &'static str, line: &str| {
        let input = json!({ "command": line });
        let call = Call {
            tool: "Bash",
            input: &input,
            work_dir: Some(t.path()),
            no_auto: false,
        };
        let who = Who {
            origin: Origin::Owner,
            engine,
            crewmate: "c1",
            project: None,
            task: None,
        };
        store.verdict(&who, &call).map(|h| (h.id, h.effect))
    };
    for line in [
        "env -S 'bash -i'",
        "env --split-string=bash\\ -i",
        "flock /tmp/l sh",
        "nsenter -t 1 -n python3",
        "rlwrap sh",
        "firejail --net=none bash -i",
        "npx -c 'bash -i'",
        "npm exec -c 'python3'",
        "script -q -c bash /dev/null",
        "watch -n 2 'sh'",
    ] {
        assert_eq!(
            verdict("codex", line),
            Some(("default.stdin-interpreter".to_string(), Effect::Hold)),
            "{line}"
        );
    }
    // The push defaults bind an unattended task: the same wrappers do not hide `git push origin main` from them.
    for line in [
        "env -S 'git push origin main'",
        "flock -w 5 /tmp/l git push origin main",
        "strace -f git push origin main",
    ] {
        assert_eq!(
            verdict_for(t.path(), Origin::Automatic, line),
            Some(PUSH.0.to_string()).map(|id| (id, PUSH.1)),
            "{line}"
        );
    }
}

/// The key names the policy and capability files: every URL an older hostd accepted keeps the name it had, so no
/// project's rules stop applying after an update, and a downgrade finds them.
#[test]
fn a_repository_keeps_the_file_name_an_older_hostd_gave_it() {
    for (url, name) in [
        (
            "https://github.com/CodeAtlasDev/AC.git",
            "github.com/codeatlasdev/ac",
        ),
        (
            "git@github.com:codeatlasdev/ac.git",
            "github.com/codeatlasdev/ac",
        ),
        ("https://GitLab.com/Group/Repo/", "gitlab.com/Group/Repo"),
        (
            "https://git.example.com:8443/o/r.git",
            "git.example.com:8443/o/r",
        ),
        ("https://git.example.com:443/o/r", "git.example.com/o/r"),
        ("https://git.example.com/solo.git", "git.example.com/solo"),
        ("https://gitlab.com/g/\u{fc}", "gitlab.com/g/%C3%BC"),
    ] {
        assert_eq!(project_key(url).as_deref(), Some(name), "{url}");
    }
}
