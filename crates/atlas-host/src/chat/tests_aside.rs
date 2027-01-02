//! `/btw`: a question beside the turn. The engines' frames are what omp 19.9.0 and codex 0.179.0 really said when asked
//! one in the middle of a turn, and claude 2.1.358 with its login over (`testdata/aside.json`, recorded 2026-12-30).

use super::aside::{Asked, Told};
use super::driver::Out;
use super::tests::{APPROVAL, Rig, notices, of};
use super::*;
use serde_json::json;

fn said(engine: &str) -> Value {
    let all: Value = serde_json::from_str(include_str!("testdata/aside.json")).unwrap();
    all[engine].clone()
}

fn asked(id: &str, question: &str) -> Asked {
    Asked {
        id: id.into(),
        question: question.into(),
        before: Vec::new(),
    }
}

fn message(text: &str) -> driver::Message {
    driver::Message {
        client_id: "m1".into(),
        text: text.into(),
        images: Vec::new(),
        about: None,
        shown: None,
    }
}

/// A driver that tests drive by hand: what it wrote and what it said since the last look.
struct Hand(Box<dyn driver::Driver>, driver::Outs);

impl Hand {
    fn new(agent: &str) -> Self {
        let adapter = adapter::of(std::path::Path::new("/nobody"), agent).unwrap();
        let mut driver = adapter.driver(PathBuf::from("/work"), None);
        let mut out = driver::Outs::new();
        driver.hello(&mut out);
        Self(driver, out)
    }

    fn told(&mut self) -> Vec<Told> {
        self.1
            .iter()
            .filter_map(|o| match o {
                Out::Aside(id, told) if id == "q1" => Some(told.clone()),
                Out::Aside(id, _) => panic!("an answer to {id}"),
                _ => None,
            })
            .collect()
    }

    fn written(&self, is: impl Fn(&Value) -> bool) -> Option<Value> {
        self.1.iter().rev().find_map(|o| match o {
            Out::Write(v) if is(v) => Some(v.clone()),
            _ => None,
        })
    }

    fn line(&mut self, line: Value) {
        self.0.line(&line, &mut self.1);
    }

    fn ask(&mut self, asked: &Asked) {
        self.0.aside(asked, &mut self.1).unwrap();
    }

    /// Whether the chat itself was told anything: its turn, its text, its events.
    fn chat_touched(&self) -> bool {
        self.1.iter().any(|o| {
            matches!(
                o,
                Out::Turn(_) | Out::Delta { .. } | Out::Event(_) | Out::Detail(..)
            )
        })
    }
}

/// codex with its thread open and a turn running.
fn codex_working() -> Hand {
    let mut codex = Hand::new("codex");
    codex.line(json!({"id": 1, "result": {}}));
    codex.line(json!({"id": 2, "result": {"thread": {"id": "main"}}}));
    codex.0.prompt(&message("count"), &mut codex.1);
    let turn = codex.written(|f| f["method"] == "turn/start").unwrap();
    codex.line(json!({"id": turn["id"], "result": {"turn": {"id": "main-turn"}}}));
    codex.1.clear();
    codex
}

#[test]
fn omp_answers_beside_its_turn_and_the_chat_is_told_nothing_of_it() {
    let mut omp = Hand::new("omp");
    // Asked before omp is up: it is asked once it is, after the greeting.
    omp.ask(&asked("q1", "what is wrong with the cart?"));
    assert!(omp.written(|f| f["type"] == "btw").is_none());
    omp.line(json!({"type": "ready"}));
    let frame = omp.written(|f| f["type"] == "btw").unwrap();
    assert_eq!(frame["question"], "what is wrong with the cart?");
    assert_eq!(frame["inject"], false, "it never steers the turn by itself");
    omp.1.clear();
    for line in said("omp").as_array().unwrap() {
        omp.line(line.clone());
    }
    let told = omp.told();
    assert_eq!(told[0], Told::More("Float arithmetic corrupts ".into()));
    assert_eq!(
        told.last(),
        Some(&Told::Done("Float arithmetic corrupts cart total.".into()))
    );
    assert!(!omp.chat_touched());
}

#[test]
fn codex_answers_in_a_fork_that_only_reads_and_the_turn_of_the_chat_goes_on() {
    let mut codex = codex_working();
    codex.ask(&asked("q1", "what is wrong with the cart?"));
    let fork = codex.written(|f| f["method"] == "thread/fork").unwrap();
    assert_eq!(fork["params"]["threadId"], "main");
    assert_eq!(fork["params"]["ephemeral"], true);
    let (mut answer, mut chat) = (Vec::new(), Vec::new());
    for line in said("codex").as_array().unwrap() {
        let mut line = line.clone();
        if line["id"] == "fork" {
            line["id"] = fork["id"].clone();
        }
        if line["id"] == "turn" {
            let turn = codex.written(|f| f["method"] == "turn/start").unwrap();
            assert_eq!(turn["params"]["threadId"], "fork");
            assert_eq!(turn["params"]["approvalPolicy"], "never");
            assert_eq!(turn["params"]["sandboxPolicy"], json!({"type": "readOnly"}));
            line["id"] = turn["id"].clone();
        }
        codex.line(line);
        answer.extend(codex.told());
        chat.extend(codex.1.iter().filter_map(|o| match o {
            Out::Delta { text, .. } => Some(text.clone()),
            Out::Turn(outcome) => Some(format!("{outcome:?}")),
            _ => None,
        }));
        codex.1.retain(|o| matches!(o, Out::Write(_)));
    }
    assert_eq!(
        answer.last(),
        Some(&Told::Done(
            "Cart total uses floating-point arithmetic.".into()
        ))
    );
    assert_eq!(answer[0], Told::More("Cart".into()));
    // The chat's own words and its own end, and only those.
    assert_eq!(chat, ["5", "\n", "6", "Done"]);
    let left = codex
        .written(|f| f["method"] == "thread/unsubscribe")
        .unwrap();
    assert_eq!(left["params"]["threadId"], "fork");
}

// A fork needs a thread with something in it ("no rollout found for thread id …").
#[test]
fn codex_with_nothing_said_yet_answers_in_an_empty_thread() {
    let mut codex = Hand::new("codex");
    codex.ask(&asked("q1", "what can you do?"));
    codex.line(json!({"id": 1, "result": {}}));
    codex.1.clear();
    codex.line(json!({"id": 2, "result": {"thread": {"id": "main"}}}));
    assert!(codex.written(|f| f["method"] == "thread/fork").is_none());
    let own = codex.written(|f| f["method"] == "thread/start").unwrap();
    assert_eq!(own["params"]["ephemeral"], true);
    codex.line(json!({"id": own["id"], "error": {"message": "no more threads"}}));
    assert_eq!(codex.told(), [Told::Failed("no more threads".into())]);
    assert!(!codex.chat_touched(), "the chat's turn did not fail");
}

#[test]
fn claude_is_handed_what_was_asked_before_and_its_own_error_is_no_answer() {
    let mut claude = Hand::new("claude");
    claude.1.clear();
    let mut next = asked("q1", "and in the invoice?");
    next.before = vec![("in the cart?".into(), "a float".into())];
    claude.ask(&next);
    let frame = claude
        .written(|f| f["request"]["subtype"] == "side_question")
        .unwrap();
    assert_eq!(frame["request"]["question"], "and in the invoice?");
    assert_eq!(
        frame["request"]["history"],
        json!([{"question": "in the cart?", "response": "a float"}])
    );
    let mut signed_out = said("claude_signed_out");
    signed_out["response"]["request_id"] = frame["request_id"].clone();
    claude.line(signed_out);
    let told = claude.told();
    let [Told::Failed(why)] = &told[..] else {
        panic!("{told:?}");
    };
    assert!(
        why.starts_with("API error: Failed to authenticate"),
        "{why}"
    );
    assert!(why.ends_with("sign in again"), "{why}");
}

#[test]
fn an_engine_that_takes_one_text_is_given_the_exchange_in_it() {
    let mut next = asked("q2", "and in the invoice?");
    next.before = vec![("in the cart?".into(), "a float".into())];
    let words = next.words();
    assert!(words.contains("Question: in the cart?\nAnswer: a float\n"));
    assert!(words.ends_with("The question now: and in the invoice?"));
}

// A hostd that takes the engine back goes on with the question it was asked.
#[test]
fn a_driver_made_again_from_its_state_still_knows_the_question() {
    for (agent, answer) in [
        (
            "omp",
            json!({"type": "btw_record", "record": {"status": "complete", "answer": "a float"}}),
        ),
        (
            "claude",
            json!({"type": "control_response", "response": {"subtype": "success",
                "request_id": "asked", "response": {"response": "a float"}}}),
        ),
    ] {
        let mut first = Hand::new(agent);
        first.line(json!({"type": "ready"}));
        first.ask(&asked("q1", "what?"));
        let mut second = Hand::new(agent);
        second.0.restore(first.0.snapshot());
        second.1.clear();
        // claude answers by the id of the request that asked.
        let asked = first.written(|f| f["request"]["subtype"] == "side_question");
        let mut answer = answer;
        if let Some(asked) = asked {
            answer["response"]["request_id"] = asked["request_id"].clone();
        }
        second.line(answer);
        assert_eq!(second.told(), [Told::Done("a float".into())], "{agent}");
    }
    let mut codex = codex_working();
    codex.ask(&asked("q1", "what?"));
    let mut second = Hand::new("codex");
    second.0.restore(codex.0.snapshot());
    let fork = codex.written(|f| f["method"] == "thread/fork").unwrap();
    second.line(json!({"id": fork["id"], "result": {"thread": {"id": "fork"}}}));
    let turn = second.written(|f| f["method"] == "turn/start").unwrap();
    assert_eq!(turn["params"]["threadId"], "fork");
}

/// The claude of [`APPROVAL`]: with its card open it answers each of `answers` (none: it says nothing), then waits for
/// the yes and ends the turn.
fn beside_a_card(answers: &[Option<&str>]) -> String {
    let (before, after) = APPROVAL
        .split_once("\n>{\"type\":\"control_response\"")
        .unwrap();
    let mut script = before.to_string();
    for (n, answer) in answers.iter().enumerate() {
        let request = format!("side-{n}");
        let ask = json!({"type": "control_request", "request_id": request,
                         "request": {"subtype": "side_question"}});
        script.push_str(&format!("\n>{ask}"));
        if let Some(answer) = answer {
            let line = json!({"type": "control_response", "response": {"subtype": "success",
                "request_id": request, "response": {"response": answer}}});
            script.push_str(&format!("\n{line}"));
        }
    }
    format!("{script}\n>{{\"type\":\"control_response\"{after}")
}

impl Rig {
    async fn aside(&self, chat: &str, id: &str, question: &str, after: Option<&str>) -> Value {
        let args = json!({"conversation": chat, "id": id, "question": question, "after": after});
        self.ok("chat_aside", args).await["aside"].clone()
    }

    /// The side question `id` once it is `state`, as a client that opens the chat sees it.
    async fn aside_is(&self, chat: &str, id: &str, state: &str) -> Value {
        for _ in 0..500 {
            let view = self
                .ok("chat_open", json!({"conversation": chat, "peek": true}))
                .await;
            let all = view["asides"].as_array().unwrap();
            if let Some(a) = all.iter().find(|a| a["id"] == id && a["state"] == state) {
                return a.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let view = self.ok("chat_open", json!({"conversation": chat})).await;
        panic!("{id} is not {state}: {:#}", view["asides"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_side_question_is_answered_while_a_card_waits_and_leaves_nothing_in_the_conversation() {
    let rig = Rig::new();
    rig.script(
        "claude",
        &beside_a_card(&[Some("a float"), Some("the same")]),
    );
    let (tx, mut pushed) = crate::pty::out_with_cap(1 << 20);
    let conn = rig.hub.add_subscriber(tx);
    rig.hub
        .want(conn, &[crate::protocol::PUSH_CHAT.to_string()]);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;

    // Two at once: the second waits for the first, and nobody is told that claude is busy.
    rig.aside(&chat, "q1", "what is wrong with the cart?", None)
        .await;
    rig.aside(&chat, "q2", "and in the invoice?", Some("q1"))
        .await;
    let first = rig.aside_is(&chat, "q1", "done").await;
    assert_eq!(first["answer"], "a float");
    let second = rig.aside_is(&chat, "q2", "done").await;
    assert_eq!(second["answer"], "the same");
    assert_eq!(second["topic"], "q1");
    // Asked again by a client that lost the reply: the same one.
    let again = rig
        .aside(&chat, "q1", "what is wrong with the cart?", None)
        .await;
    assert_eq!(again["answer"], "a float");
    let asked: Vec<Value> = rig
        .log("in.log")
        .into_iter()
        .filter(|f| f["request"]["subtype"] == "side_question")
        .collect();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["request"]["history"][0]["response"], "a float");

    // The card still waits for its own answer, and the turn ends as if nothing had been asked.
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["asks"][0]["id"], ask["id"]);
    assert_eq!(view["running"], true);
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    let thread = rig.settled(&chat, "done").await;
    assert_eq!(of(&thread, "message").len(), 1);
    assert!(notices(&thread, "queue").is_empty());
    let text = json!(thread).to_string();
    assert!(
        !text.contains("invoice") && !text.contains("a float"),
        "{text}"
    );

    let mut states = Vec::new();
    while let Some(line) = pushed.try_recv() {
        let line: Value = serde_json::from_str(&line).unwrap();
        if line["ev"] == "chat_aside" && line["aside"]["id"] == "q2" {
            assert_eq!(line["conversation"], chat.as_str());
            states.push(line["aside"]["state"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(states, ["running", "done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_ends_or_is_stopped_never_leaves_a_question_waiting() {
    let rig = Rig::new();
    let mut dies = beside_a_card(&[None]);
    dies.truncate(dies.rfind("\n>{\"type\":\"control_response\"").unwrap());
    rig.script("claude", &format!("{dies}\n!wait fall\n!die"));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.aside(&chat, "q1", "what?", None).await;
    rig.aside(&chat, "q2", "and why?", None).await;
    rig.aside(&chat, "q3", "and how?", None).await;
    // One that waits is withdrawn before the engine ever has it.
    rig.ok("chat_aside_stop", json!({"conversation": chat, "id": "q3"}))
        .await;
    rig.aside_is(&chat, "q3", "stopped").await;
    std::fs::write(rig.path("fall"), "").unwrap();
    let gone = rig.aside_is(&chat, "q1", "failed").await;
    assert_eq!(gone.get("why"), None);
    rig.aside_is(&chat, "q2", "failed").await;
    let asked = rig.log("in.log");
    let asked = asked
        .iter()
        .filter(|f| f["request"]["subtype"] == "side_question");
    assert_eq!(
        asked.count(),
        1,
        "a dead engine is not started again for them"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_side_question_with_no_turn_starts_the_engine_and_no_turn() {
    let rig = Rig::new();
    let init = APPROVAL.lines().next().unwrap();
    let ask =
        r#">{"type":"control_request","request_id":"side","request":{"subtype":"side_question"}}"#;
    let reply = r#"{"type":"control_response","response":{"subtype":"success","request_id":"side","response":{"response":"a float"}}}"#;
    rig.script("claude", &[init, ask, reply].join("\n"));
    let chat = rig.open("claude").await;
    rig.aside(&chat, "q1", "what is wrong?", None).await;
    rig.aside_is(&chat, "q1", "done").await;
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["running"], false);
    assert!(rig.thread(&chat).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_cannot_says_so_and_nothing_is_kept() {
    let rig = Rig::new();
    let chat = rig.open("opencode").await;
    let args = json!({"conversation": chat, "id": "q1", "question": "what?"});
    let refused = rig.call("chat_aside", args).await.unwrap_err();
    assert!(refused.contains("chat.unsupported"), "{refused}");
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["capabilities"]["aside"], false);
    assert_eq!(view["asides"], json!([]));
}
