//! `atlas chat export`: the record of a chat as Markdown or JSON.

use std::fmt::Write;
use std::path::Path;

use atlas_i18n::t;
use serde_json::{Value, json};

use super::{Fail, Format, Host, out, str_of};

pub(super) async fn export(
    host: &Host,
    conversation: &str,
    format: Format,
    output: Option<&Path>,
    debug: bool,
) -> Result<(), Fail> {
    let mut entry = host.entry(conversation).await?;
    let mut since = host
        .call("chat_since", json!({"conversation": conversation}))
        .await?;
    entry["events"] = since["events"].take();
    entry["truncated"] = since["truncated"].take();
    if debug {
        let frames = host
            .call("chat_debug", json!({"conversation": conversation}))
            .await?;
        // hostd took the environment's secrets out; this takes what looks like one by its shape or name.
        entry["frames"] = atlas_core::redact::redact(str_of(&frames, "frames")).into();
    }
    let text = match format {
        Format::Json => entry.to_string(),
        Format::Md => markdown(&entry),
    };
    match output {
        None => out(&text),
        // A conversation is the person's own: nobody else on the machine reads the file.
        Some(path) => {
            atlas_core::fs::write_atomic(path, text.as_bytes(), atlas_core::fs::Mode::OwnerOnly)
                .map_err(|e| Fail::new("chat.failed", &format!("{}: {e}", path.display())))?
        }
    }
    Ok(())
}

fn markdown(chat: &Value) -> String {
    let mut md = format!(
        "# {} · {}\n\n`{}`\n",
        str_of(chat, "agent"),
        str_of(chat, "conversation"),
        str_of(chat, "cwd")
    );
    if chat["truncated"] == true {
        let _ = write!(md, "\n_{}_\n", t!("cmd_chat_md_truncated"));
    }
    for line in chat["events"].as_array().into_iter().flatten() {
        if let Some(text) = line["prompt"]["text"].as_str() {
            let who = line["prompt"]["from"]["name"]
                .as_str()
                .map_or_else(|| t!("cmd_chat_md_you"), Into::into);
            let _ = write!(md, "\n## {who}\n\n{text}\n");
        }
        let event = &line["event"];
        match str_of(event, "type") {
            "message" => {
                let _ = write!(
                    md,
                    "\n## {}\n\n{}\n",
                    str_of(chat, "agent"),
                    str_of(event, "text")
                );
            }
            "tool_ended" => {
                let failed = if event["ok"] == false {
                    format!(" ({})", t!("cmd_chat_md_failed"))
                } else {
                    String::new()
                };
                let _ = write!(
                    md,
                    "\n- `{}`{failed} {}\n",
                    str_of(event, "tool"),
                    str_of(event, "summary")
                );
            }
            _ => {}
        }
    }
    if let Some(frames) = chat["frames"].as_str() {
        let _ = write!(
            md,
            "\n## {}\n\n````jsonl\n{}\n````\n",
            t!("cmd_chat_md_frames"),
            frames.trim_end()
        );
    }
    md
}
