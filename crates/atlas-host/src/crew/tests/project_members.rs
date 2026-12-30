//! A person who is on the server for some of its projects never learns that another one exists: not from a command, a list, a
//! push, a refusal or an invite. Two projects through a real hostd: AC, which is theirs, and another whose every value (its
//! name, its crewmate, its repository, what was asked there) is a string looked for in all they are sent.

use std::sync::Arc;

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, hub_of, stop_daemon};
use super::members::{code, connection_of, pair_device, run};
use super::permissions::code_of;
use crate::HostClient;
use crate::crew::members;
use crate::protocol::Failure;
use crate::server::Hub;

const GROUP: &str = "Cofre Azul";
const MATE: &str = "Sentinela";
const REPO: &str = "https://github.com/acme/cofre-azul";
const PROMPT: &str = "trocar a fechadura do cofre";

/// AC with Alfa, and the other project with its crewmate. Both crewmates are paused, so a task sent to one waits in its
/// queue and no engine runs.
struct Two {
    client: HostClient,
    hub: Arc<Hub>,
    ac: String,
    alfa: String,
    other: String,
    mate: String,
    /// A task of the other project.
    task: String,
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
}

async fn text(client: &HostClient, cmd: &str, args: Value, at: &str) -> String {
    let v = client.call(cmd, args).await.unwrap();
    v.pointer(at).unwrap().as_str().unwrap().to_string()
}

impl Two {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let client = daemon(&dir).await;
        let hub = hub_of(&dir).await;
        let group = |name: &'static str, repos: Vec<&'static str>| {
            let args = json!({"name": name, "projects": repos});
            text(&client, "group_create", args, "/id")
        };
        let ac = group("AC", vec!["https://github.com/acme/ac"]).await;
        let other = group(GROUP, vec![REPO]).await;
        let mut ids = vec![];
        for (name, group) in [("Alfa", &ac), (MATE, &other)] {
            let id = create_crewmate(&client, name).await;
            for (cmd, args) in [
                ("crewmate_pause", json!({"id": id})),
                ("crewmate_set_group", json!({"id": id, "group": group})),
            ] {
                client.call(cmd, args).await.unwrap();
            }
            ids.push(id);
        }
        let mate = ids.pop().unwrap();
        let alfa = ids.pop().unwrap();
        let args = json!({"id": mate, "prompt": PROMPT, "source": "t"});
        let task = text(&client, "crewmate_task", args, "/task/id").await;
        Self {
            client,
            hub,
            ac,
            alfa,
            other,
            mate,
            task,
            _tmp: tmp,
            dir,
        }
    }

    /// A person with `projects` (`[(group, role)]`) and a device: their id and a connection of it.
    async fn person(&self, name: &str, projects: &[(&str, &str)], node: &str) -> (String, u64) {
        let given: Vec<Value> = projects
            .iter()
            .map(|(g, r)| json!({"group": g, "role": r}))
            .collect();
        let args = json!({"name": name, "projects": given});
        let id = text(&self.client, "member_add", args, "/member/id").await;
        pair_device(&self.hub, node, name);
        self.client
            .call("member_assign", json!({"id": id, "node_id": node}))
            .await
            .unwrap();
        (id, connection_of(&self.hub, node))
    }

    /// Nothing of the other project is in `v`.
    fn clean(&self, what: &str, v: &str) {
        for secret in [
            GROUP,
            MATE,
            REPO,
            PROMPT,
            &self.other,
            &self.mate,
            &self.task,
        ] {
            assert!(!v.contains(secret), "{what} says {secret:?}: {v}");
        }
    }
}

fn said(r: &Result<Value, Failure>) -> String {
    match r {
        Ok(v) => v.to_string(),
        Err(Failure::Coded(c)) => format!("{} {c}", c.code),
        Err(Failure::Text(t)) => t.clone(),
    }
}

/// Every command about one crewmate, with `id` as the crewmate.
fn about(id: &str) -> Vec<(&'static str, Value)> {
    let pane = format!("crew:{id}:t1");
    vec![
        ("crewmate_tasks", json!({"id": id, "limit": 5})),
        (
            "crewmate_attachment",
            json!({"id": id, "task": "t1", "name": "a.png", "offset": 0}),
        ),
        (
            "crewmate_attachment_put",
            json!({"id": id, "upload": "upload-0001", "seq": 0, "data_b64": "", "last": false}),
        ),
        ("crewmate_memory", json!({"id": id, "archive": false})),
        ("crewmate_usage", json!({"id": id})),
        ("crewmate_resources", json!({"id": id})),
        ("crew_run_since", json!({"id": id, "task": "t1", "seq": 0})),
        ("crew_text_since", json!({"id": id, "task": "t1"})),
        (
            "crew_presence_set",
            json!({"crewmate_id": id, "typing": false}),
        ),
        (
            "crewmate_task",
            json!({"id": id, "prompt": "p", "source": "t"}),
        ),
        ("crewmate_cancel", json!({"id": id, "task": "t1"})),
        ("crew_attention_dismiss", json!({"id": id, "task": "t1"})),
        (
            "crew_task_unblock",
            json!({"id": id, "task": "t1", "skip": false}),
        ),
        ("crewmate_notify_again", json!({"id": id, "task": "t1"})),
        ("crewmate_trigger_run", json!({"id": id, "trigger": "x"})),
        (
            "crewmate_answer",
            json!({"id": id, "ask_id": "a1", "text": "y"}),
        ),
        (
            "crewmate_action_answer",
            json!({"id": id, "task": "t1", "value": "y"}),
        ),
        ("crewmate_set_approval", json!({"id": id, "mode": "ask"})),
        (
            "agent_approve",
            json!({"pane": pane, "req": "r1", "allow": true}),
        ),
        ("agent_approval_input", json!({"pane": pane, "req": "r1"})),
        ("agent_tree", json!({"pane": pane})),
        ("agent_history", json!({"pane": pane, "limit": 5})),
    ]
}

// A crewmate of another project is answered exactly as one that never existed, by every command that takes one; so is the
// project. With a crewmate of theirs the same commands get past the gate.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_of_another_project_is_answered_as_one_that_does_not_exist() {
    let t = Two::new().await;
    let (_, conn) = t.person("Rica", &[("AC", "operator")], "node-r").await;

    for ((cmd, theirs), (_, unknown)) in about(&t.mate).into_iter().zip(about("c-never")) {
        let got = said(&run(&t.hub, conn, cmd, theirs).await);
        let never = said(&run(&t.hub, conn, cmd, unknown).await);
        assert_eq!(got.replace(&t.mate, "c-never"), never, "{cmd}");
        assert!(got.contains("not found"), "{cmd}: {got}");
    }
    for (cmd, args) in about(&t.alfa) {
        let got = said(&run(&t.hub, conn, cmd, args).await);
        let gate = format!("crewmate {} not found", t.alfa);
        assert!(
            !got.contains(&gate) && !got.contains(members::FORBIDDEN),
            "{cmd} of their own crewmate: {got}"
        );
    }

    for (cmd, args) in [
        ("group_instructions", json!({"id": "GROUP"})),
        (
            "crew_send",
            json!({"group": "GROUP", "prompt": "p", "source": "t"}),
        ),
    ] {
        let with = |id: &str| serde_json::from_str(&args.to_string().replace("GROUP", id)).unwrap();
        let got = said(&run(&t.hub, conn, cmd, with(&t.other)).await);
        let never = said(&run(&t.hub, conn, cmd, with("g-never")).await);
        assert_eq!(got.replace(&t.other, "g-never"), never, "{cmd}");
        assert!(got.starts_with("crew.group.not_found"), "{cmd}: {got}");
        let own = said(&run(&t.hub, conn, cmd, with(&t.ac)).await);
        assert!(!own.starts_with("crew.group.not_found"), "{cmd}: {own}");
    }
    // The gate let nothing through to the other project.
    let args = json!({"id": t.mate, "limit": 50});
    let tasks = t.client.call("crewmate_tasks", args).await.unwrap();
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1, "{tasks}");
    stop_daemon(t.client, &t.dir).await;
}

// Every list is cut to their projects, and what is about the whole server is refused, saying so.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_holds_only_their_projects_and_the_server_itself_is_refused() {
    let t = Two::new().await;
    // Somebody else on the server, a crewmate in no project and a chat open in the other one.
    t.client
        .call("member_add", json!({"name": "Vizinho", "role": "viewer"}))
        .await
        .unwrap();
    let loose = create_crewmate(&t.client, "Avulso").await;
    t.client
        .call(
            "crewmate_task",
            json!({"id": t.alfa, "prompt": "arrumar o login", "source": "t"}),
        )
        .await
        .unwrap();
    let (_, conn) = t.person("Rica", &[("AC", "operator")], "node-r").await;
    let (_, vera) = t
        .person("Vera", &[("AC", "viewer"), (GROUP, "viewer")], "node-v")
        .await;
    run(
        &t.hub,
        vera,
        "crew_presence_set",
        json!({"crewmate_id": t.mate, "typing": true}),
    )
    .await
    .unwrap();

    for (cmd, args, holds) in [
        ("info", json!({}), "\"version\""),
        ("crewmate_list", json!({}), "Alfa"),
        ("group_list", json!({}), "\"AC\""),
        ("crew_attention", json!({}), "entries"),
        ("crew_sync", json!({}), "snapshot"),
        ("crew_presence", json!({}), "rooms"),
        ("crew_prs_ready", json!({}), "prs"),
        ("member_list", json!({}), "Rica"),
        ("member_prefs", json!({}), "Rica"),
    ] {
        let got = run(&t.hub, conn, cmd, args).await.unwrap().to_string();
        t.clean(cmd, &got);
        assert!(got.contains(holds), "{cmd}: {got}");
        for name in ["Vizinho", "Vera", "Avulso", &loose] {
            assert!(!got.contains(name), "{cmd} says {name:?}: {got}");
        }
    }
    // The same lists for somebody of both hold both: what cuts is the project, not the command.
    let both = run(&t.hub, vera, "crewmate_list", json!({})).await.unwrap();
    assert_eq!(both["crewmates"].as_array().unwrap().len(), 2, "{both}");

    for (cmd, args) in [
        ("crew_audit", json!({})),
        ("crewmate_audit", json!({"id": t.alfa})),
        ("crewmate_secrets", json!({"id": t.alfa})),
        ("group_secrets", json!({"id": t.ac})),
        ("crewmate_usage", json!({})),
        ("crew_policy_get", json!({"scope": "crew"})),
        ("capability_list", json!({})),
        ("knowledge_list", json!({})),
        ("crew_digest_get", json!({})),
        ("crew_settings_get", json!({})),
        ("crew_resources_get", json!({})),
        ("crew_plan_usage", json!({})),
        ("engine_limits", json!({})),
        ("crew_toolchain_status", json!({})),
        ("agent_status_all", json!({})),
        ("agents_overview", json!({})),
        ("agent_history", json!({"pane": "pty-1", "limit": 5})),
        ("pty_list", json!({})),
        ("project_list", json!({})),
        ("crew_send", json!({"prompt": "p", "source": "t"})),
        ("member_prefs_set", json!({"follows": ["crewmate:x"]})),
        ("crewmate_pause", json!({"id": t.alfa})),
        ("fs_read", json!({"path": "/etc/hosts"})),
    ] {
        let r = run(&t.hub, conn, cmd, args).await;
        assert_eq!(code(&r), members::FORBIDDEN, "{cmd}: {}", said(&r));
        t.clean(cmd, &said(&r));
    }
    stop_daemon(t.client, &t.dir).await;
}

// The role is the one of the crewmate's project, whatever they are in another.
#[tokio::test(flavor = "multi_thread")]
async fn the_role_is_the_one_they_have_in_the_crewmates_project() {
    let t = Two::new().await;
    let given = [("AC", "viewer"), (GROUP, "operator")];
    let (id, conn) = t.person("Rica", &given, "node-r").await;
    let task = |mate: &str| json!({"id": mate, "prompt": "p", "source": "t"});
    let send = |mate: &str| run(&t.hub, conn, "crewmate_task", task(mate));

    let r = send(&t.alfa).await;
    let Err(Failure::Coded(c)) = &r else {
        panic!("a viewer sent a task: {r:?}")
    };
    assert_eq!(
        (c.code, &c.args["role"]),
        (members::FORBIDDEN, &json!("viewer"))
    );
    send(&t.mate).await.unwrap();
    // Raised in one, taken out of the other: the next request is decided by it.
    for (group, role) in [("AC", json!("operator")), (GROUP, Value::Null)] {
        let args = json!({"id": id, "group": group, "role": role});
        t.client.call("member_project_set", args).await.unwrap();
    }
    send(&t.alfa).await.unwrap();
    assert!(said(&send(&t.mate).await).contains("not found"));
    // A held call's input is pushed to who may answer it there, and to nobody else.
    let held = |mate: &str| {
        json!({"ev": "agent_approval", "pane_key": format!("crew:{mate}:t1"), "req": "r"})
            .to_string()
    };
    let approve = crate::mobile::Scope::Approve;
    assert!(members::push_allowed(
        &t.hub,
        "node-r",
        approve,
        &held(&t.alfa)
    ));
    assert!(!members::push_allowed(
        &t.hub,
        "node-r",
        approve,
        &held(&t.mate)
    ));
    stop_daemon(t.client, &t.dir).await;
}

// A real phone, connected while both projects work: it is pushed what happens in its own and not one line of the other.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_is_pushed_nothing_of_another_project() {
    use crate::mobile::tests::{Phone, pair_start};
    let t = Two::new().await;
    let info = pair_start(&t.client).await;
    let mut phone = Phone::dial(&info).await;
    phone
        .call(
            "pair",
            json!({"code": info["code"], "name": "Rica's phone"}),
        )
        .await
        .unwrap();
    let node = text(&t.client, "mobile_devices", json!({}), "/devices/0/node_id").await;
    let given = json!([{"group": "AC", "role": "operator"}]);
    let args = json!({"name": "Rica", "projects": given});
    let rica = text(&t.client, "member_add", args, "/member/id").await;
    let args = json!({"id": rica, "node_id": node});
    t.client.call("member_assign", args).await.unwrap();
    let caps = json!({"caps": ["crew_run_events", "crew_stream", "crew_sync"]});
    let wants = phone.call("push_wants", caps).await.unwrap();
    assert_eq!(wants["ok"], true, "{wants}");

    // The same things happen in the other project, then in theirs. The owner's own client sees all of it.
    let mut owner = t.client.events();
    for (mate, group) in [(&t.mate, &t.other), (&t.alfa, &t.ac)] {
        for (cmd, args) in [
            (
                "crewmate_task",
                json!({"id": mate, "prompt": PROMPT, "source": "t"}),
            ),
            (
                "crewmate_update",
                json!({"id": mate, "role": "outro papel"}),
            ),
            ("group_update", json!({"id": group, "max_agents": 1})),
            (
                "knowledge_add",
                json!({"scope": "crew", "text": "o cofre abre com a chave azul"}),
            ),
        ] {
            t.client.call(cmd, args).await.unwrap();
        }
        let live = format!("crew:{mate}:t9");
        for line in [
            json!({"ev": "agent_status", "pane_key": live, "state": "working"}),
            json!({"ev": "agent_session", "pane": live, "rev": "1"}),
            json!({"ev": "crew_run", "crewmate_id": mate, "task_id": "t9", "seq": 1, "event": {}}),
            json!({"ev": "crew_text", "crewmate_id": mate, "task_id": "t9", "text": "x"}),
            json!({"ev": "agent_approval", "pane_key": live, "req": "r9", "tool_input": {"command": "ls"}}),
        ] {
            t.hub.broadcast(line.to_string());
        }
    }
    let own = |v: &Value| v["ev"] == "agent_approval" && v.to_string().contains(&t.alfa);
    let got = phone.pushes_until(20_000, own).await;
    assert!(
        got.last().is_some_and(own),
        "their own work is pushed: {got:?}"
    );
    for v in &got {
        // What was asked is the same text in both, so here it is the ids and names that tell them apart.
        let line = v.to_string();
        for secret in [GROUP, MATE, REPO, &t.other, &t.mate, "knowledge_changed"] {
            assert!(!line.contains(secret), "pushed {secret:?}: {line}");
        }
    }
    for ev in [
        "crewmate_task",
        "crewmate_updated",
        "group_changed",
        "agent_status",
        "crew_run",
        "crew_text",
    ] {
        assert!(got.iter().any(|v| v["ev"] == ev), "no {ev}: {got:?}");
    }
    let mut seen = String::new();
    while let Ok(ev) = owner.try_recv() {
        seen.push_str(&ev.to_string());
    }
    assert!(seen.contains(&t.mate) && seen.contains(&t.other), "{seen}");

    // Given the other project, their connection is closed: coming back, no cursor they hold is good and they read both.
    let args = json!({"id": rica, "group": GROUP, "role": "viewer"});
    let conn = connection_of(&t.hub, &node);
    let cursor = run(&t.hub, conn, "crew_sync", json!({})).await.unwrap()["cursor"].clone();
    t.client.call("member_project_set", args).await.unwrap();
    assert!(
        phone.call("crewmate_list", json!({})).await.is_none(),
        "still connected"
    );
    let again = run(&t.hub, conn, "crew_sync", json!({"since": cursor}))
        .await
        .unwrap();
    assert_eq!(again["state"], "snapshot", "{again}");
    stop_daemon(t.client, &t.dir).await;
}

// `crew_sync` of a person of one project: a change of the other is no line of it, and a crewmate that left theirs is not
// said to be anywhere else.
#[tokio::test(flavor = "multi_thread")]
async fn what_changed_is_told_only_of_their_projects() {
    let t = Two::new().await;
    let (_, conn) = t.person("Rica", &[("AC", "viewer")], "node-r").await;
    let sync = |since: Value, watch: Value| {
        run(
            &t.hub,
            conn,
            "crew_sync",
            json!({"since": since, "watch": watch}),
        )
    };
    let cursor = sync(json!(null), json!([])).await.unwrap()["cursor"].clone();
    for mate in [&t.mate, &t.alfa] {
        let args = json!({"id": mate, "prompt": "p", "source": "t"});
        t.client.call("crewmate_task", args).await.unwrap();
    }
    let got = sync(cursor.clone(), json!([t.mate, t.alfa])).await.unwrap();
    assert_eq!(got["state"], "delta", "{got}");
    assert_eq!(got["crewmates"][0]["id"], t.alfa.as_str(), "{got}");
    assert_eq!(got["tasks"][0]["crewmate_id"], t.alfa.as_str(), "{got}");
    t.clean("crew_sync", &got.to_string());

    let args = json!({"id": t.alfa, "group": t.other});
    t.client.call("crewmate_set_group", args).await.unwrap();
    let left = sync(got["cursor"].clone(), json!([])).await.unwrap();
    assert_eq!(left["state"], "snapshot", "{left}");
    t.clean("crew_sync", &left.to_string());
    let list = run(&t.hub, conn, "crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"], json!([]), "{list}");
    stop_daemon(t.client, &t.dir).await;
}

// Taking the last project away, or deleting it, takes the person and their devices off the server; a dry run only says so.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_project_taken_away_removes_the_person() {
    let t = Two::new().await;
    let (rica, conn) = t.person("Rica", &[("AC", "operator")], "node-r").await;
    let out = |dry: bool| {
        let args = json!({"id": rica, "group": "AC", "role": null, "dry_run": dry});
        t.client.call("member_project_set", args)
    };
    let dry = out(true).await.unwrap();
    assert_eq!(dry["removes_member"], true, "{dry}");
    run(&t.hub, conn, "crewmate_list", json!({})).await.unwrap();
    // Only what they have can be taken, and nobody of the whole server is narrowed by it.
    let args = json!({"id": rica, "group": GROUP, "role": null});
    let e = t.client.call("member_project_set", args).await.unwrap_err();
    assert_eq!(code_of(&e), "crew.group.not_found");
    let args = json!({"name": "Ana", "role": "viewer"});
    let ana = text(&t.client, "member_add", args, "/member/id").await;
    for (id, extra) in [(&ana, "member_project_set"), (&rica, "member_set")] {
        let args = json!({"id": id, "group": "AC", "role": "viewer"});
        let e = t.client.call(extra, args).await.unwrap_err();
        assert_eq!(code_of(&e), "hostd.invalid_argument", "{extra}: {e:#}");
    }

    let gone = out(false).await.unwrap();
    assert_eq!(
        (&gone["removed"], &gone["devices"]),
        (&json!(rica), &json!(["node-r"]))
    );
    let r = run(&t.hub, conn, "crewmate_list", json!({})).await;
    assert_eq!(code(&r), members::UNKNOWN, "{}", said(&r));

    // A project that is deleted: the one who was there alone goes, the other keeps what is left.
    let args = json!({"name": "Breve", "projects": []});
    let brief = text(&t.client, "group_create", args, "/id").await;
    t.person("Beto", &[(&brief, "viewer")], "node-b").await;
    let (caio, _) = t
        .person("Caio", &[(&brief, "operator"), ("AC", "viewer")], "node-c")
        .await;
    t.client
        .call("group_delete", json!({"id": brief}))
        .await
        .unwrap();
    let list = t.client.call("member_list", json!({})).await.unwrap();
    let names: Vec<&str> = list["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["name"].as_str())
        .collect();
    assert_eq!(names, ["Owner", "Ana", "Caio"], "{list}");
    let caio = list["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == caio.as_str())
        .unwrap();
    assert_eq!(
        caio["projects"],
        json!([{"group": t.ac, "name": "AC", "role": "viewer"}])
    );
    assert_eq!(
        caio["role"], "viewer",
        "their devices hold no more than what is left"
    );
    stop_daemon(t.client, &t.dir).await;
}

// Going back to a hostd from before this, or a file that was damaged or edited, never makes more of the person than was
// given: `members.json`, all an older hostd reads, does not name them.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_of_some_projects_is_never_read_as_one_of_the_whole_server() {
    let t = Two::new().await;
    let (rica, _) = t.person("Rica", &[("AC", "operator")], "node-r").await;
    let args = json!({"name": "Ana", "role": "viewer"});
    let ana = text(&t.client, "member_add", args, "/member/id").await;
    let dir = t.dir.join("members");
    let whole = std::fs::read_to_string(dir.join("members.json")).unwrap();
    assert!(whole.contains(&ana) && !whole.contains(&rica), "{whole}");
    let file = dir.join("project-members.json");
    let mine = std::fs::read_to_string(&file).unwrap();
    // Both ways to say who, or neither, is no person at all.
    for args in [
        json!({"name": "X"}),
        json!({"name": "X", "role": "viewer", "projects": [{"group": "AC", "role": "viewer"}]}),
        json!({"name": "X", "projects": [{"group": "AC", "role": "owner"}]}),
        json!({"name": "X", "projects": [{"group": "AC", "role": "viewer"}, {"group": t.ac, "role": "operator"}]}),
    ] {
        let e = t.client.call("member_add", args.clone()).await.unwrap_err();
        assert_eq!(code_of(&e), "hostd.invalid_argument", "{args}: {e:#}");
    }

    // The hub before is not the one asked below, whatever still holds it: each is read from the damaged file.
    let forget = |dir: &std::path::Path| {
        let mut hubs = crate::crew::hub::TEST_HUBS.lock();
        hubs.retain(|(d, _)| d != dir);
    };
    let Two {
        client, dir, _tmp, ..
    } = t;
    stop_daemon(client, &dir).await;
    forget(&dir);
    let mut edited: Value = serde_json::from_str(&mine).unwrap();
    edited["members"][0]["projects"] = json!([]);
    let mut owner: Value = serde_json::from_str(&mine).unwrap();
    owner["members"][0]["projects"][0]["role"] = json!("owner");
    owner["members"][0]["role"] = json!("owner");
    for damaged in ["{ torn".to_string(), edited.to_string(), owner.to_string()] {
        std::fs::write(&file, &damaged).unwrap();
        let client = daemon(&dir).await;
        let hub = hub_of(&dir).await;
        let conn = connection_of(&hub, "node-r");
        let r = run(&hub, conn, "crewmate_list", json!({})).await;
        assert_eq!(code(&r), members::UNKNOWN, "{damaged}: {}", said(&r));
        if damaged.starts_with("{ torn") {
            let args = json!({"name": "X", "projects": [{"group": "AC", "role": "viewer"}]});
            let e = client.call("member_add", args).await.unwrap_err();
            assert!(format!("{e:#}").contains("cannot be read"), "{e:#}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), damaged);
        }
        stop_daemon(client, &dir).await;
        forget(&dir);
    }
}

// What waits for a decision is offered to who may answer it in that project, and a result to who made the task while the
// project is still theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_and_a_result_go_to_the_people_of_that_project_only() {
    use crate::crew::notify::policy::Settings;
    use crate::crew::notify::{Body, Category, Report};
    let t = Two::new().await;
    let (rica, conn) = t
        .person("Rica", &[("AC", "operator"), (GROUP, "operator")], "node-r")
        .await;
    let (vera, _) = t.person("Vera", &[("AC", "viewer")], "node-v").await;
    let args = json!({"id": t.mate, "prompt": "p", "source": "t"});
    let sent = run(&t.hub, conn, "crewmate_task", args).await.unwrap();
    let report = |mate: &str, category: Category, body: Body| Report {
        category,
        task_id: sent["task"]["id"].as_str().unwrap().into(),
        crewmate_id: mate.into(),
        crewmate: "x".into(),
        title: String::new(),
        decision_required: false,
        key: "k".into(),
        body,
        addressed: None,
    };
    let to = |r: &Report| crate::crew::routing::route(&t.hub, &Settings::default(), r).to;
    let held = |mate: &str| {
        let body = Body::Approval {
            tool: "Bash".into(),
            input: json!({}),
            omitted: None,
            req: "r".into(),
            action_hash: String::new(),
        };
        to(&report(mate, Category::NeedsYou, body))
    };
    let done = || {
        let body = Body::Outcome {
            result: Some("ok".into()),
            error: None,
            ended: None,
            read_only: None,
        };
        to(&report(&t.mate, Category::Done, body))
    };
    assert_eq!(held(&t.alfa), ["owner", rica.as_str()]);
    assert_eq!(done(), [rica.as_str()]);
    let args = json!({"id": rica, "group": GROUP, "role": null});
    t.client.call("member_project_set", args).await.unwrap();
    assert_eq!(held(&t.mate), ["owner"]);
    assert_eq!(done(), ["owner"]);
    // A Telegram chat is told of the whole crew: it is not theirs to have.
    let args = json!({"member": vera});
    let e = t.client.call("crew_telegram_link", args).await.unwrap_err();
    assert_eq!(code_of(&e), "hostd.invalid_argument", "{e:#}");
    stop_daemon(t.client, &t.dir).await;
}
