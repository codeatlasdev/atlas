//! Channels and teams of agents: what `mail.rs`'s rig does with `atlas channel`, `atlas agent wait|stop` and the
//! MCP tools.

use super::*;

/// An agent in a terminal is a member like a chat: it is nudged, reads whose words they are, and its reply is in the
/// thread. One that is no member is told of no channel.
#[tokio::test]
async fn a_terminal_agent_in_a_channel_answers_into_its_thread() {
    let rig = Rig::new().await;
    let (a, b) = (rig.agent("a").await, rig.agent("b").await);
    let c = rig.agent("c").await;
    let made = json!({"project": rig.path("work"), "name": "Release", "members": [A, B]});
    let made = rig.c.call("channel_create", made).await.unwrap();
    let channel = made["id"].as_str().unwrap().to_string();
    let send = json!({"id": channel, "client_id": "1", "text": "@work-claude-2 ready?"});
    rig.c.call("channel_send", send).await.unwrap();
    until("nudge", async || {
        rig.typed("b").contains(NUDGE).then_some(())
    })
    .await;
    // Read with the tool: no command typed by the agent.
    let inbox = rig.tool(&b, "atlas_agent_inbox", json!({})).await;
    let said = inbox["say"][0].as_str().unwrap();
    let reply = said.rsplit_once("atlas agent reply ").unwrap().1;
    let message = reply.split_whitespace().next().unwrap();
    assert!(said.contains("ready?"), "{said}");
    let (code, posted) = rig
        .agent_cli(&b, &format!("reply {message} '@work-claude yes'"))
        .await;
    assert_eq!(code, 0, "{posted}");
    assert_eq!(posted["woke"], json!(["work-claude"]), "{posted}");
    let v = rig
        .c
        .call("channel_get", json!({"id": channel}))
        .await
        .unwrap();
    let last = v["lines"].as_array().unwrap().last().unwrap();
    assert_eq!(
        (&last["name"], &last["text"]),
        (&json!(B), &json!("@work-claude yes")),
        "{v}"
    );
    // The line typed into `a` for the post: typed over it, the command below would not be a command.
    until("nudge of the one that asked", async || {
        rig.typed("a").contains(NUDGE).then_some(())
    })
    .await;
    let (_, inbox) = rig.agent_cli(&a, "inbox").await;
    assert!(
        inbox["say"][0]
            .as_str()
            .unwrap()
            .contains("> @work-claude yes"),
        "{inbox}"
    );

    let (code, out) = rig
        .in_agent(&c, &format!("{BIN} channel read {channel} --json"))
        .await;
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (code, &v["reason"]),
        (1, &json!("channel.not_found")),
        "{v}"
    );
    let (code, out) = rig.in_agent(&c, &format!("{BIN} channel ls --json")).await;
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, &v["channels"]), (0, &json!([])), "{v}");
}

#[tokio::test]
async fn a_wait_for_several_agents_ends_at_the_first_or_at_the_last() {
    let rig = Rig::new().await;
    let a = rig.agent("a").await;
    rig.agent("b").await;
    rig.agent("c").await;
    rig.in_a_turn(&["b", "c"]);
    let last = "work/claude-3";
    let (code, v) = rig
        .agent_cli(&a, &format!("wait {B} {last} --timeout 1"))
        .await;
    assert_eq!((code, &v["ready"]), (75, &json!([])), "{v}");
    rig.says("b", json!({"event": "stop", "session_id": "b"}));
    let (code, v) = rig.agent_cli(&a, &format!("wait {B} {last} --any")).await;
    assert_eq!((code, &v["ready"]), (0, &json!([B])), "{v}");
    let (code, v) = rig
        .agent_cli(&a, &format!("wait {B} {last} --timeout 1"))
        .await;
    assert_eq!((code, &v["ready"]), (75, &json!([B])), "{v}");
    assert_eq!(v["targets"][1]["state"], "working", "{v}");
    rig.says("c", json!({"event": "stop", "session_id": "c"}));
    let (code, v) = rig.agent_cli(&a, &format!("wait {B} {last}")).await;
    assert_eq!((code, &v["ready"]), (0, &json!([B, last])), "{v}");
}

#[tokio::test]
async fn an_agent_stops_only_the_helpers_it_started() {
    let rig = Rig::new().await;
    let a = rig.omp("a").await;
    rig.agent("b").await;
    rig.in_a_turn(&["b"]);
    let (code, refused) = rig.agent_cli(&a, "stop work/claude").await;
    assert_eq!(
        (code, &refused["reason"]),
        (1, &json!("not_your_helper")),
        "{refused}"
    );
    let start: Vec<&str> = APPROVAL.lines().take(3).chain(["!hang"]).collect();
    claude_plays(&rig, &start);
    let (code, helper) = rig.agent_cli(&a, "start claude 'look around'").await;
    assert_eq!(code, 0, "{helper}");
    let name = helper["name"].as_str().unwrap();
    let (code, stopped) = rig.agent_cli(&a, &format!("stop {name}")).await;
    assert_eq!((code, &stopped["stopped"]), (0, &json!(true)), "{stopped}");
    let (code, v) = rig
        .agent_cli(&a, &format!("wait {name} --timeout 30"))
        .await;
    assert_eq!((code, &v["state"]), (0, &json!("idle")), "{v}");
    // The person stops any.
    let out = rig.person(&["stop", "work/claude", "--json"]);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["stopped"], true, "{v}");
}

impl Rig {
    /// `atlas channel … --json` from inside the agent of `pty`.
    async fn channel_cli(&self, pty: &str, args: &str) -> Value {
        let (code, out) = self
            .in_agent(pty, &format!("{BIN} channel {args} --json"))
            .await;
        let v = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args}: {e}: {out}"));
        assert_eq!(code, 0, "{args}: {v}");
        v
    }

    /// `atlas channel … --json` as the person at a shell of their own.
    fn person_channel(&self, args: &[&str]) -> Value {
        let mut cmd = Command::new(BIN);
        cmd.arg("channel")
            .args(args)
            .arg("--json")
            .env(paths::DIR_ENV, self.dir())
            .env("ATLAS_LANG", "en")
            .stdin(Stdio::null());
        let out = cmd.output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(out.status.success(), "{args:?}: {v}");
        v
    }

    /// One `tools/call` to an `atlas mcp` that the agent of `pty` starts: what the tool answered.
    async fn tool(&self, pty: &str, name: &str, args: Value) -> Value {
        let n = self.n.get();
        let requests = self.path(&format!("mcp{n}"));
        let lines = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": name, "arguments": args}}),
        ];
        std::fs::write(&requests, format!("{}\n{}\n", lines[0], lines[1])).unwrap();
        let (code, out) = self
            .in_agent(pty, &format!("cat {} | {BIN} mcp", requests.display()))
            .await;
        assert_eq!(code, 0, "{out}");
        let reply = out
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["id"] == 2)
            .unwrap_or_else(|| panic!("{name}: no reply: {out}"));
        let result = &reply["result"];
        assert_ne!(result["isError"], true, "{name}: {reply}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

#[tokio::test]
async fn an_agent_and_the_person_work_a_channel_from_their_shells() {
    let rig = Rig::new().await;
    let a = rig.agent("a").await;
    rig.agent("b").await;
    rig.in_a_turn(&["a", "b"]);

    let made = rig.channel_cli(&a, &format!("create Release {B}")).await;
    let id = made["id"].as_str().unwrap();
    assert_eq!(made["members"][0]["name"], A, "{made}");
    let sent = rig
        .channel_cli(&a, &format!("send {id} '@work-claude-2 ready?'"))
        .await;
    assert_eq!(sent["woke"], json!(["work-claude-2"]), "{sent}");
    let read = rig.channel_cli(&a, &format!("read {id}")).await;
    assert_eq!(read["lines"][0]["text"], "@work-claude-2 ready?", "{read}");
    assert_eq!(read["waiting"], 1, "{read}");

    let stopped = rig.person_channel(&["stop", id]);
    assert_eq!(stopped["waiting"], 0, "{stopped}");
    let left = rig.channel_cli(&a, &format!("leave {id}")).await;
    assert_eq!(left["left"], true, "{left}");
    let listed = rig.channel_cli(&a, "ls").await;
    assert_eq!(listed["channels"], json!([]), "{listed}");
    let deleted = rig.person_channel(&["delete", id]);
    assert_eq!(deleted["deleted"], true, "{deleted}");
    let listed = rig.person_channel(&["ls"]);
    assert_eq!(listed["channels"], json!([]), "{listed}");
}

#[tokio::test]
async fn the_mcp_tools_of_an_agent_reach_channels_and_helpers() {
    let rig = Rig::new().await;
    let a = rig.omp("a").await;
    rig.agent("b").await;
    rig.agent("c").await;
    rig.in_a_turn(&["b"]);
    let (b, c) = ("work/claude", "work/claude-2");

    let made = rig
        .tool(
            &a,
            "atlas_channel_create",
            json!({"name": "Release", "members": [b]}),
        )
        .await;
    let sent = rig
        .tool(
            &a,
            "atlas_channel_send",
            json!({"id": made["id"], "text": "@work-claude ready?"}),
        )
        .await;
    assert_eq!(sent["woke"], json!(["work-claude"]), "{sent}");

    let waited = rig
        .tool(
            &a,
            "atlas_agent_wait",
            json!({"who": [b, c], "any": true, "wait_seconds": 5}),
        )
        .await;
    assert_eq!(waited["ready"], json!([c]), "{waited}");

    let start: Vec<&str> = APPROVAL.lines().take(3).chain(["!hang"]).collect();
    claude_plays(&rig, &start);
    let helper = rig
        .tool(
            &a,
            "atlas_agent_start",
            json!({"engine": "claude", "task": "look around"}),
        )
        .await;
    let stopped = rig
        .tool(&a, "atlas_agent_stop", json!({"who": helper["name"]}))
        .await;
    assert_eq!(stopped["stopped"], true, "{stopped}");
}
