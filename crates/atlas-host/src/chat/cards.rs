//! The cards an engine waits on: put up, answered, taken down.

use serde_json::{Map, Value};

use super::driver::{Answer, Ask, Outs};
use super::journal::Input;
use super::session::{Inner, map};
use crate::crew::run_events::RunEvent;
use crate::server::Hub;

impl Inner {
    /// The card of the engine's request `id`: named by the process too, so an answer to an earlier one's card never
    /// reaches this one.
    pub(super) fn card(&self, id: &str) -> String {
        format!("{}-{id}", self.epoch)
    }

    pub(super) fn ask(&mut self, hub: &Hub, mut ask: Ask) {
        // Kept on the card itself, so a client that opens the chat later reads the same.
        super::plan::fill(&self.record.cwd, &mut ask.show);
        let id = self.card(&ask.id);
        let mut card = ask.show.clone();
        card["id"] = id.clone().into();
        card["tool"] = ask.tool.clone().into();
        card["kind"] = if ask.question { "question" } else { "approval" }.into();
        let extra = map("ask", card);
        let (req, tool) = (id, ask.tool.clone());
        let on = if ask.question { "question" } else { "call" };
        self.asks.insert(req.clone(), ask);
        self.emit(
            hub,
            RunEvent::ApprovalHeld {
                req,
                tool,
                // No time limit: the engine waits for the person, as it does in its terminal.
                expires_at: 0,
            },
            extra,
        );
        self.phase(hub, "waiting", Some(on));
    }

    /// A card is over. `by`: who answered it.
    pub(super) fn resolve(
        &mut self,
        hub: &Hub,
        id: &str,
        decision: &str,
        source: &str,
        extra: Map<String, Value>,
    ) {
        if self.asks.remove(id).is_none() {
            return;
        }
        self.emit(
            hub,
            RunEvent::ApprovalResolved {
                req: id.into(),
                decision: decision.into(),
                source: source.into(),
            },
            extra,
        );
        if self.asks.is_empty() && self.record.running.is_some() {
            self.phase(hub, "running", None);
        }
    }

    pub(super) fn answer(
        &mut self,
        hub: &Hub,
        id: &str,
        answer: &Answer,
        by: &str,
        out: &mut Outs,
    ) -> bool {
        let Some(ask) = self.asks.get(id).cloned() else {
            return false;
        };
        self.log(Input::Answer {
            card: id.into(),
            answer: answer.clone(),
            by: by.into(),
        });
        let mut answer = answer.clone();
        // Only what the card named can be granted for more than this call.
        answer.always &= ask.show["always"] == true;
        self.driver.answer(&ask, &answer, out);
        let allowed = answer.allows(ask.question);
        let decision = if allowed { "allow" } else { "deny" };
        let mut extra = map("by", by.into());
        // Kept only where it reached the engine with the no.
        if let Some(why) = answer.why()
            && ask.show["takes_reason"] == true
        {
            extra.insert("reason".into(), why.into());
        }
        // What a question was answered with, for who opens the chat later.
        if allowed && ask.question {
            extra.insert("answers".into(), Value::Object(answer.answers));
        }
        self.resolve(hub, id, decision, "person", extra);
        true
    }
}
