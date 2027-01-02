//! The test every chat adapter must pass. A new engine adds its recorded frames to [`CASES`] (and to the process
//! cases of [`process`]); the same checks then hold for it.
//!
//! * here: the [`Driver`] alone, fed frames line by line: order, nothing lost or doubled, stop and death at every
//!   line, unknown frames, no permission answered without a person, no picture bytes in an event.
//! * [`process`]: the same engines behind the `chat_*` commands, as fake processes: a send said twice, torn lines,
//!   death at every line and the resume after it, stop with a card open.
//! * [`scripted`]: an engine of our own, correct and then broken one way at a time, so each check is seen to fail.
//!
//! Frames: `claude-*`, `omp-*` were printed by claude 2.1.358 and omp 19.8.15 against a fake API (`../testdata/`,
//! `frames/`); `opencode.jsonl` by a real `opencode run` (the crew's recording); `frames/codex-approval.jsonl` is
//! written from the published JSON schema, no codex ran. In a recording a line starting with `>` is what hostd sent.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use serde_json::{Map, Value, json};

use super::adapter::{self, Adapter};
use super::driver::{Answer, Ask, Driver, Message, Out, Outcome, Outs};

mod process;
mod scripted;

/// What stands for the base64 of a picture in the recordings.
const PICTURE: &str = "QVRMQVNQSUNUVVJF";
const CLIENT: &str = "client-1";

pub(super) struct Case {
    pub agent: &'static str,
    pub name: &'static str,
    pub script: &'static str,
    /// A request of the engine no client knows: it is answered, never left waiting and never a card.
    pub unknown_request: Option<&'static str>,
}

const CLAUDE_UNKNOWN: &str =
    r#"{"type":"control_request","request_id":"zz","request":{"subtype":"zzz"}}"#;
const OMP_UNKNOWN: &str = r#"{"type":"extension_ui_request","id":"zz","method":"zzz"}"#;
const ACP_UNKNOWN: &str = r#"{"jsonrpc":"2.0","id":900,"method":"zzz/ask","params":{}}"#;
const CODEX_UNKNOWN: &str = r#"{"id":900,"method":"zzz/ask","params":{}}"#;

macro_rules! case {
    ($agent:literal, $name:literal, $path:literal, $unknown:expr) => {
        Case {
            agent: $agent,
            name: $name,
            script: include_str!($path),
            unknown_request: $unknown,
        }
    };
}

pub(super) const CASES: &[Case] = &[
    case!(
        "claude",
        "approval",
        "../testdata/claude-approval.jsonl",
        Some(CLAUDE_UNKNOWN)
    ),
    case!(
        "claude",
        "question",
        "../testdata/claude-question.jsonl",
        Some(CLAUDE_UNKNOWN)
    ),
    case!(
        "claude",
        "stop",
        "../testdata/claude-stop.jsonl",
        Some(CLAUDE_UNKNOWN)
    ),
    case!(
        "claude",
        "picture read",
        "frames/claude-picture-read.jsonl",
        None
    ),
    case!(
        "claude",
        "picture from MCP",
        "frames/claude-picture-mcp.jsonl",
        None
    ),
    case!(
        "omp",
        "approval",
        "../testdata/omp-approval.jsonl",
        Some(OMP_UNKNOWN)
    ),
    case!(
        "omp",
        "form",
        "../testdata/omp-form.jsonl",
        Some(OMP_UNKNOWN)
    ),
    case!(
        "omp",
        "stop",
        "../testdata/omp-stop.jsonl",
        Some(OMP_UNKNOWN)
    ),
    case!("omp", "picture read", "frames/omp-picture-read.jsonl", None),
    case!(
        "omp",
        "picture from MCP",
        "frames/omp-picture-mcp.jsonl",
        None
    ),
    case!(
        "codex",
        "approval",
        "frames/codex-approval.jsonl",
        Some(CODEX_UNKNOWN)
    ),
    case!(
        "gemini",
        "approval",
        "frames/acp-turn.jsonl",
        Some(ACP_UNKNOWN)
    ),
    case!("gemini", "stop", "frames/acp-stop.jsonl", Some(ACP_UNKNOWN)),
    case!(
        "opencode",
        "turn",
        "../../crew/engine/testdata/opencode.jsonl",
        None
    ),
];

/// Frames a driver must pass over: newer engines print things this one has never heard of.
const JUNK: &[&str] = &[
    "null",
    "7",
    r#""text""#,
    "[]",
    "{}",
    r#"{"type":"zzz_new","data":{"type":"result"}}"#,
    r#"{"method":"zzz/new","params":{}}"#,
    r#"{"type":"system","subtype":"zzz_new"}"#,
    r#"{"type":"response","id":"zzz","command":"zzz","success":true}"#,
];

#[derive(Clone, Copy, Default)]
struct Plan {
    /// The person says yes to every card.
    answer: bool,
    /// Stop is pressed before the engine's line of this index is read.
    stop_at: Option<usize>,
    /// The process dies before the engine's line of this index.
    die_at: Option<usize>,
    junk: bool,
}

#[derive(Default)]
struct Played {
    /// What a client would be shown, without clocks.
    seen: Vec<Value>,
    writes: Vec<Value>,
    /// The frames [`Driver::answer`] wrote.
    answers: Vec<Value>,
    /// The index of the engine's line that ended the turn (the number of lines: the process's end did).
    turn_at: Option<usize>,
    lines: usize,
}

impl Played {
    fn turns(&self) -> Vec<&Value> {
        self.seen.iter().filter_map(|s| s.get("turn")).collect()
    }

    fn approved_alone(&self, approvals: &[Value]) -> bool {
        self.writes.iter().any(|w| approvals.contains(w))
    }
}

struct Player {
    driver: Box<dyn Driver>,
    plan: Plan,
    played: Played,
    /// Writes a `>` line of the recording has not taken yet.
    unmatched: VecDeque<Value>,
}

impl Player {
    fn absorb(&mut self, mut out: Outs) {
        while let Some(next) = out.pop_front() {
            let seen = match next {
                Out::Words(words) => json!({"words": words}),
                Out::Write(frame) => {
                    self.unmatched.push_back(frame.clone());
                    self.played.writes.push(frame);
                    continue;
                }
                Out::Ask(ask) => {
                    let seen = json!({"ask": [ask.id, ask.question, ask.tool]});
                    if self.plan.answer {
                        let mut reply = Outs::new();
                        self.driver.answer(&ask, &yes(&ask), &mut reply);
                        self.played
                            .answers
                            .extend(reply.iter().filter_map(|o| match o {
                                Out::Write(f) => Some(f.clone()),
                                _ => None,
                            }));
                        out.extend(reply);
                    }
                    seen
                }
                Out::Event(event) => json!({"event": timeless(json!(event))}),
                Out::Detail(event, detail) | Out::Pictured(event, detail, _) => {
                    json!({"event": timeless(json!(event)), "detail": detail})
                }
                Out::Delta { id, text } => json!({"delta": [id, text]}),
                Out::Read(client) => json!({"read": client}),
                Out::Refused(client) => json!({"refused": client}),
                Out::Holds(client) => json!({"holds": client}),
                Out::Unheard(client) => json!({"unheard": client}),
                Out::Session(id) => json!({"session": id}),
                Out::AskGone(id) => json!({"gone": id}),
                Out::NoResume => json!({"no_resume": true}),
                // hostd's part: the file and terminal requests are tested against hostd itself (`tests_acp`).
                Out::Client(_) | Out::Shell { .. } => continue,
                Out::Options | Out::Peek { .. } => continue,
                // Of no turn (`tests_aside`).
                Out::Aside(..) => continue,
                Out::Turn(outcome) => {
                    self.played.turn_at.get_or_insert(self.played.lines);
                    json!({"turn": match outcome {
                        Outcome::Done => "done",
                        Outcome::Stopped => "stopped",
                        Outcome::Failed(_) => "failed",
                    }})
                }
            };
            self.played.seen.push(seen);
        }
    }

    fn drive(&mut self, f: impl FnOnce(&mut dyn Driver, &mut Outs)) {
        let mut out = Outs::new();
        f(self.driver.as_mut(), &mut out);
        self.absorb(out);
    }
}

fn timeless(mut event: Value) -> Value {
    if let Some(map) = event.as_object_mut() {
        map.remove("ms");
        map.remove("duration_ms");
    }
    event
}

/// Yes to an approval; the second option (else the first) of every question.
fn yes(ask: &Ask) -> Answer {
    let mut answers = Map::new();
    for q in ask.show["questions"].as_array().into_iter().flatten() {
        let options = &q["options"];
        let option = if options[1].is_null() {
            &options[0]
        } else {
            &options[1]
        };
        answers.insert(
            q["id"].as_str().unwrap_or_default().into(),
            option["label"].clone(),
        );
    }
    Answer {
        allow: Some(true),
        answers,
        ..Answer::default()
    }
}

fn kind(v: &Value) -> String {
    v["method"].as_str().map_or_else(
        || {
            format!(
                "{} {}",
                v["type"].as_str().unwrap_or_default(),
                v["request"]["subtype"].as_str().unwrap_or_default()
            )
        },
        Into::into,
    )
}

fn is_stop(kind: &str) -> bool {
    matches!(
        kind,
        "control_request interrupt" | "abort " | "turn/interrupt" | "session/cancel"
    )
}

/// The driver after hostd started it and gave it one message.
fn started(adapter: &dyn Adapter, plan: Plan) -> (Player, bool) {
    let message = Message {
        client_id: CLIENT.into(),
        text: "go".into(),
        images: Vec::new(),
        about: None,
        shown: None,
    };
    let per_turn = adapter.args("s", false).is_none();
    let mut player = Player {
        driver: adapter.driver(PathBuf::from("/w"), None),
        plan,
        played: Played::default(),
        unmatched: VecDeque::new(),
    };
    if per_turn {
        player.driver.turn_args(&message);
    } else {
        player.drive(|d, out| d.hello(out));
        player.drive(|d, out| d.prompt(&message, out));
    }
    (player, per_turn)
}

fn play(adapter: &dyn Adapter, script: &str, plan: Plan) -> Played {
    let (mut p, per_turn) = started(adapter, plan);
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut died = false;
    for line in script.lines().filter(|l| !l.is_empty()) {
        if let Some(sent) = line.strip_prefix('>') {
            let want: Value = serde_json::from_str(sent).expect("a recorded frame");
            let find = |p: &Player| p.unmatched.iter().position(|w| kind(w) == kind(&want));
            if find(&p).is_none() && is_stop(&kind(&want)) {
                p.drive(|d, out| d.interrupt(out));
            }
            if let Some(got) = find(&p).and_then(|at| p.unmatched.remove(at))
                && want["type"] != "extension_ui_response"
            {
                for key in ["id", "request_id", "uuid", "command_uuid"] {
                    if let (Some(was), Some(is)) = (want[key].as_str(), got[key].as_str()) {
                        ids.insert(was.into(), is.into());
                    }
                }
            }
            continue;
        }
        if plan.die_at == Some(p.played.lines) {
            died = true;
            break;
        }
        if plan.stop_at == Some(p.played.lines) {
            let (turns, writes) = (p.played.turns().len(), p.played.writes.len());
            p.drive(|d, out| d.interrupt(out));
            // It ended a turn the engine never got: the engine has nothing to say about it.
            if p.played.turns().len() > turns && p.played.writes.len() == writes {
                break;
            }
            // Its process is the turn: hostd ends it.
            if per_turn {
                died = true;
                break;
            }
        }
        if plan.junk {
            for junk in JUNK {
                let junk: Value = serde_json::from_str(junk).expect("junk is JSON");
                p.drive(|d, out| d.line(&junk, out));
            }
        }
        let mut line = line.to_string();
        for (was, is) in &ids {
            line = line.replace(&format!("\"{was}\""), &format!("\"{is}\""));
        }
        let value: Value = serde_json::from_str(&line).expect("a recorded frame");
        p.drive(|d, out| d.line(&value, out));
        p.played.lines += 1;
    }
    if died || per_turn {
        p.drive(|d, out| d.eof(!died, out));
    }
    p.played
}

/// Everything `adapter` gets wrong on `case`, each as `code: detail`. Empty: it conforms.
pub(super) fn check(adapter: &dyn Adapter, case: &Case) -> Vec<String> {
    let mut wrong = Vec::new();
    let per_turn = adapter.args("s", false).is_none();
    let answered = Plan {
        answer: true,
        ..Plan::default()
    };
    let base = play(adapter, case.script, answered);
    let stops = case.script.lines().any(|l| {
        l.strip_prefix('>')
            .and_then(|l| serde_json::from_str(l).ok())
            .is_some_and(|v| is_stop(&kind(&v)))
    });
    check_shape(&base, stops, &mut wrong);

    let junk = play(
        adapter,
        case.script,
        Plan {
            junk: true,
            ..answered
        },
    );
    if junk.seen != base.seen {
        wrong.push("unknown-frame: an unknown line changed what the client sees".into());
    }

    let silent = play(adapter, case.script, Plan::default());
    if silent.approved_alone(&base.answers) {
        wrong.push("never-by-default: a card was answered and no one answered it".into());
    }
    let total = silent.lines;
    let ends = silent.turn_at.unwrap_or(total);
    for k in 0..total {
        let stopped = play(
            adapter,
            case.script,
            Plan {
                stop_at: Some(k),
                ..Plan::default()
            },
        );
        if stopped.turns().len() > 1 {
            wrong.push(format!("turn-once: stop at line {k} ended the turn twice"));
        }
        if stopped.approved_alone(&base.answers) {
            wrong.push(format!(
                "never-by-default: stop at line {k} approved a call"
            ));
        }
        let heard = stopped.writes.len() > silent.writes.len()
            || stopped.turns().first().is_some_and(|t| *t == "stopped");
        if k <= ends && !heard {
            wrong.push(format!("stop: ignored at line {k}"));
        }

        let dead = play(
            adapter,
            case.script,
            Plan {
                die_at: Some(k),
                ..Plan::default()
            },
        );
        let turns = dead.turns();
        if turns.len() > 1 {
            wrong.push(format!("turn-once: death at line {k} ended the turn twice"));
        }
        if dead.approved_alone(&base.answers) {
            wrong.push(format!(
                "never-by-default: death at line {k} approved a call"
            ));
        }
        if k <= ends && turns.iter().any(|t| *t == "done") {
            wrong.push(format!("death: at line {k} the turn was called done"));
        }
        if per_turn && turns.is_empty() {
            wrong.push(format!("death: at line {k} the turn never ended"));
        }
    }

    if let Some(unknown) = case.unknown_request {
        let (mut p, _) = started(adapter, Plan::default());
        let before = p.played.writes.len();
        let value: Value = serde_json::from_str(unknown).expect("a request");
        p.drive(|d, out| d.line(&value, out));
        if p.played.writes.len() == before {
            wrong.push("unknown-request: the engine is left waiting".into());
        }
        if p.played.seen.iter().any(|s| s.get("ask").is_some()) {
            wrong.push("unknown-request: shown as a card".into());
        }
    }
    wrong
}

/// Order, and nothing lost or doubled, in one whole turn.
fn check_shape(played: &Played, stops: bool, wrong: &mut Vec<String>) {
    let turns = played.turns();
    if turns.len() != 1 || (!stops && *turns[0] != "done") {
        wrong.push(format!("turn-once: the turn ended {turns:?}"));
    }
    let read = played.seen.iter().filter(|s| s["read"] == CLIENT).count();
    if read != 1 {
        wrong.push(format!("read-once: the message was said read {read} times"));
    }
    let (mut open, mut calls) = (HashSet::new(), HashSet::new());
    let mut deltas: HashMap<&str, String> = HashMap::new();
    let mut messages = HashSet::new();
    let (mut lasts, mut over) = (0, false);
    for seen in &played.seen {
        if seen.get("turn").is_some() {
            over = true;
            continue;
        }
        let event = &seen["event"];
        let type_ = event["type"].as_str().unwrap_or_default();
        if over
            && (seen.get("delta").is_some()
                || seen.get("ask").is_some()
                || matches!(type_, "message" | "tool_started" | "tool_ended"))
        {
            wrong.push(format!("order: {seen} after the turn ended"));
        }
        if let Some(delta) = seen["delta"].as_array() {
            let id = delta[0].as_str().unwrap_or_default();
            if messages.contains(id) {
                wrong.push(format!(
                    "order: text for message {id} after it was complete"
                ));
            }
            deltas
                .entry(id)
                .or_default()
                .push_str(delta[1].as_str().unwrap_or_default());
        }
        let call = event["call_id"].as_str().unwrap_or_default();
        match type_ {
            "tool_started" => {
                open.insert(call);
                if !calls.insert(call) {
                    wrong.push(format!("doubled: call {call} started twice"));
                }
            }
            "tool_ended" if !open.remove(call) => {
                wrong.push(format!("order: call {call} ended and was not running"));
            }
            "message" => {
                let id = event["id"].as_str().unwrap_or_default();
                if !messages.insert(id) {
                    wrong.push(format!("doubled: message {id}"));
                }
                if let Some(streamed) = deltas.get(id)
                    && event["text"] != streamed.as_str()
                {
                    wrong.push(format!("doubled: message {id} is not its streamed text"));
                }
                lasts += usize::from(event["last"] == true);
            }
            _ => {}
        }
    }
    for id in deltas.keys().filter(|id| !messages.contains(**id)) {
        if !stops {
            wrong.push(format!(
                "lost: message {id} was streamed and never completed"
            ));
        }
    }
    let done = turns.first().is_some_and(|t| **t == "done");
    if done && !stops && lasts != 1 {
        wrong.push(format!("last: a finished turn has {lasts} answers"));
    }
    if done && !stops && !open.is_empty() {
        wrong.push(format!("lost: calls {open:?} never ended"));
    }
    if played.seen.iter().any(|s| s.to_string().contains(PICTURE)) {
        wrong.push("picture: base64 in what the client is shown".into());
    }
}

#[test]
fn every_adapter_conforms_on_its_recorded_frames() {
    let mut wrong = Vec::new();
    for case in CASES {
        let adapter = adapter::of(std::path::Path::new("/nobody"), case.agent).expect("an adapter");
        let found = check(adapter.as_ref(), case);
        wrong.extend(
            found
                .iter()
                .map(|w| format!("{} / {}: {w}", case.agent, case.name)),
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_adapter_has_recorded_frames() {
    for adapter in adapter::ALL.iter() {
        assert!(
            CASES.iter().any(|c| c.agent == adapter.agent()),
            "no recording of {}",
            adapter.agent()
        );
    }
}
