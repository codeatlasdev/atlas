//! The cards an engine waits on: put up, answered, taken down.

use serde_json::{Map, Value};

use super::driver::{Answer, Ask, BYPASS, MANUAL, Outs};
use super::journal::Input;
use super::session::{Inner, map};
use crate::engine_events::RunEvent;
use crate::server::Hub;

/// Whether the card asks leave for an action, which Bypass never does. A question, and a plan before it is carried out, ask
/// for the person's opinion.
fn asks_leave(ask: &Ask) -> bool {
    !ask.question
        && ask.tool != "ExitPlanMode"
        && ask.show["plan"].is_null()
        && ask.show["plan_file"].is_null()
}

fn yes() -> Answer {
    Answer {
        allow: Some(true),
        ..Answer::default()
    }
}

/// The modes a client offers: the engine's own, else the two every engine has here.
pub(super) fn offered(own: &[String]) -> Vec<String> {
    if own.is_empty() {
        vec![MANUAL.into(), BYPASS.into()]
    } else {
        own.to_vec()
    }
}

impl Inner {
    /// Whether no action of this chat waits for the person: the mode they chose, else the one the engine started in.
    pub(super) fn bypasses(&self) -> bool {
        let mode = self.record.mode.as_ref();
        mode.or(self.driver.options().mode.as_ref())
            .is_some_and(|m| m == BYPASS)
    }

    /// The modes a client offers: the engine's own, else the two every engine has here.
    pub(super) fn modes(&self) -> Vec<String> {
        offered(&self.driver.options().modes)
    }

    /// The person chose Bypass: what waits for a yes gets it.
    pub(super) fn allow_waiting(&mut self, hub: &Hub, out: &mut Outs) {
        let waiting: Vec<String> = self
            .asks
            .iter()
            .filter(|(_, ask)| asks_leave(ask))
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            self.answer(hub, &id, &yes(), BYPASS, out);
        }
    }

    /// The card of the engine's request `id`: named by the process too, so an answer to an earlier one's card never
    /// reaches this one.
    pub(super) fn card(&self, id: &str) -> String {
        format!("{}-{id}", self.epoch)
    }

    pub(super) fn ask(&mut self, hub: &Hub, mut ask: Ask, out: &mut Outs) {
        let id = self.card(&ask.id);
        if asks_leave(&ask) && self.bypasses() {
            self.log(Input::Answer {
                card: id,
                answer: yes(),
                by: BYPASS.into(),
            });
            self.driver.answer(&ask, &yes(), out);
            return;
        }
        // Kept on the card itself, so a client that opens the chat later reads the same.
        super::plan::fill(&self.record.cwd, &mut ask.show);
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

    /// The turn is over: no card of it waits any more.
    pub(super) fn expire_asks(&mut self, hub: &Hub) {
        let waiting: Vec<String> = self.asks.keys().cloned().collect();
        for id in waiting {
            self.asks.remove(&id);
            let gone = RunEvent::ApprovalResolved {
                req: id,
                decision: "timeout".into(),
                source: "none".into(),
            };
            self.emit(hub, gone, Map::new());
        }
    }

    /// `by`: the client whose person answered, or [`BYPASS`].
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
        let by_mode = by == BYPASS;
        // Done again after a restart: the yes to a card nobody was shown is not news.
        if by_mode && self.redoing && !self.feed.open_cards().iter().any(|c| c == id) {
            self.asks.remove(id);
            return true;
        }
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
        let source = if by_mode { "mode" } else { "person" };
        self.resolve(hub, id, decision, source, extra);
        true
    }
}
