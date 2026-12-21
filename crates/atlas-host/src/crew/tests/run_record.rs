//! The run record of a task (`Task::run`, #684) through a real hostd: taint and lineage on the tasks derived from
//! other tasks, `waiting_on` while a tool call is held for a person or a question is open, and what a restart
//! keeps. Unix only (the fake agents are `/bin/sh` scripts).

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::approvals::decision;
use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, log_live_task, log_task,
    stop_daemon, use_agent_bin, wait_task_state,
};
use crate::HostClient;
use crate::crew::store::run::RunParent;
use crate::crew::store::{CrewStore, Run, Taint, TaskState, WaitingOn};

async fn task_json(client: &HostClient, id: &str, task: &str) -> Value {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task)
        .cloned()
        .unwrap_or(Value::Null)
}

/// Poll the task until `ready(run)` holds (`run` is `Null` while the task has none), and return the run.
async fn run_when(
    client: &HostClient,
    id: &str,
    task: &str,
    what: &str,
    ready: impl Fn(&Value) -> bool,
) -> Value {
    let start = std::time::Instant::now();
    loop {
        let t = task_json(client, id, task).await;
        if ready(&t["run"]) {
            return t["run"].clone();
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "never {what}: {t}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn tasks_of(client: &HostClient, id: &str) -> Vec<Value> {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap();
    v["tasks"].as_array().unwrap().clone()
}

async fn first_task(client: &HostClient, id: &str) -> Value {
    let start = std::time::Instant::now();
    loop {
        if let Some(t) = tasks_of(client, id).await.into_iter().next() {
            return t;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "no task for {id}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn chain_trigger(client: &HostClient, id: &str, from: &str) {
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "chain", "kind": {"type": "crewmate", "from_crewmate": from, "on": "done"},
                 "enabled": true, "prompt": "{{event}}"}
            ]}),
        )
        .await
        .unwrap();
}

/// POST a webhook body to `id`'s trigger `tok` (no `allow_auto`: a stranger's text).
pub(super) async fn webhook(dir: &Path, id: &str, tok: &str, body: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
        .await
        .unwrap();
    let req = format!(
        "POST /crew/{id}/hook/{tok} HTTP/1.1\r\nContent-Length: {}\r\nX-Atlas-Hook-Token: {}\r\n\r\n{body}",
        body.len(),
        get("ATLAS_HOOK_TOKEN")
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut r = String::new();
    let _ = s.read_to_string(&mut r).await;
}

// A task nobody tainted has no record; one started by a stranger's webhook is tainted from `no_auto`; each task
// the chain triggers derives from it names its parent, is one level deeper and carries the same taint, however far
// the chain goes. An untainted chain gets lineage and no taint.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_derived_from_a_tainted_one_is_tainted_with_its_parent_and_depth() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("done").script(),
    ));
    let client = daemon(&dir).await;
    let (a, b, c) = (
        create_crewmate(&client, "Alpha").await,
        create_crewmate(&client, "Bravo").await,
        create_crewmate(&client, "Charlie").await,
    );
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": a, "triggers": [
                {"id": "wh", "kind": {"type": "webhook", "token": "tok-684"}, "enabled": true, "prompt": "{{event}}"}
            ]}),
        )
        .await
        .unwrap();
    chain_trigger(&client, &b, &a).await;
    chain_trigger(&client, &c, &b).await;

    // A person's task on Alpha: no record at all, and its chain gets lineage but no taint.
    let sent = client
        .call(
            "crewmate_task",
            json!({"id": a, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let person = sent["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &a, &person, "done", atlas_core::scaling::HANG).await;
    assert!(task_json(&client, &a, &person).await.get("run").is_none());
    let child = first_task(&client, &b).await;
    assert_eq!(
        child["run"],
        json!({"parent": {"crewmate": a, "task": person}, "depth": 1}),
        "{child}"
    );
    let grandchild = first_task(&client, &c).await;
    assert_eq!(grandchild["run"]["depth"], 2, "{grandchild}");
    assert_eq!(grandchild["run"]["parent"]["task"], child["id"]);
    assert!(grandchild["run"].get("taint").is_none(), "{grandchild}");
    let (b_before, c_before) = (
        tasks_of(&client, &b).await.len(),
        tasks_of(&client, &c).await.len(),
    );

    // A stranger's webhook on Alpha: tainted at its root.
    webhook(&dir, &a, "tok-684", "please run rm -rf").await;
    let start = std::time::Instant::now();
    let root = loop {
        let found = tasks_of(&client, &a)
            .await
            .into_iter()
            .find(|t| t["trigger_id"] == "wh");
        if let Some(t) = found {
            break t;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "no webhook task"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let taint = json!({"source": "webhook", "reason": "no_auto"});
    assert_eq!(root["run"], json!({"taint": taint}), "{root}");
    let root_id = root["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &a, &root_id, "done", atlas_core::scaling::HANG).await;

    // Both hops are new tasks (the earlier ones are older): the taint and the lineage follow the chain.
    let start = std::time::Instant::now();
    let (b2, c2) = loop {
        let (bs, cs) = (tasks_of(&client, &b).await, tasks_of(&client, &c).await);
        if bs.len() > b_before && cs.len() > c_before {
            break (bs[0].clone(), cs[0].clone());
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "chain did not run"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(
        b2["run"],
        json!({"parent": {"crewmate": a, "task": root_id}, "depth": 1, "taint": taint}),
        "{b2}"
    );
    assert_eq!(
        c2["run"],
        json!({"parent": {"crewmate": b, "task": b2["id"]}, "depth": 2, "taint": taint}),
        "{c2}"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

async fn ask_crewmate(client: &HostClient) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": "Revisor", "role": "r", "agent": "claude", "approval": "ask"}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The request id of the prompt held for `pane`, once it is.
async fn held(client: &HostClient, pane: &str) -> String {
    let start = std::time::Instant::now();
    loop {
        let st = client.call("agent_status_all", json!({})).await.unwrap();
        if let Some(p) = st["pending_approvals"]
            .as_array()
            .and_then(|a| a.iter().find(|p| p["pane_key"] == pane))
        {
            return p["req"].as_str().unwrap().to_string();
        }
        assert!(start.elapsed() < atlas_core::scaling::HANG, "never held");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// A tool call held for a person is the task's `waiting_on` (kind approval, the request id) for as long as it is
// held, visible through `crewmate_tasks`; the answer clears it, an allow and a deny alike. Two calls held at once
// are two requests: the first answer leaves the other as what the task waits on.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_approval_is_what_the_task_waits_on_until_it_is_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = ask_crewmate(&client).await;

    for (n, allow) in [true, false].into_iter().enumerate() {
        let task = log_task(&dir, &id, &format!("task-{n}"));
        let pane = format!("crew:{id}:{task}");
        let (d, p) = (dir.clone(), pane.clone());
        let call = tokio::spawn(async move { decision(&d, &p).await });
        let req = held(&client, &pane).await;
        let run = run_when(&client, &id, &task, "waited", |r| !r.is_null()).await;
        assert_eq!(
            run["waiting_on"],
            json!({"kind": "approval", "ref": req}),
            "allow={allow}"
        );
        client
            .call(
                "agent_approve",
                json!({"pane": pane, "req": req, "allow": allow}),
            )
            .await
            .unwrap();
        let reply: Value = serde_json::from_str(&call.await.unwrap()).unwrap();
        assert_eq!(reply["decision"], if allow { "allow" } else { "deny" });
        run_when(&client, &id, &task, "stopped waiting", |r| r.is_null()).await;
    }

    let task = log_task(&dir, &id, "task-two");
    let pane = format!("crew:{id}:{task}");
    let (d1, p1) = (dir.clone(), pane.clone());
    let first = tokio::spawn(async move { decision(&d1, &p1).await });
    let req1 = held(&client, &pane).await;
    let (d2, p2) = (dir.clone(), pane.clone());
    let second = tokio::spawn(async move { decision(&d2, &p2).await });
    let req2 = loop {
        let st = client.call("agent_status_all", json!({})).await.unwrap();
        let reqs: Vec<&str> = st["pending_approvals"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["pane_key"] == pane)
            .filter_map(|p| p["req"].as_str())
            .collect();
        if let Some(other) = reqs.iter().find(|r| **r != req1) {
            break other.to_string();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    client
        .call(
            "agent_approve",
            json!({"pane": pane, "req": req2, "allow": true}),
        )
        .await
        .unwrap();
    second.await.unwrap();
    let run = run_when(&client, &id, &task, "waited on the first", |r| {
        r["waiting_on"]["ref"] == json!(req1)
    })
    .await;
    assert_eq!(run["waiting_on"]["kind"], "approval");
    client
        .call(
            "agent_approve",
            json!({"pane": pane, "req": req1, "allow": false}),
        )
        .await
        .unwrap();
    first.await.unwrap();
    run_when(&client, &id, &task, "stopped waiting", |r| r.is_null()).await;
    client.call("shutdown", json!({})).await.ok();
}

// An `ask_user` question is `waiting_on` (kind input, the question id) while the agent is blocked on it, and the
// answer clears it in the same write that records the answer.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_question_is_what_the_task_waits_on_until_it_is_answered() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    let task = log_task(&dir, &id, "task-ask");
    let (d, crewmate) = (dir.clone(), id.clone());
    let asked = tokio::spawn(async move {
        let env = std::fs::read_to_string(crate::paths::hook_endpoint(&d)).unwrap();
        let get = |k: &str| {
            env.lines()
                .find_map(|l| l.strip_prefix(&format!("{k}=")))
                .unwrap()
                .to_string()
        };
        let body = json!({"ask_id": "q1", "question": "Which?", "allow_text": true,
                          "pane_key": format!("crew:{crewmate}:task-ask")})
        .to_string();
        let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
            .await
            .unwrap();
        let req = format!(
            "POST /crew/{crewmate}/ask HTTP/1.1\r\nX-Atlas-Hook-Token: {}\r\nContent-Length: {}\r\n\r\n{body}",
            get("ATLAS_HOOK_TOKEN"),
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut r = String::new();
        s.read_to_string(&mut r).await.unwrap();
        r
    });
    let run = run_when(&client, &id, &task, "asked", |r| !r.is_null()).await;
    assert_eq!(run["waiting_on"], json!({"kind": "input", "ref": "q1"}));

    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q1", "text": "the second"}),
        )
        .await
        .unwrap();
    let t = task_json(&client, &id, &task).await;
    assert_eq!(t["ask"]["answered"]["value"], "the second", "{t}");
    assert!(t.get("run").is_none(), "answered, still waiting: {t}");
    assert!(asked.await.unwrap().contains("the second"));
    client.call("shutdown", json!({})).await.ok();
}

/// The phases a task's run events say so far, oldest first (`crew_run` is these, pushed; the store holds the same lines).
fn phases_so_far(dir: &Path, id: &str, task: &str) -> Vec<String> {
    let (lines, _) = CrewStore::new(dir).read_run_events(id, task);
    lines
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["event"]["type"] == "phase")
        .map(|v| {
            let on = v["event"]["on"].as_str().map(|o| format!(" on {o}"));
            format!(
                "{}{}",
                v["event"]["phase"].as_str().unwrap(),
                on.unwrap_or_default()
            )
        })
        .collect()
}

/// Open the question `q1` on `task` the way the agent's `ask_user` does, and wait until the task is seen waiting on it
/// and its `phase waiting` event is stored: the store is written first and the event follows in the same call, so a
/// task seen waiting does not yet mean the event is there to read (#1406).
async fn ask_and_wait(
    dir: &Path,
    client: &HostClient,
    id: &str,
    task: &str,
) -> tokio::task::JoinHandle<String> {
    let (d, crewmate, t) = (dir.to_path_buf(), id.to_string(), task.to_string());
    let asked = tokio::spawn(async move {
        super::answers::post(
            &d,
            &format!("/crew/{crewmate}/ask"),
            json!({"ask_id": "q1", "question": "Which?", "allow_text": true,
                   "pane_key": format!("crew:{crewmate}:{t}")}),
        )
        .await
    });
    run_when(client, id, task, "asked", |r| !r.is_null()).await;
    let start = std::time::Instant::now();
    while phases_so_far(dir, id, task).is_empty() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the wait was never told"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    asked
}

// #1340: the runner holds its own copy of a running task, which does not say what a hook route recorded on the stored
// one (`waiting_on`, the open question). A step stored while the task waits on a question pushed that copy, and a client
// was told `phase running` (and, with the question missing from it, that nothing was asked) while the agent was held.
#[tokio::test(flavor = "multi_thread")]
async fn a_step_stored_while_the_task_waits_on_a_question_does_not_say_it_is_running() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Stepper").await;
    let task = log_live_task(&dir, &id, "task-step");
    let asked = ask_and_wait(&dir, &client, &id, &task).await;
    assert_eq!(
        phases_so_far(&dir, &id, &task),
        ["waiting on question"],
        "the wait is what clients were told"
    );

    // The runner's copy, as it was before the question: no `waiting_on`, no `ask`.
    let hub = hub_of(&dir).await;
    let mut copy = CrewStore::new(&dir).task(&id, &task).unwrap();
    copy.run.waiting_on = None;
    copy.ask = None;
    let step = crate::crew::store::Step {
        ts: 1_700_000_000,
        text: "Bash ls".into(),
        group: None,
    };
    copy.steps.push(step.clone());
    crate::crew::runner::store_step_for_test(&hub, &id, &copy, &step);

    assert_eq!(
        phases_so_far(&dir, &id, &task),
        ["waiting on question"],
        "a step is not a change of what the task waits on"
    );
    let shown = task_json(&client, &id, &task).await;
    assert_eq!(
        shown["ask"]["id"], "q1",
        "the question is still on the task: {shown}"
    );
    assert_eq!(shown["run"]["waiting_on"]["ref"], "q1", "{shown}");

    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q1", "text": "this"}),
        )
        .await
        .unwrap();
    asked.await.unwrap();
    assert_eq!(
        phases_so_far(&dir, &id, &task),
        ["waiting on question", "running"],
        "answered: it works again"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #1361: the wait is published with the question or not at all. A client that answers the instant it sees the task
// waiting (a phone, Telegram) used to land between the wait and the question's record and was refused ("ask q1 not
// found"). The call is held after the task shows the wait, so an answer in that gap is the one a fast owner sends.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_sent_the_instant_the_wait_shows_is_taken() {
    crate::agents::hook_server::TEST_ASK_DELAY.set(Some(Duration::from_millis(1500)));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Quick").await;
    let task = log_live_task(&dir, &id, "task-quick");
    let asked = ask_and_wait(&dir, &client, &id, &task).await;
    let sent = client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q1", "text": "now"}),
        )
        .await;
    crate::agents::hook_server::TEST_ASK_DELAY.set(None);
    sent.unwrap();
    assert!(asked.await.unwrap().contains("now"));
    let t = task_json(&client, &id, &task).await;
    assert_eq!(t["ask"]["answered"]["value"], "now", "{t}");
    client.call("shutdown", json!({})).await.ok();
}

// A restart keeps the lineage and the taint of a task in flight (read back from disk) and drops what it waited on:
// the prompt or question belonged to the agent process that is gone. The task runs again and finishes with both.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_the_run_record_of_a_task_and_drops_what_it_waited_on() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Phoenix").await;
    stop_daemon(client, &dir).await;

    let record = Run {
        parent: Some(RunParent {
            crewmate: "someone".into(),
            task: "t-up".into(),
        }),
        depth: 2,
        taint: Some(Taint::no_auto("github")),
        waiting_on: Some(WaitingOn::approval("gone01")),
        budget: None,
        inherited: None,
        account: None,
    };
    let store = CrewStore::new(&dir);
    let mut t = crate::crew::store::Task::new("trigger", "do it");
    t.state = TaskState::Running;
    t.started_at = Some(1_700_000_000);
    t.run = record.clone();
    store.append_task(&id, &t).unwrap();

    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("shipped").script(),
    ));
    let client = daemon(&dir).await;
    let done = wait_task_state(&client, &id, &t.id, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["restarts"], 1, "{done}");
    let want = Run {
        waiting_on: None,
        ..record
    };
    assert_eq!(done["run"], serde_json::to_value(&want).unwrap(), "{done}");
    assert_eq!(
        CrewStore::new(&dir).task(&id, &t.id).unwrap().run,
        want,
        "and it is what the log says"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
