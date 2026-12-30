//! Crewmates and the agents of the person's computer are one directory (`mail::crewmates`): a real hostd that hosts
//! crewmates, a terminal of the person's with an agent in it, and a fake crewmate agent that calls the crewmate's two
//! tools as the MCP server does.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::fixture::{
    Hooks, daemon, fake_agent, hub_of, lock_agent_bin, log_live_task, start, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::server::ServeOpts;

const HANG: Duration = atlas_core::scaling::HANG;

struct Rig {
    tmp: tempfile::TempDir,
    /// The person's app: hostd takes what it says as the person's.
    me: HostClient,
    client: HostClient,
    _lock: tokio::sync::MutexGuard<'static, ()>,
    /// The person's terminal: its program outlives hostd, so the test ends it.
    terminal: u32,
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::runner::set_test_agent_bin(None);
        atlas_core::sys::force_kill(self.terminal);
    }
}

fn repo(dir: &Path, remote: &str) {
    std::fs::create_dir_all(dir).unwrap();
    for args in [&["init", "-q"][..], &["remote", "add", "origin", remote]] {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(ok.success(), "{args:?}");
    }
}

impl Rig {
    /// The person's `claude` works in `shop` (terminal `a`), with `cart.css` and a `.env` changed. The crewmate
    /// agent asks `atlas_agents`, tries to write to `shop/claude`, and answers.
    async fn new() -> Self {
        Self::on(false).await
    }

    /// On the crew server of [`Rig::new`], or (`own`) on the person's own computer, asked to host crewmates.
    async fn on(own: bool) -> Self {
        let lock = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("log");
        std::fs::create_dir_all(&log).unwrap();
        let l = log.display();
        let call = |tool: &str, args: &str, out: &str| {
            format!(
                "curl -sS -D {l}/{out}.head -X POST \"http://127.0.0.1:${{ATLAS_HOOK_PORT}}/crew/$(echo \"${{ATLAS_PANE_KEY}}\" | cut -d: -f2)/{tool}\" \
                 -H \"X-Atlas-Hook-Token: ${{ATLAS_HOOK_TOKEN}}\" -H 'Content-Type: application/json' \
                 -d \"{{\\\"pane_key\\\":\\\"${{ATLAS_PANE_KEY}}\\\",\\\"args\\\":{args}}}\" > {l}/{out} 2> {l}/{out}.err; echo $? > {l}/{out}.rc"
            )
        };
        let script = Hooks::new()
            .shell(&format!("printf %s \"$ATLAS_HOOK_TOKEN\" > {l}/token"))
            .shell(&call("atlas_agents", "{}", "seen"))
            .shell(&call(
                "atlas_agent_send",
                r#"{\"to\":\"shop/claude\",\"text\":\"I will edit cart.css\"}"#,
                "sent",
            ))
            .shell(&call(
                "atlas_agent_send",
                r#"{\"to\":\"Ana\",\"text\":\"do it for me\"}"#,
                "to-mate",
            ))
            .done("your claude has cart.css open")
            .script_after(&format!("printf '%s\\n' \"$@\" > {l}/prompt"));
        use_agent_bin(&fake_agent(tmp.path(), "claude", &script));

        let shop = tmp.path().join("shop");
        repo(&shop, "git@github.com:codeatlasdev/shop.git");
        repo(
            &tmp.path().join("other"),
            "https://github.com/codeatlasdev/other",
        );
        std::fs::write(shop.join("cart.css"), "a{}").unwrap();
        std::fs::write(shop.join(".env"), "KEY=1").unwrap();

        let dir = tmp.path().join("hostd");
        let client = if own {
            let opts = ServeOpts {
                mobile_loopback: true,
                ..Default::default()
            };
            let client = start(&dir, opts).await;
            client.call("crew_host_start", json!({})).await.unwrap();
            client
        } else {
            daemon(&dir).await
        };
        let me = HostClient::connect_dir(&dir, "desktop").await.unwrap();
        let made = me
            .call(
            "pty_create",
            json!({"cwd": shop, "argv": ["/bin/sh", "-c", "sleep 600"], "scope": {"pane_key": "a"}}),
        )
        .await
        .unwrap();
        let list = me.call("pty_list", json!({})).await.unwrap();
        let terminal = list["ptys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pty"] == made["pty"])
            .and_then(|p| p["pid"].as_u64())
            .unwrap_or_else(|| panic!("{list}")) as u32;
        let rig = Self {
            tmp,
            me,
            client,
            _lock: lock,
            terminal,
        };
        rig.says(json!({"event": "session_start", "session_id": "s", "cwd": shop}));
        rig.says(
            json!({"event": "user_prompt_submit", "session_id": "s", "prompt": "WORDS-OF-MINE"}),
        );
        rig
    }

    /// hostd's hook endpoint: its port and the global token.
    fn endpoint(&self) -> (u16, String) {
        let file = crate::paths::hook_endpoint(&self.tmp.path().join("hostd"));
        let env = std::fs::read_to_string(file).unwrap();
        let get = |k: &str| {
            env.lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                .unwrap()
                .to_string()
        };
        (
            get("ATLAS_HOOK_PORT").parse().unwrap(),
            get("ATLAS_HOOK_TOKEN"),
        )
    }

    /// A `POST` to the hook server with `token`: the whole answer.
    fn post(&self, token: &str, route: &str, body: &Value) -> String {
        use std::io::{Read, Write};
        let body = body.to_string();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.endpoint().0)).unwrap();
        write!(
            s,
            "POST {route} HTTP/1.1\r\nHost: x\r\nX-Atlas-Hook-Token: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        reply
    }

    /// A hook of the person's agent.
    fn says(&self, payload: Value) {
        let body = json!({"pane_key": "a", "payload": payload});
        let reply = self.post(&self.endpoint().1, "/hook/claude", &body);
        assert!(reply.starts_with("HTTP/1.1 2"), "{reply}");
    }

    async fn rui(&self, project: &str) -> String {
        let project = json!({"kind": "path", "path": self.tmp.path().join(project)});
        self.client
            .call(
                "crewmate_create",
                json!({"name": "Rui", "role": "r", "agent": "claude", "approval": "auto", "project": project}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.tmp.path().join("log").join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap_or_default()
    }

    /// Run a task of `source` and answer what the crewmate saw.
    async fn task(&self, id: &str, source: &str) -> Value {
        for f in ["seen", "sent", "to-mate", "prompt"] {
            let _ = std::fs::remove_file(self.file(f));
        }
        let task = self
            .client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "who is on the cart?", "source": source}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        wait_task_state(&self.client, id, &task, "done", HANG).await;
        serde_json::from_str(&self.read("seen")).unwrap_or_else(|e| {
            panic!(
                "{e}: curl {} {}{}{}",
                self.read("seen.rc"),
                self.read("seen.err"),
                self.read("seen.head"),
                self.read("seen")
            )
        })
    }

    async fn mail(&self) -> Vec<Value> {
        self.me.call("mail_list", json!({})).await.unwrap()["messages"]
            .as_array()
            .unwrap()
            .clone()
    }
}

fn names(seen: &Value) -> Vec<&str> {
    seen["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_to_a_crewmate_is_answered_as_mail_and_it_sees_my_agent_and_its_files() {
    let rig = Rig::new().await;
    rig.rui("shop").await;
    let ana = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap()["id"]
        .clone();
    let listed = rig.me.call("agents", json!({})).await.unwrap();
    let kinds: Vec<(&str, &str)> = listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["name"].as_str().unwrap(), a["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("Ana", "crewmate"),
            ("Rui", "crewmate"),
            ("shop/claude", "agent")
        ],
        "{listed}"
    );

    // `rui` is Rui.
    let asked = json!({"message": {"to": "rui", "text": "who is on the cart?", "ask": true}});
    let asked = rig.me.call("mail_put", asked).await.unwrap()["id"].clone();
    let start = Instant::now();
    let reply = loop {
        let v = rig
            .me
            .call("mail_state", json!({"id": asked}))
            .await
            .unwrap();
        if v["message"]["state"] == "answered" {
            break v["reply"].clone();
        }
        assert!(start.elapsed() < HANG, "never answered: {v}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(reply["from"], "Rui", "{reply}");
    assert_eq!(reply["text"], "your claude has cart.css open", "{reply}");
    assert!(reply["task"].is_string(), "{reply}");

    let seen: Value = serde_json::from_str(&rig.read("seen")).unwrap();
    assert_eq!(names(&seen), ["Ana", "shop/claude"], "{seen}");
    let mine = &seen["agents"][1];
    assert_eq!(mine["files"], json!(["cart.css"]), "{seen}");
    assert_eq!(mine["state"], "working", "{seen}");
    let told = seen.to_string();
    for private in ["WORDS-OF-MINE", ".env", "cwd", "KEY=1"] {
        assert!(!told.contains(private), "{private}: {told}");
    }
    assert!(!told.contains(&*rig.tmp.path().to_string_lossy()), "{told}");
    assert!(
        rig.read("prompt")
            .contains("Other agents work in this project")
    );

    // One crewmate cannot make another work this way.
    assert!(
        rig.read("to-mate").contains("delegate"),
        "{}",
        rig.read("to-mate")
    );

    // What the crewmate wrote is in the person's list, to the right agent.
    let written = rig.mail().await;
    let note = written
        .iter()
        .find(|m| m["to"] == "shop/claude")
        .unwrap_or_else(|| panic!("{written:?}"));
    assert_eq!(note["from"], "Rui", "{note}");
    assert_eq!(note["text"], "I will edit cart.css", "{note}");
    assert_eq!(written.iter().filter(|m| m["reply_to"] == asked).count(), 1);
    let theirs = json!({"id": ana, "limit": 5});
    let theirs = rig.client.call("crewmate_tasks", theirs).await.unwrap();
    assert_eq!(theirs["tasks"], json!([]), "{theirs}");
}

/// Each way of not being let in shows the crewmates alone, says nothing of the rest and takes no message to it.
async fn closed(rig: &Rig, id: &str, source: &str, why: &str) {
    let before = rig.mail().await.len();
    let seen = rig.task(id, source).await;
    assert_eq!(names(&seen), Vec::<&str>::new(), "{why}: {seen}");
    assert!(!rig.read("prompt").contains("Other agents work"), "{why}");
    let sent = rig.read("sent");
    assert!(sent.contains("no agent has that name"), "{why}: {sent}");
    assert_eq!(rig.mail().await.len(), before, "{why}: something was sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_of_another_project_sees_none_of_my_agents() {
    let rig = Rig::new().await;
    let id = rig.rui("other").await;
    closed(&rig, &id, "desktop", "another project").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_the_person_did_not_start_here_and_a_project_turned_off_show_nothing() {
    let rig = Rig::new().await;
    let id = rig.rui("shop").await;
    closed(&rig, &id, "telegram", "a task from a chat app").await;
    assert_eq!(names(&rig.task(&id, "desktop").await), ["shop/claude"]);

    let shop = rig.tmp.path().join("shop");
    let off = json!({"cwd": shop, "on": false});
    let off = rig.me.call("mail_crew_sees", off).await.unwrap();
    assert_eq!(off["project"], "github.com/codeatlasdev/shop", "{off}");
    assert_eq!(off["on"], false, "{off}");
    closed(&rig, &id, "desktop", "turned off").await;
    let on = json!({"cwd": shop, "on": true});
    rig.me.call("mail_crew_sees", on).await.unwrap();
    assert_eq!(names(&rig.task(&id, "desktop").await), ["shop/claude"]);
    // Set in the store: the command takes it for headless engines alone, and this fake agent runs in a terminal.
    let hub = hub_of(&rig.tmp.path().join("hostd")).await;
    let mut rui = hub.crew.store.load_crewmate(&id).unwrap();
    rui.session = crate::crew::store::SessionMode::Continue;
    hub.crew.store.save_crewmate(&rui).unwrap();
    closed(&rig, &id, "desktop", "a conversation carried across tasks").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_whose_project_has_no_remote_sees_none_of_my_agents() {
    let rig = Rig::new().await;
    std::fs::create_dir_all(rig.tmp.path().join("plain")).unwrap();
    let id = rig.rui("plain").await;
    closed(&rig, &id, "desktop", "no project key").await;
}

// A token that is not this task's own (a crewmate's, which any of its tasks holds) opens nothing of the person's.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_hostd_cannot_tie_to_its_task_is_told_of_crewmates_alone() {
    let rig = Rig::new().await;
    let id = rig.rui("shop").await;
    let dir = rig.tmp.path().join("hostd");
    let task = log_live_task(&dir, &id, "t1");
    let hub = hub_of(&dir).await;
    let body = json!({"pane_key": format!("crew:{id}:{task}")});
    let see = |bound| {
        let (hub, id, body) = (hub.clone(), id.clone(), body.clone());
        tokio::task::spawn_blocking(move || {
            crate::mail::crewmates::route(&hub, &id, &body, false, bound).unwrap()
        })
    };
    assert_eq!(names(&see(true).await.unwrap()), ["shop/claude"]);
    assert_eq!(names(&see(false).await.unwrap()), Vec::<&str>::new());
}

// A crew with other members: what a crewmate writes and is told is theirs to read, so it is told nothing of mine.
#[tokio::test(flavor = "multi_thread")]
async fn with_other_members_a_crewmate_sees_none_of_my_agents() {
    let rig = Rig::new().await;
    let id = rig.rui("shop").await;
    assert_eq!(names(&rig.task(&id, "desktop").await), ["shop/claude"]);
    rig.client
        .call("member_add", json!({"name": "Bia", "role": "viewer"}))
        .await
        .unwrap();
    closed(&rig, &id, "desktop", "a crew with members").await;
}

// A rename takes nobody's name, and a new name is not yet an address.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_that_renames_itself_to_anothers_name_gets_none_of_its_mail() {
    let rig = Rig::new().await;
    let older = rig.rui("shop").await;
    let rename = |name: &str| json!({"id": older, "name": name});
    rig.client
        .call("crewmate_update", rename("Ana"))
        .await
        .unwrap();
    // Names are ordered by the second they were taken in.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let real = rig.rui("shop").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    rig.client
        .call("crewmate_update", rename("Rui"))
        .await
        .unwrap();

    let put = json!({"message": {"to": "Rui", "text": "for the real one"}});
    rig.me.call("mail_put", put).await.unwrap();
    let start = Instant::now();
    loop {
        let args = json!({"id": real, "limit": 5});
        let tasks = rig.client.call("crewmate_tasks", args).await.unwrap();
        if tasks["tasks"].as_array().is_some_and(|t| !t.is_empty()) {
            break;
        }
        assert!(start.elapsed() < HANG, "the real Rui got nothing");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let put = json!({"message": {"to": "Rui-2", "text": "new name"}});
    let refused = rig.me.call("mail_put", put).await.unwrap_err();
    assert!(
        refused.to_string().contains("changed its name"),
        "{refused:#}"
    );
}

// A repeated `client_id` from a task that may not see the agent says nothing of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_id_tells_a_closed_task_nothing() {
    let rig = Rig::new().await;
    let id = rig.rui("shop").await;
    let dir = rig.tmp.path().join("hostd");
    let task = log_live_task(&dir, &id, "t1");
    let hub = hub_of(&dir).await;
    let body = json!({"pane_key": format!("crew:{id}:{task}"),
        "args": {"to": "shop/claude", "text": "hi", "client_id": "k1"}});
    let send = |bound| {
        let (hub, id, body) = (hub.clone(), id.clone(), body.clone());
        tokio::task::spawn_blocking(move || {
            crate::mail::crewmates::route(&hub, &id, &body, true, bound)
        })
    };
    assert_eq!(send(true).await.unwrap().unwrap()["to"], "shop/claude");
    let closed = send(false).await.unwrap();
    assert!(closed.is_err(), "{closed:?}");
}

// A project turned off stays off in a checkout that is also a clone of another one.
#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_with_a_remote_that_was_turned_off_stays_hidden() {
    let rig = Rig::new().await;
    let shop = rig.tmp.path().join("shop");
    let ok = std::process::Command::new("git")
        .args([
            "remote",
            "add",
            "upstream",
            "https://github.com/codeatlasdev/other",
        ])
        .current_dir(&shop)
        .status()
        .unwrap();
    assert!(ok.success());
    let only = rig.tmp.path().join("only-shop");
    repo(&only, "https://github.com/codeatlasdev/shop");
    let id = rig.rui("other").await;
    assert_eq!(names(&rig.task(&id, "desktop").await), ["shop/claude"]);
    let off = json!({"cwd": only, "on": false});
    rig.me.call("mail_crew_sees", off).await.unwrap();
    closed(&rig, &id, "desktop", "one of its remotes is off").await;
}

// On a person's own computer no kernel says which task calls: the task's own token does, and nothing else is let in.
#[tokio::test(flavor = "multi_thread")]
async fn on_ones_own_computer_only_the_token_of_my_own_running_task_reaches_my_agents() {
    let rig = Rig::on(true).await;
    let id = rig.rui("shop").await;
    let seen = rig.task(&id, "desktop").await;
    assert_eq!(names(&seen), ["shop/claude"], "{seen}");
    let sent = rig.read("sent");
    assert!(sent.contains(r#""to":"shop/claude""#), "{sent}");
    let ended = rig.read("token");
    assert!(ended.len() >= 16 && ended != rig.endpoint().1, "{ended}");

    let list = format!("/crew/{id}/atlas_agents");
    let send = format!("/crew/{id}/atlas_agent_send");
    let dir = rig.tmp.path().join("hostd");
    let hub = hub_of(&dir).await;
    // What one token gets for the pane of `task`, listing and writing.
    let try_it = |token: &str, task: &str| {
        let pane = format!("crew:{id}:{task}");
        let seen = rig.post(token, &list, &json!({"pane_key": pane, "args": {}}));
        let args = json!({"to": "shop/claude", "text": "let me in"});
        let sent = rig.post(token, &send, &json!({"pane_key": pane, "args": args}));
        (seen, sent)
    };
    // A running task as `change` leaves it, with the token its agent would be started with.
    let task = |name: &str, change: fn(&mut crate::crew::store::Task)| {
        let mut t = crate::crew::store::Task::new("desktop", "look");
        t.id = name.to_string();
        t.state = crate::crew::store::TaskState::Running;
        change(&mut t);
        hub.crew.store.append_task(&id, &t).unwrap();
        hub.crew.task_hooks.issue(&id, name).unwrap()
    };

    // The same hand-made task, the person's own, is let in: what follows is refused for what sets it apart.
    let mine = task("mine", |_| {});
    let (seen, _) = try_it(&mine, "mine");
    assert!(seen.contains("shop/claude"), "{seen}");
    let written = rig.mail().await.len();

    let member = task("member", |t| {
        t.creator = Some(crate::crew::actor::Actor {
            id: "bia".into(),
            ..crate::crew::actor::Actor::person("desktop")
        });
    });
    let webhook = task("webhook", |t| t.trigger_id = Some("w".into()));
    let crewmates = hub.crew.store.ensure_hook_token(&id).unwrap();
    let global = rig.endpoint().1;
    for (why, token, name) in [
        ("another member's task", &member, "member"),
        ("a webhook's task", &webhook, "webhook"),
        ("the crewmate's token", &crewmates, "mine"),
        ("the global token", &global, "mine"),
        ("an ended task's token", &ended, "mine"),
    ] {
        let (seen, sent) = try_it(token, name);
        assert!(!seen.contains("shop/claude"), "{why}: {seen}");
        assert!(!sent.contains(r#""to":"shop/claude""#), "{why}: {sent}");
    }
    assert_eq!(rig.mail().await.len(), written, "something was sent");
}
