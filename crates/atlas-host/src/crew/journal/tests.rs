//! The journal through the real classifier, writer and store: what class a call is, how the lines fold, what a
//! recovery says about the open ones, and that the file is its own.

use serde_json::{Value, json};

use super::classify::classify;
use super::recovery::{self, Check};
use super::{Class, Journal, Of, State, fold};
use crate::crew::approval::Call;
use crate::crew::policy::rule::{Match, Rule};
use crate::crew::policy::{Effect, Origin, PolicyStore, Who};
use crate::crew::store::{CrewStore, Task};

fn kind(tool: &str, input: Value) -> (Class, Option<&'static str>) {
    let call = Call {
        tool,
        input: &input,
        work_dir: None,
        no_auto: false,
    };
    let k = classify(&call, None);
    (k.class, k.action)
}

fn bash(line: &str) -> (Class, Option<&'static str>) {
    kind("Bash", json!({ "command": line }))
}

const EXT: Class = Class::External;

#[test]
fn the_built_in_list_names_the_calls_that_act_outside_the_work_tree() {
    let rows: &[(&str, Option<&str>)] = &[
        ("git push origin feat/x", Some("git_push")),
        ("git -C sub push", Some("git_push")),
        ("cd app && git push -u origin HEAD", Some("git_push")),
        ("sh -c 'git push origin b'", Some("git_push")),
        ("sudo -u deploy git push", Some("git_push")),
        ("gh pr create --fill", Some("gh_pr_create")),
        ("gh pr merge 7 --squash", Some("gh_pr_merge")),
        ("gh pr comment 7 -b hi", Some("gh_pr_comment")),
        ("gh pr review 7 --approve", Some("gh_pr_comment")),
        ("gh issue comment 3 -b hi", Some("gh_pr_comment")),
        ("gh issue create -t x", Some("gh_issue_create")),
        ("gh release create v1", Some("gh_release_create")),
        ("gh api repos/o/r/issues -f title=x", Some("gh_api_write")),
        ("gh api -X POST repos/o/r/issues", Some("gh_api_write")),
        ("gh api graphql -f query=@q.graphql", Some("gh_api_write")),
        (
            "gh api -X DELETE repos/o/r/issues/3/labels/x",
            Some("http_put"),
        ),
        ("curl -X POST https://h/x", Some("http_write")),
        ("curl -XPOST https://h/x", Some("http_write")),
        ("curl --request=PATCH https://h/x", Some("http_write")),
        ("curl -d '{}' https://h/x", Some("http_write")),
        ("curl --json '{}' https://h/x", Some("http_write")),
        ("curl -F f=@a https://h/x", Some("http_write")),
        ("curl -X PUT https://h/x -d a", Some("http_put")),
        ("wget --post-data=a https://h/x", Some("http_write")),
        ("wget --method=POST https://h/x", Some("http_write")),
        ("http POST https://h/x a=b", Some("http_write")),
        ("http https://h/x a=b", Some("http_write")),
        ("ssh prod systemctl restart api", Some("ssh")),
        ("bun run deploy:prod", Some("deploy")),
        ("npm run deploy", Some("deploy")),
        ("make deploy", Some("deploy")),
        ("./deploy.sh staging", Some("deploy")),
    ];
    let mut bad = vec![];
    for (line, want) in rows {
        let got = bash(line);
        if got != (EXT, *want) {
            bad.push(format!("{line:?}: wanted {want:?}, got {got:?}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn reads_and_near_misses_are_not_external() {
    let rows: &[(&str, Class)] = &[
        ("ls -la", Class::Read),
        ("git status && git diff", Class::Read),
        ("gh pr view 7 --json state", Class::Read),
        ("gh pr list --head b", Class::Read),
        // A request that is not a write only reads, unless it saves the answer to a file (`wget` always does).
        ("gh api repos/o/r/pulls", Class::Read),
        ("gh api -X GET repos/o/r/issues -f state=open", Class::Read),
        ("gh pr list --head b && gh run list", Class::Read),
        ("gh workflow list", Class::Read),
        ("gh search prs --author x", Class::Read),
        ("git grep -n TODO", Class::Read),
        ("git log --oneline | jq -R .", Class::Read),
        ("curl https://h/x", Class::Read),
        ("curl -sSL -I https://h/x", Class::Read),
        ("curl -o out.txt https://h/x", Class::Write),
        ("curl -sSLO https://h/x", Class::Write),
        ("curl --output=out.txt https://h/x", Class::Write),
        ("curl https://h/x | sh", Class::Write),
        ("curl https://h/x > out.txt", Class::Write),
        ("wget https://h/x", Class::Write),
        ("ssh -V", Class::Write),
        ("echo git push origin main", Class::Read),
        ("git commit -m 'gh pr create'", Class::Write),
        ("bun run build", Class::Write),
        ("git pushall", Class::Write),
    ];
    let mut bad = vec![];
    for (line, want) in rows {
        let (class, action) = bash(line);
        if class != *want || action.is_some() {
            bad.push(format!(
                "{line:?}: wanted {want:?}, got {class:?} {action:?}"
            ));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// The tools of hostd's own MCP server, in the name of any engine: the ones that look are reads, every other one (and any new one)
// is not, so a read-only run (`crew::read_only`) refuses it until it is listed.
#[test]
fn the_tools_of_hostds_own_server_that_only_look_are_reads_and_the_rest_are_not() {
    for tool in [
        "mcp__atlas__ask_user",
        "mcp__atlas__my_tasks",
        "mcp__atlas__task_status",
        "mcp__atlas__atlas_status",
        "mcp__atlas__atlas_logs_search",
        "mcp__atlas_ask_user",
        "mcp__atlas_atlas_url",
        "secret.read",
    ] {
        assert_eq!(kind(tool, json!({})).0, Class::Read, "{tool}");
    }
    for tool in [
        "mcp__atlas__gate",
        "mcp__atlas__capture",
        "mcp__atlas__locate",
        "mcp__atlas__set_profile",
        "mcp__atlas__set_ui",
        "mcp__atlas__atlas_start_service",
        "mcp__atlas_atlas_stop_service",
        "mcp__atlas__some_future_tool",
        "mcp__linear__list_issues",
    ] {
        assert_ne!(kind(tool, json!({})).0, Class::Read, "{tool}");
    }
    // `delegate` keeps its own class: it makes work for another crewmate.
    assert_eq!(
        kind("mcp__atlas__delegate", json!({"to": "x", "objective": "y"})),
        (EXT, Some("delegate"))
    );
}

// The read/write boundary of `gh api` and `curl`, in both directions (`crew::read_only` refuses anything that is not a read):
// a body or a method other than GET is external, a saved file is a write, a plain GET is a read, and what the reading does
// not understand is never a read.
#[test]
fn gh_api_and_curl_are_classed_by_what_they_send_and_save_in_both_directions() {
    let rows: &[(&str, Class)] = &[
        // gh api: reads
        ("gh api repos/o/r/pulls", Class::Read),
        ("gh api -X GET repos/o/r/pulls", Class::Read),
        (
            "gh api --method GET repos/o/r/pulls -f state=open",
            Class::Read,
        ),
        (
            "gh api --method=GET repos/o/r/pulls -F per_page=5",
            Class::Read,
        ),
        (
            "gh api --paginate repos/o/r/pulls --jq '.[].number'",
            Class::Read,
        ),
        (
            "gh api graphql -f query='query { viewer { login } }'",
            Class::Read,
        ),
        // gh api: a method or a body is a write
        ("gh api -X POST repos/o/r/issues", Class::External),
        ("gh api --method PATCH repos/o/r/issues/1", Class::External),
        ("gh api -XPUT repos/o/r/x", Class::External),
        ("gh api -X DELETE repos/o/r/x", Class::External),
        ("gh api repos/o/r/issues -f title=x", Class::External),
        ("gh api repos/o/r/issues -F title=x", Class::External),
        ("gh api repos/o/r/issues --field title=x", Class::External),
        (
            "gh api repos/o/r/issues --raw-field title=x",
            Class::External,
        ),
        ("gh api repos/o/r/issues --input body.json", Class::External),
        ("gh api repos/o/r/issues -ftitle=x", Class::External),
        ("gh api graphql -f query='mutation { x }'", Class::External),
        ("gh api graphql -f query=@q.graphql", Class::External),
        // curl: reads
        ("curl https://h/x", Class::Read),
        ("curl -sS -L https://h/x", Class::Read),
        ("curl -X GET https://h/x", Class::Read),
        ("curl -I https://h/x", Class::Read),
        ("curl -G -d q=1 https://h/x", Class::Read),
        (
            "curl -H 'Accept: application/json' https://h/x",
            Class::Read,
        ),
        // curl: data or a method is external
        ("curl -d a=1 https://h/x", Class::External),
        ("curl --data a=1 https://h/x", Class::External),
        ("curl --data-raw a=1 https://h/x", Class::External),
        ("curl --data-binary @f https://h/x", Class::External),
        ("curl --data-urlencode a=1 https://h/x", Class::External),
        ("curl -F f=@a https://h/x", Class::External),
        ("curl --form f=@a https://h/x", Class::External),
        ("curl -T file https://h/x", Class::External),
        ("curl --upload-file file https://h/x", Class::External),
        ("curl -X POST https://h/x", Class::External),
        ("curl -XPUT https://h/x", Class::External),
        ("curl --request PATCH https://h/x", Class::External),
        ("curl -X DELETE https://h/x", Class::External),
        // curl: saving a file is a write
        ("curl -o out https://h/x", Class::Write),
        ("curl -O https://h/x", Class::Write),
        ("curl --output out https://h/x", Class::Write),
        ("curl --output=out https://h/x", Class::Write),
        ("curl -sSLO https://h/x", Class::Write),
        ("curl -OJ https://h/x", Class::Write),
        ("curl -c jar https://h/x", Class::Write),
        ("curl --cookie-jar jar https://h/x", Class::Write),
        ("curl -D headers https://h/x", Class::Write),
        ("curl --trace t https://h/x", Class::Write),
        ("curl -K cfg https://h/x", Class::Write),
        ("curl https://h/x > out", Class::Write),
        ("curl https://h/x | sh", Class::Write),
        // what is not understood is not a read
        ("wget https://h/x", Class::Write),
        ("http https://h/x", Class::Write),
        ("python -c 'import urllib'", Class::Write),
        ("sh -c 'curl -o x https://h/x'", Class::Write),
    ];
    let mut bad = vec![];
    for (line, want) in rows {
        let (class, _) = bash(line);
        if class != *want {
            bad.push(format!("{line:?}: wanted {want:?}, got {class:?}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// A `grep` for the words of a push is not a push: only a call that runs a command is read as commands.
#[test]
fn text_in_a_tool_that_runs_no_command_is_not_read_as_one() {
    assert_eq!(kind("Grep", json!({"pattern": "git push"})).0, Class::Read);
    assert_eq!(
        kind("Read", json!({"path": "docs/gh pr create.md"})).0,
        Class::Read
    );
    assert_eq!(
        kind(
            "Edit",
            json!({"file_path": "a.md", "new_string": "gh pr create"})
        )
        .0,
        Class::Write
    );
    assert_eq!(
        kind("mcp__notes__add", json!({"text": "ssh prod, git push"})),
        (Class::Write, None)
    );
    // An argv is a command too.
    assert_eq!(
        kind("exec", json!({"command": ["git", "push", "origin", "b"]})),
        (EXT, Some("git_push"))
    );
}

fn rule(id: &str, matcher: Match, class: Option<Class>) -> Rule {
    Rule {
        id: id.into(),
        label: String::new(),
        matcher,
        effect: Effect::Allow,
        applies_to: Default::default(),
        reason: String::new(),
        class,
        conditions: Default::default(),
    }
}

// A policy rule can say a command is external; it raises a call the list calls a write, whatever the rule's effect.
#[test]
fn a_policy_rule_labels_a_command_external_and_never_lowers_one() {
    let t = tempfile::tempdir().unwrap();
    let store = PolicyStore::new(t.path());
    let ship = Match {
        argv_prefix: vec!["./ship.sh".into()],
        ..Match::default()
    };
    let push = Match {
        argv_prefix: vec!["git".into(), "push".into()],
        ..Match::default()
    };
    store
        .save(
            &crate::crew::policy::Scope::Crew,
            &crate::crew::policy::rule::File::new(vec![
                rule("owner.ship", ship, Some(Class::External)),
                rule("owner.push-is-read", push, Some(Class::Read)),
            ]),
        )
        .unwrap();
    let who = Who {
        origin: Origin::Owner,
        engine: "claude",
        crewmate: "c1",
        project: None,
        task: None,
    };
    let label = |line: &str| {
        let input = json!({ "command": line });
        let call = Call {
            tool: "Bash",
            input: &input,
            work_dir: None,
            no_auto: false,
        };
        let label = store.label(&who, &call);
        let k = classify(&call, label);
        (label, k.class, k.action)
    };
    assert_eq!(
        label("./ship.sh prod"),
        (Some(Class::External), EXT, Some("label"))
    );
    assert_eq!(label("cargo build"), (None, Class::Write, None));
    // A label never lowers what the list says.
    assert_eq!(
        label("git push origin b"),
        (Some(Class::Read), EXT, Some("git_push"))
    );
}

fn lines(of: &[serde_json::Value]) -> Vec<String> {
    of.iter().map(Value::to_string).collect()
}

fn start(id: &str, class: &str, action: Option<&str>, summary: &str) -> Value {
    json!({"ev": "start", "call_id": id, "tool": "Bash", "class": class, "input_hash": "00",
           "started_at": 1, "action": action, "summary": summary})
}

#[test]
fn a_journal_folds_to_calls_with_their_end_and_skips_what_it_cannot_read() {
    let mut raw = lines(&[
        start("a", "external", Some("gh_pr_create"), "gh pr create"),
        start("b", "write", None, "cargo test"),
        json!({"ev": "end", "call_id": "b", "ended_at": 5, "ok": false, "result_digest": "sha256:ab:3"}),
        // An end whose start was never written, a line of a newer hostd, and a duplicate start.
        json!({"ev": "end", "call_id": "zz", "ended_at": 6}),
        json!({"ev": "from_the_future", "call_id": "a"}),
        start("a", "read", None, "other"),
    ]);
    raw.insert(3, "not json at all".into());
    raw.push(r#"{"ev":"end","call_id":"a","ended"#.into());
    let calls = fold(&raw);
    assert_eq!(
        calls.iter().map(|c| c.call_id.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(calls[0].state(), State::Open);
    assert_eq!(
        calls[0].class,
        Class::External,
        "the first start of an id wins"
    );
    assert_eq!(calls[1].state(), State::Done);
    assert_eq!(calls[1].ok, Some(false));
    assert_eq!(calls[1].result_digest.as_deref(), Some("sha256:ab:3"));
}

fn store() -> (tempfile::TempDir, CrewStore) {
    let t = tempfile::tempdir().unwrap();
    let s = CrewStore::new(t.path());
    (t, s)
}

fn of<'a>(task: &'a Task) -> Of<'a> {
    Of {
        crewmate: "c",
        task: &task.id,
    }
}

fn pr_create() -> super::classify::Kind {
    let call = Call {
        tool: "Bash",
        input: &json!({"command": "gh pr create --head b"}),
        work_dir: None,
        no_auto: false,
    };
    classify(&call, None)
}

#[test]
fn the_writer_pairs_an_end_with_its_start_by_id_else_by_the_newest_call_of_the_tool() {
    let (_t, s) = store();
    let task = Task::new("test", "p");
    s.append_task("c", &task).unwrap();
    let j = Journal::default();
    let k = pr_create();
    let input = json!({"command": "gh pr create --head b"});
    j.start(&s, of(&task), Some("one"), "Bash", &input, &k);
    j.start(&s, of(&task), None, "Bash", &input, &k);
    j.start(
        &s,
        of(&task),
        Some("three"),
        "Read",
        &json!({"path": "a"}),
        &classify(
            &Call {
                tool: "Read",
                input: &json!({"path": "a"}),
                work_dir: None,
                no_auto: false,
            },
            None,
        ),
    );
    // Named: the one it names, whatever is newer. Unnamed: the newest call of that tool.
    j.end(
        &s,
        of(&task),
        Some("one"),
        "Bash",
        Some(true),
        Some("https://x/pull/1"),
    );
    j.end(&s, of(&task), None, "Bash", Some(true), None);
    // An end nobody started is dropped.
    j.end(&s, of(&task), None, "Bash", Some(true), None);

    let calls = super::read(&s, "c", &task.id);
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].state(), State::Done);
    assert!(
        calls[0]
            .result_digest
            .as_deref()
            .unwrap()
            .starts_with("sha256:")
    );
    assert_eq!(calls[1].state(), State::Done);
    assert_eq!(calls[2].call_id, "three");
    assert_eq!(calls[2].state(), State::Open, "a Read end never came");
}

// The input is kept as a hash and the output as a digest, never as text: a journal is not a second copy of what the
// agent saw (and printed).
#[test]
fn the_journal_never_stores_a_tools_input_or_output() {
    let (_t, s) = store();
    let task = Task::new("test", "p");
    s.append_task("c", &task).unwrap();
    let j = Journal::default();
    let input = json!({"file_path": "a.rs", "content": "TOP-SECRET-BODY"});
    let k = classify(
        &Call {
            tool: "Write",
            input: &input,
            work_dir: None,
            no_auto: false,
        },
        None,
    );
    j.start(&s, of(&task), Some("w"), "Write", &input, &k);
    j.end(
        &s,
        of(&task),
        Some("w"),
        "Write",
        Some(true),
        Some("PRINTED-OUTPUT"),
    );
    let file = std::fs::read_to_string(s.journal_path("c", &task.id).unwrap()).unwrap();
    assert!(
        !file.contains("TOP-SECRET-BODY") && !file.contains("PRINTED-OUTPUT"),
        "{file}"
    );
}

// An older hostd rewrites `tasks.jsonl` (compaction, a rollback); the journal is another file and is not touched.
#[test]
fn the_journal_is_not_in_the_task_log_and_survives_its_compaction() {
    let t = tempfile::tempdir().unwrap();
    let s = CrewStore::new(t.path()).with_compact_min(16 * 1024);
    let mut task = Task::new("test", "p");
    s.append_task("c", &task).unwrap();
    let j = Journal::default();
    let k = pr_create();
    j.start(
        &s,
        of(&task),
        Some("a"),
        "Bash",
        &json!({"command": "gh pr create --head b"}),
        &k,
    );
    let before = std::fs::read_to_string(s.journal_path("c", &task.id).unwrap()).unwrap();
    let log = s.tasks_path("c");
    // Write the task until the log was compacted (it only ever shrinks by a compaction).
    let mut peak = 0;
    loop {
        task.prompt = format!("{}x", task.prompt);
        s.append_task("c", &task).unwrap();
        let len = std::fs::metadata(&log).unwrap().len();
        if len < peak {
            break;
        }
        peak = len;
        assert!(peak < 8 * 1024 * 1024, "the log was never compacted");
    }
    // The tasks.jsonl must contain no journal text: they are separate files (review #936 item 8).
    let log_text = std::fs::read_to_string(&log).unwrap();
    assert!(
        !log_text.contains("gh pr create"),
        "tasks.jsonl must not contain journal text after compaction"
    );
    assert!(
        !log_text.contains("gh_pr_create"),
        "tasks.jsonl must not contain journal action names"
    );
    assert_eq!(
        std::fs::read_to_string(s.journal_path("c", &task.id).unwrap()).unwrap(),
        before
    );
    // A new process reads the same calls.
    drop(s);
    let fresh = CrewStore::new(t.path());
    let calls = super::read(&fresh, "c", &task.id);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].state(), State::Open);
}

#[test]
fn a_task_id_that_is_not_a_plain_name_has_no_journal() {
    let (_t, s) = store();
    for bad in ["", "../x", "a/b", "a b", ".."] {
        assert!(s.journal_path("c", bad).is_none(), "{bad:?}");
        assert!(s.append_journal("c", bad, &["x"], false, false).is_err());
    }
}

// Reads stop being kept past the size cap; an external call is always kept, it is what recovery needs.
#[test]
fn past_the_size_cap_only_external_calls_are_still_recorded() {
    let (_t, s) = store();
    let task = Task::new("test", "p");
    s.append_task("c", &task).unwrap();
    let path = s.journal_path("c", &task.id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        vec![b'\n'; super::super::store::journal::SOFT_MAX_BYTES as usize],
    )
    .unwrap();
    let j = Journal::default();
    let read = classify(
        &Call {
            tool: "Read",
            input: &json!({"path": "a"}),
            work_dir: None,
            no_auto: false,
        },
        None,
    );
    j.start(
        &s,
        of(&task),
        Some("r"),
        "Read",
        &json!({"path": "a"}),
        &read,
    );
    j.start(
        &s,
        of(&task),
        Some("e"),
        "Bash",
        &json!({"command": "gh pr create"}),
        &pr_create(),
    );
    let ids: Vec<_> = super::read(&s, "c", &task.id)
        .into_iter()
        .map(|c| c.call_id)
        .collect();
    assert_eq!(ids, ["e"]);
}

fn open_call(id: &str, action: &str, summary: &str) -> super::Call {
    fold(&lines(&[start(id, "external", Some(action), summary)])).remove(0)
}

#[test]
fn recovery_says_how_to_check_each_kind_of_call_and_parks_only_the_unchecked_ones() {
    let calls = vec![
        open_call("a", "gh_pr_create", "gh pr create --head crew/x"),
        open_call("b", "git_push", "git push origin crew/x"),
        open_call("c", "gh_api_write", "gh api -X POST repos/o/r/issues"),
        open_call("d", "http_write", "curl -d a https://h/x"),
        open_call("e", "http_put", "curl -X PUT https://h/x"),
    ];
    let open = recovery::open(&calls);
    assert_eq!(open.len(), 5);
    let parked: Vec<_> = recovery::parked(&open)
        .iter()
        .map(|c| c.call_id.clone())
        .collect();
    assert_eq!(parked, ["c", "d"]);
    assert!(matches!(recovery::check_of("gh_pr_create"), Check::Look(_)));
    assert_eq!(recovery::check_of("label"), Check::Unknown);

    let note = recovery::note(&calls[..2], false, &Default::default());
    assert!(note.contains("Outcome unknown"), "{note}");
    assert!(
        note.contains("`gh pr create --head crew/x`: check first"),
        "{note}"
    );
    assert!(
        note.contains("gh pr list --head"),
        "the way to check a pull request: {note}"
    );
    assert!(note.contains("git push origin crew/x"), "{note}");
    assert!(
        !note.contains("Already done"),
        "a session knows what it did: {note}"
    );
}

#[test]
fn a_run_from_scratch_is_told_what_already_happened_and_what_the_owner_decided() {
    let mut raw = lines(&[
        start(
            "a",
            "external",
            Some("gh_pr_create"),
            "gh pr create --head b",
        ),
        json!({"ev": "end", "call_id": "a", "ended_at": 3, "ok": true}),
        start(
            "f",
            "external",
            Some("gh_pr_comment"),
            "gh pr comment 7 -b x",
        ),
        json!({"ev": "end", "call_id": "f", "ended_at": 4, "ok": false}),
        start(
            "c",
            "external",
            Some("gh_api_write"),
            "gh api -X POST repos/o/r/issues",
        ),
        json!({"ev": "settle", "call_id": "c", "at": 9, "outcome": "happened"}),
        start("n", "external", Some("ssh"), "ssh prod restart"),
        json!({"ev": "settle", "call_id": "n", "at": 9, "outcome": "not_happened"}),
        start("w", "write", None, "cargo test"),
    ]);
    raw.push("garbage".into());
    let calls = fold(&raw);
    let note = recovery::note(&calls, true, &Default::default());
    assert!(note.contains("Already done"), "{note}");
    assert!(note.contains("`gh pr create --head b`"), "{note}");
    assert!(
        !note.contains("gh pr comment 7"),
        "a failed call did not happen: {note}"
    );
    assert!(
        note.contains("`gh api -X POST repos/o/r/issues`: the owner confirmed that it did happen"),
        "{note}"
    );
    assert!(
        note.contains("`ssh prod restart`: the owner confirmed that it did not happen"),
        "{note}"
    );
    assert!(
        !note.contains("cargo test"),
        "a write is not external: {note}"
    );
    // A call with nothing external to say gives no note at all.
    assert_eq!(
        recovery::note(
            &fold(&lines(&[start("w", "write", None, "x")])),
            true,
            &Default::default()
        ),
        ""
    );
}

// Told once: after the agent was told to check, a second restart does not list the call again, and the owner's
// answer is not asked twice (the call is no longer open).
#[test]
fn a_call_the_agent_was_told_about_or_the_owner_answered_is_not_open_any_more() {
    let (_t, s) = store();
    let task = Task::new("test", "p");
    s.append_task("c", &task).unwrap();
    let j = Journal::default();
    j.start(
        &s,
        of(&task),
        Some("a"),
        "Bash",
        &json!({"command": "gh pr create"}),
        &pr_create(),
    );
    assert_eq!(recovery::open(&super::read(&s, "c", &task.id)).len(), 1);
    j.settle(&s, of(&task), &["a"], super::CHECKED);
    let calls = super::read(&s, "c", &task.id);
    assert!(recovery::open(&calls).is_empty());
    assert_eq!(calls[0].state(), State::Settled("checked".into()));
    // A session continues without being told again, a run from scratch is.
    assert_eq!(recovery::note(&calls, false, &Default::default()), "");
    assert!(recovery::note(&calls, true, &Default::default()).contains("Outcome unknown"));
}

// item 1: codex item ids repeat across turns (item_0, item_1 per exec process). After turn 1 ends item_0
// (a Bash call), turn 2 uses item_0 again for an external gh api POST that crashes. fold() must start a NEW
// call for the second item_0 instead of treating the new start as a duplicate of the already-ended one.
#[test]
fn a_duplicate_id_whose_earlier_occurrence_ended_starts_a_new_call() {
    let raw = lines(&[
        // turn 1: item_0 ends (bash ls)
        json!({"ev":"start","call_id":"item_0","tool":"Bash","class":"write","input_hash":"aa","started_at":1}),
        json!({"ev":"end","call_id":"item_0","ended_at":2,"ok":true}),
        // turn 2: item_0 again, now an external gh api POST that crashes — no end line
        json!({"ev":"start","call_id":"item_0","tool":"Bash","class":"external","input_hash":"bb","started_at":3,"action":"gh_api_write","summary":"gh api -X POST repos/o/r"}),
    ]);
    let calls = fold(&raw);
    assert_eq!(
        calls.len(),
        2,
        "two distinct calls despite same id: {calls:?}"
    );
    assert_eq!(
        calls[0].state(),
        State::Done,
        "first occurrence ended: {calls:?}"
    );
    assert_eq!(
        calls[1].state(),
        State::Open,
        "second occurrence is uncertain: {calls:?}"
    );
    assert_eq!(
        calls[1].class,
        Class::External,
        "second is external: {calls:?}"
    );
}

// item 1 (settled variant): a duplicate id whose earlier occurrence was settled also starts a new call.
#[test]
fn a_duplicate_id_whose_earlier_occurrence_was_settled_starts_a_new_call() {
    let raw = lines(&[
        json!({"ev":"start","call_id":"item_0","tool":"Bash","class":"external","input_hash":"aa","started_at":1,"action":"gh_pr_create","summary":"gh pr create"}),
        json!({"ev":"settle","call_id":"item_0","at":2,"outcome":"checked"}),
        // same id used again in the next turn
        json!({"ev":"start","call_id":"item_0","tool":"Bash","class":"external","input_hash":"cc","started_at":3,"action":"gh_api_write","summary":"gh api -X POST"}),
    ]);
    let calls = fold(&raw);
    assert_eq!(calls.len(), 2, "new call despite duplicate id: {calls:?}");
    assert_eq!(
        calls[0].state(),
        State::Settled("checked".into()),
        "first is settled: {calls:?}"
    );
    assert_eq!(
        calls[1].state(),
        State::Open,
        "second is uncertain: {calls:?}"
    );
}

// item 1 (still-open variant): a duplicate start while the first call is still open stays one call, as before.
#[test]
fn a_duplicate_id_while_the_first_call_is_still_open_stays_one_call() {
    let raw = lines(&[
        json!({"ev":"start","call_id":"item_0","tool":"Bash","class":"external","input_hash":"aa","started_at":1}),
        // same id arrives again before an end (a post arriving after a restart through finished): stays one call
        json!({"ev":"start","call_id":"item_0","tool":"Bash","class":"external","input_hash":"aa","started_at":2}),
    ]);
    let calls = fold(&raw);
    assert_eq!(calls.len(), 1, "still one call: {calls:?}");
    assert_eq!(calls[0].state(), State::Open);
}

// item 3: a read-only gh api graphql call (inline query, no mutation keyword) must not park the task.
#[test]
fn a_read_only_graphql_query_is_not_external() {
    let rows: &[(&str, Class)] = &[
        // inline query without mutation → read
        (
            "gh api graphql -f query='query { viewer { login } }'",
            Class::Read,
        ),
        (
            "gh api graphql -f query='{ repository(name: \"r\") { id } }'",
            Class::Read,
        ),
        // mutation → external
        (
            "gh api graphql -f query='mutation { createIssue(input:{}) { issue { id } } }'",
            Class::External,
        ),
        // query from @file → external (UnreadableGraphql, cannot read it)
        ("gh api graphql -f query=@q.graphql", Class::External),
        // query from stdin / --input → external
        ("gh api graphql --input q.graphql", Class::External),
        // non-graphql gh api with body → external
        ("gh api repos/o/r/issues -f title=x", Class::External),
    ];
    let mut bad = vec![];
    for (line, want) in rows {
        let (class, _action) = bash(line);
        if class != *want {
            bad.push(format!("{line:?}: wanted {want:?}, got {class:?}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// item 5: Journal::find must NOT fall back to tool name when an id was given but did not match.
#[test]
fn find_does_not_fall_back_to_tool_name_when_id_was_given_but_did_not_match() {
    let (_t, s) = store();
    let task = Task::new("test", "p");
    s.append_task("c", &task).unwrap();
    let j = Journal::default();
    // Start two Bash calls: "one" and "two".
    let k = pr_create();
    let input = json!({"command": "gh pr create"});
    j.start(&s, of(&task), Some("one"), "Bash", &input, &k);
    j.start(&s, of(&task), Some("two"), "Bash", &input, &k);
    // End with a *wrong* id but the correct tool name.
    j.end(&s, of(&task), Some("wrong-id"), "Bash", Some(true), None);
    // "wrong-id" did not match; fallback must NOT fire when id was given.
    // Both calls should still be open.
    let calls = super::read(&s, "c", &task.id);
    assert_eq!(
        calls.iter().filter(|c| c.ended_at.is_none()).count(),
        2,
        "both calls still open: neither should have been closed by an unmatched named end: {calls:?}"
    );
}

// item 7: gh workflow run and gh run rerun are external with no known check.
#[test]
fn gh_workflow_run_and_gh_run_rerun_are_external_no_check() {
    let rows: &[(&str, &str)] = &[
        ("gh workflow run ci.yml", "gh_workflow_dispatch"),
        ("gh run rerun 12345", "gh_run_rerun"),
    ];
    let mut bad = vec![];
    for (line, want_action) in rows {
        let (class, action) = bash(line);
        if class != Class::External {
            bad.push(format!("{line:?}: expected External, got {class:?}"));
        }
        if action != Some(want_action) {
            bad.push(format!(
                "{line:?}: expected action {:?}, got {action:?}",
                want_action
            ));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// item 7: curl -G -d is a GET (read-only), not a POST.
#[test]
fn curl_with_get_flag_and_data_is_a_read() {
    assert_eq!(
        bash("curl -G -d 'q=hello' https://api.example.com/search").0,
        Class::Read,
        "curl -G makes data into URL query params: it is a GET, not a write"
    );
}

// item 7: npx deploy and bunx wrangler deploy are external.
#[test]
fn npx_and_bunx_deploy_are_external() {
    let rows: &[(&str, Class)] = &[
        ("npx wrangler deploy", Class::External),
        ("bunx wrangler deploy", Class::External),
        ("pnpm dlx wrangler deploy", Class::External),
    ];
    let mut bad = vec![];
    for (line, want) in rows {
        let (class, _action) = bash(line);
        if class != *want {
            bad.push(format!("{line:?}: wanted {want:?}, got {class:?}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// A `delegate` call makes a task for another crewmate; after a restart that cut it off the agent is told to look at what it
// delegated (`my_tasks`) before it delegates again, and the owner is not asked: the agent can check.
#[test]
fn a_delegate_call_is_external_and_the_resume_prompt_says_to_check_what_was_delegated() {
    let args = json!({"to": "Reviewer", "objective": "review PR 7"});
    for tool in ["delegate", "mcp__atlas__delegate", "atlas_delegate"] {
        assert_eq!(
            kind(tool, args.clone()),
            (Class::External, Some("delegate")),
            "{tool}"
        );
    }
    // Near misses: another tool, a tool that only ends in the word, a delegate with no objective.
    assert_eq!(kind("my_tasks", json!({})).0, Class::Write);
    assert_ne!(kind("redelegate", args.clone()).1, Some("delegate"));
    assert_ne!(kind("delegate", json!({"to": "x"})).1, Some("delegate"));

    let open = open_call("d", "delegate", "delegate to Reviewer: review PR 7");
    assert!(matches!(recovery::check_of("delegate"), Check::Look(_)));
    assert!(recovery::parked(&[&open]).is_empty());
    let note = recovery::note(&[open], false, &Default::default());
    assert!(note.contains("delegate to Reviewer: review PR 7"), "{note}");
    assert!(note.contains("my_tasks"), "{note}");
}
