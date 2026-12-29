//! An engine of our own that keeps every rule, and the same one breaking one at a time: each check of [`super::check`]
//! is seen to pass and to fail.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Case, PICTURE, check};
use crate::chat::adapter::{Adapter, Capabilities};
use crate::chat::driver::{
    Answer, Ask, Driver, Ended, Message, Options, Out, Outcome, Outs, message, text, tool_ended,
    tool_started, write,
};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Fault {
    #[default]
    None,
    TurnTwice,
    DoneOnDeath,
    AllowsByItself,
    NeverRead,
    DoubledText,
    JunkEndsTurn,
    IgnoresStop,
    EndWithoutStart,
    SilentOnRequest,
    LeaksPicture,
}

const SCRIPT: &str = r#">{"type":"prompt"}
{"type":"read"}
{"type":"tool","id":"c1"}
{"type":"ask","id":"a1"}
>{"type":"answer"}
{"type":"tool_end","id":"c1","picture":"QVRMQVNQSUNUVVJF"}
{"type":"delta","text":"done"}
{"type":"message","text":"done"}
{"type":"done"}
"#;

struct Scripted(Fault);

impl Adapter for Scripted {
    fn agent(&self) -> &'static str {
        "scripted"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn args(&self, _session: &str, _resume: bool) -> Option<Vec<String>> {
        Some(Vec::new())
    }

    fn driver(&self, _cwd: PathBuf, _resume: Option<String>) -> Box<dyn Driver> {
        Box::new(Engine {
            fault: self.0,
            client: None,
            options: Options::default(),
        })
    }

    fn probe_args(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Engine {
    fault: Fault,
    client: Option<String>,
    options: Options,
}

impl Driver for Engine {
    fn line(&mut self, v: &Value, out: &mut Outs) {
        let fault = self.fault;
        let id = text(&v["id"]);
        match text(&v["type"]) {
            "read" if fault != Fault::NeverRead => out.extend(self.client.take().map(Out::Read)),
            "tool" if fault != Fault::EndWithoutStart => {
                tool_started(out, id, "bash", &json!({}), None);
            }
            "tool_end" => {
                let output = if fault == Fault::LeaksPicture {
                    text(&v["picture"])
                } else {
                    ""
                };
                tool_ended(
                    out,
                    Ended {
                        call_id: id,
                        tool: "bash",
                        input: &Value::Null,
                        output,
                        ok: Some(true),
                        duration_ms: None,
                        parent: None,
                        files: Vec::new(),
                        pictures: Vec::new(),
                    },
                );
            }
            "ask" => {
                if fault == Fault::AllowsByItself {
                    write(out, json!({"type": "answer", "id": id, "allow": true}));
                }
                out.push_back(Out::Ask(Box::new(Ask {
                    id: id.into(),
                    question: false,
                    tool: "bash".into(),
                    show: json!({}),
                    raw: Value::Null,
                })));
            }
            "delta" => {
                let delta = Out::Delta {
                    id: "m1".into(),
                    text: text(&v["text"]).into(),
                };
                if fault == Fault::DoubledText {
                    out.push_back(delta.clone());
                }
                out.push_back(delta);
            }
            "message" => message(out, "m1".into(), text(&v["text"]).into(), true),
            "done" => {
                out.push_back(Out::Turn(Outcome::Done));
                if fault == Fault::TurnTwice {
                    out.push_back(Out::Turn(Outcome::Done));
                }
            }
            "request" if fault != Fault::SilentOnRequest => {
                write(out, json!({"type": "error", "id": id}));
            }
            "zzz_new" if fault == Fault::JunkEndsTurn => {
                out.push_back(Out::Turn(Outcome::Failed("?".into())));
            }
            _ => {}
        }
    }

    fn prompt(&mut self, m: &Message, out: &mut Outs) {
        self.client = Some(m.client_id.clone());
        write(out, json!({"type": "prompt"}));
    }

    fn interrupt(&mut self, out: &mut Outs) {
        if self.fault != Fault::IgnoresStop {
            write(out, json!({"type": "stop"}));
        }
    }

    fn answer(&mut self, ask: &Ask, answer: &Answer, out: &mut Outs) {
        write(
            out,
            json!({"type": "answer", "id": ask.id, "allow": answer.allow == Some(true)}),
        );
    }

    fn snapshot(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn restore(&mut self, _state: serde_json::Value) {}

    fn options(&self) -> &Options {
        &self.options
    }

    fn eof(&mut self, _success: bool, out: &mut Outs) {
        if self.fault == Fault::DoneOnDeath {
            out.push_back(Out::Turn(Outcome::Done));
        }
    }
}

fn found(fault: Fault) -> Vec<String> {
    assert!(SCRIPT.contains(PICTURE));
    let case = Case {
        agent: "scripted",
        name: "turn",
        script: SCRIPT,
        unknown_request: Some(r#"{"type":"request","id":"r1"}"#),
    };
    check(&Scripted(fault), &case)
}

#[test]
fn the_scripted_engine_conforms() {
    assert_eq!(found(Fault::None), Vec::<String>::new());
}

#[test]
fn every_broken_engine_is_caught() {
    for (fault, code) in [
        (Fault::TurnTwice, "turn-once:"),
        (Fault::DoneOnDeath, "death:"),
        (Fault::AllowsByItself, "never-by-default:"),
        (Fault::NeverRead, "read-once:"),
        (Fault::DoubledText, "doubled:"),
        (Fault::JunkEndsTurn, "unknown-frame:"),
        (Fault::IgnoresStop, "stop:"),
        (Fault::EndWithoutStart, "order:"),
        (Fault::SilentOnRequest, "unknown-request:"),
        (Fault::LeaksPicture, "picture:"),
    ] {
        let found = found(fault);
        assert!(
            found.iter().any(|w| w.starts_with(code)),
            "{fault:?} is not caught as `{code}`: {found:?}"
        );
    }
}
