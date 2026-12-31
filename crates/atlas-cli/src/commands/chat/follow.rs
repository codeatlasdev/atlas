//! `atlas chat follow`: the events of one turn, from the record and then as they happen, until it ends.

use std::collections::HashMap;

use atlas_i18n::t;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::{Fail, Host, out, str_of};

struct Follow {
    turn: String,
    since: Option<u64>,
    json: bool,
    /// The numbering and the last event seen: a replay and a push may carry the same one.
    generation: u64,
    seq: u64,
    /// Per message being written, the offset its next chunk has.
    text: HashMap<String, u64>,
    /// Past the first replay: a removal now is the one of the message waited for, not an earlier one of the same id.
    live: bool,
}

/// How the turn ended.
type End = Option<Result<(), Fail>>;

impl Follow {
    fn line(&mut self, line: &Value, conversation: &str) -> End {
        let ours = str_of(line, "turn") == self.turn;
        let seq = line["seq"].as_u64();
        match str_of(line, "ev") {
            "chat_run" => {
                let seq = seq.unwrap_or_default();
                if seq <= self.seq {
                    return None;
                }
                self.seq = seq;
            }
            "chat_text" => {
                let offset = line["offset"].as_u64().unwrap_or_default();
                let id = str_of(line, "message_id");
                if self.text.get(id).is_some_and(|next| offset < *next) {
                    return None;
                }
                let len = str_of(line, "text").chars().count() as u64;
                self.text.insert(id.into(), offset + len);
            }
            "chat_peek" => {}
            _ => return None,
        }
        if ours || self.since.is_some_and(|s| seq.is_some_and(|seq| seq > s)) {
            if self.json {
                out(&line.to_string());
            } else {
                human(&line["event"], line);
            }
        }
        let event = &line["event"];
        if self.live
            && !ours
            && event["type"] == "notice"
            && event["code"] == "message"
            && event["params"]["id"] == self.turn.as_str()
            && event["params"]["state"] == "not_sent"
        {
            return Some(Err(Fail::new(
                "chat.message_removed",
                "the message was removed from the queue before it was sent",
            )
            .next(&format!("atlas chat queue {conversation}"))));
        }
        if !ours || event["type"] != "phase" {
            return None;
        }
        let next = format!("atlas chat export {conversation}");
        match line["event"]["phase"].as_str() {
            Some("done") => Some(Ok(())),
            Some("failed") => Some(Err(
                Fail::new("chat.turn_failed", "the turn failed").next(&next)
            )),
            Some("cancelled") => Some(Err(
                Fail::new("chat.turn_stopped", "the turn was stopped").next(&next)
            )),
            _ => None,
        }
    }

    async fn replay(&mut self, host: &Host, conversation: &str) -> Result<(Vec<Value>, u64), Fail> {
        let mut v = host
            .call(
                "chat_since",
                json!({"conversation": conversation, "gen": self.generation, "seq": self.seq}),
            )
            .await?;
        let generation = v["gen"].as_u64().unwrap_or_default();
        let events = match v["events"].take() {
            Value::Array(events) => events,
            _ => Vec::new(),
        };
        Ok((events, generation))
    }
}

/// A line for a person: what was said, what was done, what waits.
fn human(event: &Value, line: &Value) {
    match str_of(event, "type") {
        "message" => out(str_of(event, "text")),
        "tool_ended" => out(&format!(
            "• {} {}",
            str_of(event, "tool"),
            str_of(event, "summary")
        )),
        "approval_held" => out(&t!(
            "cmd_chat_waits",
            tool = str_of(event, "tool"),
            ask = str_of(&line["ask"], "id")
        )),
        // Why an agent took nothing: without these a person only reads that the turn failed.
        "notice" => {
            let param = |key: &str| str_of(&event["params"], key);
            match str_of(event, "code") {
                "sign_in" => out(&t!(
                    "cmd_chat_sign_in",
                    how = param("how"),
                    methods = param("methods")
                )),
                "acp_version" => out(&t!("cmd_chat_acp_version", version = param("version"))),
                "command_output" => out(param("text")),
                "acp_no_pictures" => out(&t!("cmd_chat_no_pictures")),
                _ => {}
            }
        }
        _ => {}
    }
}

/// The turn of the newest phase: the running one, else the last that ran.
fn newest_turn(events: &[Value]) -> Option<&str> {
    events
        .iter()
        .rev()
        .filter(|l| l["event"]["type"] == "phase")
        .find_map(|l| l["turn"].as_str().filter(|t| !t.is_empty()))
}

pub(super) async fn follow(
    host: &Host,
    conversation: &str,
    turn: Option<String>,
    since: Option<u64>,
    json: bool,
) -> Result<(), Fail> {
    // Listening before the replay, so nothing falls between them.
    let mut pushed = host.client.events();
    let mut f = Follow {
        turn: String::new(),
        since,
        json,
        generation: 0,
        seq: 0,
        text: HashMap::new(),
        live: false,
    };
    let (events, generation) = f.replay(host, conversation).await?;
    f.generation = generation;
    f.turn = match turn {
        Some(turn) => {
            if !events.iter().any(|l| l["turn"] == turn.as_str()) {
                let view = host.peek(conversation).await?;
                let waits = view["queue"]["items"]
                    .as_array()
                    .is_some_and(|q| q.iter().any(|m| m["client_id"] == turn.as_str()));
                if !waits {
                    return Err(Fail::new("chat.unknown_turn", "there is no such turn")
                        .next(&format!("atlas chat export {conversation}")));
                }
            }
            turn
        }
        None => match newest_turn(&events) {
            Some(turn) => turn.to_string(),
            None => return Ok(()),
        },
    };
    for line in &events {
        if let Some(end) = f.line(line, conversation) {
            return end;
        }
    }
    f.live = true;
    loop {
        match pushed.recv().await {
            Ok(line) if line["ev"] == "disconnected" => break,
            Ok(line) if line["conversation"] == conversation => {
                if let Some(end) = f.line(&line, conversation) {
                    return end;
                }
            }
            Ok(_) => {}
            // Fell behind: the record has what was missed.
            Err(RecvError::Lagged(_)) => {
                let (events, _) = f.replay(host, conversation).await?;
                for line in &events {
                    if let Some(end) = f.line(line, conversation) {
                        return end;
                    }
                }
            }
            Err(RecvError::Closed) => break,
        }
    }
    Err(Fail::new("chat.hostd_down", "hostd closed the connection").next("atlas hostd"))
}
