//! `atlas chat tell`: the person's words for one helper, and how a message is read for it and for `send`.

use std::io::Read;

use atlas_host::paths;
use atlas_i18n::t;
use serde_json::json;

use super::fail::Fail;
use super::{Host, out, print, str_of};

/// `-`: the input is the message.
pub(super) fn message_text(text: String) -> Result<String, Fail> {
    if text != "-" {
        return Ok(text);
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| Fail::new("chat.failed", &e.to_string()))?;
    Ok(text)
}

pub(super) async fn tell(
    host: &Host,
    conversation: String,
    helper: String,
    text: String,
    client_id: Option<String>,
    json: bool,
) -> Result<(), Fail> {
    let text = message_text(text)?;
    let client_id = client_id.unwrap_or_else(paths::new_id);
    let args = json!({"conversation": conversation, "client_id": client_id, "helper": helper, "text": text});
    let mut v = host
        .call("chat_tell", args)
        .await
        .map_err(|f| f.arg("client_id", &client_id))?;
    v["conversation"] = conversation.into();
    v["helper"] = helper.into();
    v["client_id"] = client_id.into();
    print(json, &v, |v| {
        let (id, state) = (str_of(v, "client_id"), str_of(v, "state"));
        out(&t!("cmd_chat_sent", id = id, state = state));
    });
    Ok(())
}
