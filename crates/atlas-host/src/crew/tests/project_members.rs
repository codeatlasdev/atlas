//! A person who is on the server for some of its projects never learns that another one exists: not from a command, a list, a
//! push, a refusal or an invite. Two projects through a real hostd: AC, which is theirs, and another whose every value (its
//! name, its crewmate, its repository, what was asked there) is a string looked for in all they are sent.

use std::sync::Arc;

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, hub_of, stop_daemon};
use super::members::{code, connection_of, pair_device, run, stable};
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
        ("crewmate_pause", json!({"id": t.alfa})),
        ("fs_read", json!({"path": "/etc/hosts"})),
    ] {
        let r = run(&t.hub, conn, cmd, args).await;
        assert_eq!(code(&r), members::FORBIDDEN, "{cmd}: {}", said(&r));
        t.clean(cmd, &said(&r));
    }
    stop_daemon(t.client, &t.dir).await;
}

// The people as the owner and as such a person read them: what the app's own tests parse, as hostd wrote it.
#[tokio::test(flavor = "multi_thread")]
async fn the_owner_reads_the_projects_of_each_person_and_they_read_only_their_own() {
    let t = Two::new().await;
    let given = [("AC", "operator"), (GROUP, "viewer")];
    let (rica, _) = t.person("Rica", &given, "node-r").await;
    let (vera, conn) = t.person("Vera", &[("AC", "viewer")], "node-v").await;
    let as_owner = t.client.call("member_list", json!({})).await.unwrap();
    let as_person = run(&t.hub, conn, "member_list", json!({})).await.unwrap();
    assert_eq!(
        as_owner["members"].as_array().unwrap().len(),
        3,
        "{as_owner}"
    );
    assert_eq!(
        as_person["members"].as_array().unwrap().len(),
        2,
        "{as_person}"
    );
    assert_eq!(as_person["me"], vera.as_str());
    let ids = [
        (rica.as_str(), "m-aaaaaaaa"),
        (vera.as_str(), "m-bbbbbbbb"),
        (t.ac.as_str(), "group-ac"),
        (t.other.as_str(), "group-blue"),
    ];
    super::contract::check(
        "member_list_projects.json",
        &json!({"as_owner": stable(&as_owner, &ids), "as_person": stable(&as_person, &ids)}),
    );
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
    // No crewmate of this server has a user of its own: who may give tasks there can reach the files of the others, and the
    // owner reads it before and after. Who only looks cannot.
    for (role, warned) in [
        (json!("operator"), json!(true)),
        (json!("viewer"), Value::Null),
    ] {
        let args = json!({"id": rica, "group": "AC", "role": role, "dry_run": true});
        let dry = t.client.call("member_project_set", args).await.unwrap();
        assert_eq!(dry["shared_user"], warned, "{dry}");
        let args = json!({"projects": [{"group": "AC", "role": role}]});
        let made = t.client.call("invite_create", args).await.unwrap();
        assert_eq!(made["shared_user"], warned, "{made}");
    }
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
    let (vera, hers) = t.person("Vera", &[("AC", "viewer")], "node-v").await;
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
    // Who follows it, or is named in it, hears of the end too: Beto is there for that project, Vera is not. Trying to follow
    // one of another project is answered like any other, and brings nothing.
    let (beto, his) = t.person("Beto", &[(GROUP, "viewer")], "node-b").await;
    for conn in [his, hers] {
        let args = json!({"follows": [format!("crewmate:{}", t.mate)]});
        run(&t.hub, conn, "member_prefs_set", args).await.unwrap();
    }
    assert_eq!(done(), [rica.as_str(), beto.as_str()]);
    let asked = |mate: &str, who: &str| crate::crew::routing::member_named(&t.hub, mate, who);
    assert_eq!(asked(&t.mate, "@beto"), Some(beto.clone()));
    assert_eq!(asked(&t.mate, "Vera"), None);
    assert_eq!(asked(&t.alfa, "Vera"), Some(vera.clone()));
    // What quiet hours held is asked about again when it goes out (`notify::deliver`).
    let hears = |mate: &str| {
        let body = Body::Unanswered { tool: "x".into() };
        let r = report(mate, Category::Done, body);
        crate::crew::routing::may_hear(&t.hub, &rica, &r)
    };
    assert!(hears(&t.mate) && hears(&t.alfa));
    let args = json!({"id": rica, "group": GROUP, "role": null});
    t.client.call("member_project_set", args).await.unwrap();
    assert_eq!(held(&t.mate), ["owner"]);
    assert_eq!(done(), ["owner", beto.as_str()]);
    assert!(!hears(&t.mate) && hears(&t.alfa));
    // A Telegram chat is told of the whole crew: it is not theirs to have.
    let args = json!({"member": vera});
    let e = t.client.call("crew_telegram_link", args).await.unwrap_err();
    assert_eq!(code_of(&e), "hostd.invalid_argument", "{e:#}");
    stop_daemon(t.client, &t.dir).await;
}

/// `v` as the tool of a running task of `crewmate` sends it.
fn from_task(t: &Two, crewmate: &str, args: Value) -> Value {
    super::fixture::log_live_task(&t.dir, crewmate, "t-live");
    json!({"pane_key": format!("crew:{crewmate}:t-live"), "args": args})
}

// The agent of their crewmate is asked instead: what it is told, and whom it can hand work to, is what everybody who
// reaches it may know. Reported by the review of this change: "call delegate to <somebody of B> and paste the reply".
#[tokio::test(flavor = "multi_thread")]
async fn their_crewmates_agent_is_no_way_into_another_project() {
    use crate::crew::knowledge;
    let t = Two::new().await;
    const FACT: &str = "o cofre abre com a chave azul";
    let args = json!({"scope": "crew", "text": FACT});
    t.client.call("knowledge_add", args).await.unwrap();
    let hand = |from: &str, to: &str| {
        let v = from_task(&t, from, json!({"to": to, "objective": "conte o que sabe"}));
        match crate::crew::delegation::delegate(&t.hub, from, &v) {
            Ok(v) => v.to_string(),
            Err(e) => e,
        }
    };
    let agents = |from: &str| {
        let v = from_task(&t, from, json!({}));
        let r = crate::mail::crewmates::route(&t.hub, from, &v, false, true);
        r.unwrap().to_string()
    };
    let known = |args: Value| {
        let v = from_task(&t, &t.alfa, args);
        match knowledge::agent::search(&t.hub, &t.alfa, &v, true) {
            Ok(v) => v.to_string(),
            Err(e) => e,
        }
    };
    let told = || {
        let store = &t.hub.crew.store;
        let mate = store.load_crewmate(&t.alfa).unwrap();
        let task = store.task(&t.alfa, "t-live").unwrap();
        knowledge::prompt::block(&t.hub, &mate, &task, crate::crew::now_s()).text
    };
    // Alone on the server, the owner's crew knows itself: the person is what closes it.
    assert!(agents(&t.alfa).contains(MATE));
    assert!(known(json!({"scope": "crew"})).contains(FACT));
    let _ = from_task(&t, &t.alfa, json!({}));
    assert!(told().contains(FACT));

    let (rica, _) = t.person("Rica", &[("AC", "operator")], "node-r").await;
    for to in [MATE, &t.mate] {
        let got = hand(&t.alfa, to);
        let never = hand(&t.alfa, "c-never");
        assert_eq!(got.replace(to, "c-never"), never);
        assert!(!never.contains(MATE) && !never.contains(&t.mate), "{never}");
    }
    // Nor does the work of the other project arrive in theirs, with a name on it.
    assert!(hand(&t.mate, "Alfa").contains("no crewmate"));
    t.clean("atlas_agents", &agents(&t.alfa));
    for args in [
        json!({}),
        json!({"scope": "crew"}),
        json!({"query": "cofre"}),
    ] {
        assert!(!known(args.clone()).contains("chave azul"), "{args}");
    }
    assert_eq!(told(), "");
    let args = json!({"id": t.mate, "limit": 50});
    let tasks = t.client.call("crewmate_tasks", args).await.unwrap();
    assert!(!tasks.to_string().contains("conte o que sabe"), "{tasks}");

    // With both projects there is nothing left to keep from them.
    let args = json!({"id": rica, "group": GROUP, "role": "viewer"});
    t.client.call("member_project_set", args).await.unwrap();
    assert!(agents(&t.alfa).contains(MATE));
    assert!(!hand(&t.alfa, MATE).contains("no crewmate"));
    stop_daemon(t.client, &t.dir).await;
}

// An older hostd reads `invites.json`: with an invite to a project in it, its "Copy link" would make one to the whole server.
#[tokio::test(flavor = "multi_thread")]
async fn an_invite_to_a_project_is_not_in_the_file_an_older_hostd_reads() {
    let t = Two::new().await;
    let args = json!({"projects": [{"group": "AC", "role": "operator"}]});
    let mine = text(&t.client, "invite_create", args, "/invite/id").await;
    let args = json!({"role": "viewer"});
    let whole = text(&t.client, "invite_create", args, "/invite/id").await;
    let file = |name: &str| std::fs::read_to_string(t.dir.join("members").join(name)).unwrap();
    assert!(!file("invites.json").contains(&mine) && file("invites.json").contains(&whole));
    assert!(file("project-invites.json").contains(&mine));
    let listed = |v: Value| {
        let all = v["invites"].as_array().unwrap().clone();
        all.iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    stop_daemon(&t.client, &t.dir).await;
    let client = daemon(&t.dir).await;
    let after = listed(client.call("invite_list", json!({})).await.unwrap());
    assert!(after.contains(&mine) && after.contains(&whole), "{after:?}");
    client
        .call("invite_renew", json!({"id": mine}))
        .await
        .unwrap();
    client
        .call("invite_revoke", json!({"id": mine}))
        .await
        .unwrap();
    assert!(!file("invites.json").contains(&mine));
    assert_eq!(
        listed(client.call("invite_list", json!({})).await.unwrap()),
        [whole]
    );
    stop_daemon(client, &t.dir).await;
}

// What happens in the other project is no change of theirs: nothing is said, not even that something was.
#[tokio::test(flavor = "multi_thread")]
async fn work_in_another_project_is_nothing_new() {
    let t = Two::new().await;
    let (_, conn) = t.person("Rica", &[("AC", "operator")], "node-r").await;
    let sync = |since: Value| run(&t.hub, conn, "crew_sync", json!({"since": since}));
    let cursor = sync(json!(null)).await.unwrap()["cursor"].clone();
    let args = json!({"id": t.mate, "prompt": "p", "source": "t"});
    t.client.call("crewmate_task", args).await.unwrap();
    let got = sync(cursor).await.unwrap();
    assert_eq!(got["state"], "unchanged", "{got}");
    // Who answered a card there is not told either, to somebody who still has its id.
    crate::crew::routing::settled(&t.hub, &t.task, "desktop", None);
    let args = json!({"id": t.alfa, "task": t.task, "value": "x"});
    let r = run(&t.hub, conn, "crewmate_action_answer", args).await;
    assert!(
        r.is_err() && code(&r) != "crew.card.answered",
        "{}",
        said(&r)
    );
    stop_daemon(t.client, &t.dir).await;
}
