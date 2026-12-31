//! `atlas chat aside`: a question beside the turn, answered from the conversation and never part of it.

use atlas_host::paths;
use atlas_i18n::t;
use atlas_look::Out;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::fail::Fail;
use super::{Host, out, print, str_of};

fn state(a: &Value) -> String {
    match str_of(a, "state") {
        "waiting" | "running" => t!("cmd_chat_running"),
        "failed" => a["why"]
            .as_str()
            .map_or_else(|| t!("cmd_chat_aside_no_answer"), Into::into),
        "stopped" => t!("cmd_chat_aside_stopped"),
        _ => String::new(),
    }
}

/// The questions a chat keeps, oldest first.
async fn list(host: &Host, conversation: &str, json: bool) -> Result<(), Fail> {
    let view = host.peek(conversation).await?;
    let look = Out::stdout();
    print(json, &json!({"asides": view["asides"]}), |v| {
        for a in v["asides"].as_array().into_iter().flatten() {
            let (question, id) = (
                look.strong(str_of(a, "question")),
                look.dim(str_of(a, "id")),
            );
            out(&format!("{question}  {id}"));
            let answer = Some(str_of(a, "answer")).filter(|t| !t.is_empty());
            out(&answer.map_or_else(|| state(a), Into::into));
        }
    });
    Ok(())
}

pub(super) async fn aside(
    host: &Host,
    conversation: &str,
    question: Option<&str>,
    after: Option<&str>,
    json: bool,
) -> Result<(), Fail> {
    let Some(question) = question else {
        return list(host, conversation, json).await;
    };
    // Listening before asking, so the answer does not come in between.
    let mut pushed = host.client.events();
    let id = paths::new_id();
    let asked =
        json!({"conversation": conversation, "id": id, "question": question, "after": after});
    let mut last = host.call("chat_aside", asked).await?["aside"].take();
    let down = || Fail::new("chat.hostd_down", "hostd closed the connection").next("atlas hostd");
    while matches!(str_of(&last, "state"), "waiting" | "running") {
        match pushed.recv().await {
            Ok(line) if line["ev"] == "disconnected" => return Err(down()),
            Ok(line) if line["ev"] == "chat_aside" && line["aside"]["id"] == id.as_str() => {
                last = line["aside"].clone();
            }
            Ok(_) => {}
            // Fell behind: the chat has what was missed.
            Err(RecvError::Lagged(_)) => {
                let mut view = host.peek(conversation).await?;
                let mut all = view["asides"].as_array_mut().into_iter().flatten();
                last = all
                    .find(|a| a["id"] == id.as_str())
                    .map(Value::take)
                    .ok_or_else(down)?;
            }
            Err(RecvError::Closed) => return Err(down()),
        }
    }
    let ended = |code: &str| {
        let why = last["why"].as_str().unwrap_or("no answer came");
        Fail::new(code, why).arg("id", &id)
    };
    match str_of(&last, "state") {
        "done" => print(json, &json!({ "aside": last }), |v| {
            out(str_of(&v["aside"], "answer"));
        }),
        "stopped" => return Err(ended("chat.aside_stopped")),
        _ => return Err(ended("chat.aside_failed")),
    }
    Ok(())
}
