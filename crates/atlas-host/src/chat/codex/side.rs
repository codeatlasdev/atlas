//! The question beside codex's turn.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::aside::{Asked, Told};
use super::super::driver::{Out, Outs, text};
use super::Codex;

/// The side question: codex has none of its own, so it is a turn of a thread that is forked for it, reads only and is
/// not kept. `thread` stays after the answer, so what codex still says of it is not taken for the chat's.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Side {
    pub(super) asked: Option<Asked>,
    pub(super) thread: Option<String>,
    pub(super) turn: Option<String>,
    pub(super) said: String,
}

const ASIDE: &str = "This is a side question about the conversation so far. Answer it in a few sentences from what you \
already know. Do not run commands, call tools or change anything.";

impl Codex {
    /// The thread the side question is asked in: the chat's as it stands, else, with nothing said yet, an empty one.
    pub(super) fn open_side(&mut self, out: &mut Outs) {
        let Some(asked) = &self.side.asked else {
            return;
        };
        let id = Some(asked.id.clone());
        if self.talked {
            let params = json!({"threadId": self.thread, "ephemeral": true, "excludeTurns": true,
                                "developerInstructions": ASIDE});
            self.request_as("aside/thread", out, "thread/fork", id, params);
        } else {
            let params =
                json!({"cwd": self.cwd, "ephemeral": true, "developerInstructions": ASIDE});
            self.request_as("aside/thread", out, "thread/start", id, params);
        }
    }

    /// An answer to what the side question asked of codex; one that was withdrawn meanwhile starts nothing.
    pub(super) fn side_opened(&mut self, name: &str, id: Option<&str>, r: &Value, out: &mut Outs) {
        let Some(asked) = self
            .side
            .asked
            .as_ref()
            .filter(|a| Some(a.id.as_str()) == id)
        else {
            return;
        };
        if name == "aside/turn" {
            self.side.turn = r["turn"]["id"].as_str().map(Into::into);
            return;
        }
        let words = asked.words().into_owned();
        let thread = text(&r["thread"]["id"]).to_string();
        let mut params = json!({
            "threadId": thread, "input": [{"type": "text", "text": words}],
            "approvalPolicy": "never", "sandboxPolicy": {"type": "readOnly"},
        });
        for (key, chosen) in [
            ("model", &self.options.model),
            ("effort", &self.options.effort),
        ] {
            if let Some(value) = chosen {
                params[key] = value.clone().into();
            }
        }
        self.side.thread = Some(thread);
        let id = id.map(Into::into);
        self.request_as("aside/turn", out, "turn/start", id, params);
    }

    pub(super) fn side_ends(&mut self, told: Told, out: &mut Outs) {
        self.side.turn = None;
        self.side.said.clear();
        if let Some(asked) = self.side.asked.take() {
            out.push_back(Out::Aside(asked.id, told));
        }
    }

    /// What codex says of the side question's thread.
    pub(super) fn side_line(&mut self, method: &str, p: &Value, out: &mut Outs) {
        let Some(asked) = &self.side.asked else {
            return;
        };
        match method {
            "item/agentMessage/delta" => {
                let more = Told::More(text(&p["delta"]).into());
                out.push_back(Out::Aside(asked.id.clone(), more));
            }
            "item/completed" if p["item"]["type"] == "agentMessage" => {
                self.side.said = text(&p["item"]["text"]).into();
            }
            "turn/completed" => {
                let turn = &p["turn"];
                let told = match text(&turn["status"]) {
                    "completed" => Told::Done(std::mem::take(&mut self.side.said)),
                    "interrupted" => Told::Stopped,
                    _ => Told::Failed(text(&turn["error"]["message"]).into()),
                };
                self.side_ends(told, out);
                let params = json!({"threadId": self.side.thread});
                self.request(out, "thread/unsubscribe", None, params);
            }
            _ => {}
        }
    }
}
