//! The replay file (`*.replay.jsonl`): a header line and the recorded stream, versioned.
//!
//! ```text
//! {"atlas_replay":1,"body":"claude-stream","origin":"recorded","cli":"claude 2.1.141","recorded_at":1765272000,…}
//! {"type":"assistant", … }        <- the engine's own stdout, one line each
//! ```
//!
//! `body` is an engine's raw stream ([`Body`](crate::crew::engine::dry::Body): parsed by that engine's own module) or
//! `neutral`, a list of events a person or a test writes (`{"tool","input","output","failed"}`, `{"reply"}`,
//! `{"usage"}`, `{"session"}`), played as a claude stream. A reader accepts a version up to its own and refuses a
//! greater one whole; a field or an event type it does not know is ignored, which is not a version change.

use std::collections::BTreeMap;

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use crate::crew::engine::dry::{Body, Replay};

/// The newest format this hostd reads.
pub const VERSION: u64 = 1;

/// Where a recording came from.
pub const ORIGINS: [&str; 3] = ["recorded", "vendor", "authored"];

pub const NEWER: &str = "crew.replay.newer";

/// A replay file read.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub replay: Replay,
    /// The header's `origin`: `recorded`, `vendor` or `authored` (`authored` when the file has no header).
    pub origin: String,
    pub cli: Option<String>,
    pub version: u64,
    /// The header's `prompt_sha256`, when the file has one.
    pub prompt_sha256: Option<String>,
}

/// `crew.replay.newer`: a replay of a format this atlas does not read.
pub fn newer(version: u64) -> Coded {
    Coded::new(
        NEWER,
        json!({"version": version, "max": VERSION}),
        format!("this replay is format {version}; this atlas reads up to {VERSION}: update atlas"),
    )
}

fn invalid(text: String) -> Coded {
    super::invalid("replay", text)
}

/// Read a replay file. `hint` names the body of a file with no header (the engine fixtures of `engine/testdata`);
/// with a header, the header says.
pub fn parse(text: &str, hint: Option<Body>) -> Result<Parsed, Coded> {
    let mut lines = text.lines().skip_while(|l| l.trim().is_empty());
    let first = lines.next().unwrap_or_default();
    let header = serde_json::from_str::<Value>(first)
        .ok()
        .filter(|v| v.get("atlas_replay").is_some());
    let Some(h) = header else {
        let body = hint.ok_or_else(|| {
            invalid("the file has no header line ({\"atlas_replay\": 1, \"body\": ...})".into())
        })?;
        return Ok(Parsed {
            replay: Replay {
                body,
                stdout: text.to_string(),
                files: BTreeMap::new(),
            },
            origin: "authored".into(),
            cli: None,
            version: VERSION,
            prompt_sha256: None,
        });
    };
    let version = h["atlas_replay"]
        .as_u64()
        .ok_or_else(|| invalid("atlas_replay must be a whole number".into()))?;
    if version > VERSION {
        return Err(newer(version));
    }
    let origin = h["origin"].as_str().unwrap_or("authored").to_string();
    let rest = lines.collect::<Vec<_>>().join("\n");
    let body_name = h["body"].as_str().unwrap_or_default();
    let (body, stdout) = if body_name == "neutral" {
        (Body::Claude, neutral_to_claude(&rest)?)
    } else {
        let body = Body::from_name(body_name)
            .ok_or_else(|| invalid(format!("unknown replay body {body_name:?}")))?;
        (body, format!("{rest}\n"))
    };
    let files = h["files"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    Ok(Parsed {
        replay: Replay {
            body,
            stdout,
            files,
        },
        origin,
        cli: h["cli"].as_str().map(str::to_string),
        version,
        prompt_sha256: h["prompt_sha256"].as_str().map(str::to_string),
    })
}

/// The header line of a recording of `body`.
pub fn header(
    body: Body,
    origin: &str,
    cli: Option<&str>,
    task: Option<&str>,
    prompt_sha256: &str,
    recorded_at: u64,
) -> String {
    json!({
        "atlas_replay": VERSION,
        "body": body.name(),
        "origin": origin,
        "cli": cli,
        "recorded_at": recorded_at,
        "hostd": env!("CARGO_PKG_VERSION"),
        "task": task,
        "prompt_sha256": prompt_sha256,
    })
    .to_string()
}

/// Neutral events as the stream `claude -p --output-format stream-json` prints, for claude's own parser.
fn neutral_to_claude(body: &str) -> Result<String, Coded> {
    let mut out = Vec::new();
    let (mut reply, mut session, mut usage) = (String::new(), None::<String>, None::<Value>);
    let mut calls = 0;
    for (i, line) in body
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let v: Value = serde_json::from_str(line)
            .map_err(|e| invalid(format!("replay line {}: {e}", i + 2)))?;
        if let Some(tool) = v["tool"].as_str() {
            calls += 1;
            let id = format!("toolu_{calls}");
            out.push(json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": id, "name": tool, "input": v["input"]}]}}));
            out.push(json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": id,
                 "content": v["output"].as_str().unwrap_or_default(),
                 "is_error": v["failed"].as_bool().unwrap_or(false)}]}}));
        } else if let Some(r) = v["reply"].as_str() {
            reply = r.to_string();
        } else if let Some(s) = v["session"].as_str() {
            session = Some(s.to_string());
        } else if v["usage"].is_object() {
            usage = Some(v["usage"].clone());
        }
        // Any other event type is ignored: a newer writer may add them (rule 2 of the format).
    }
    let mut result = json!({"type": "result", "subtype": "success", "is_error": false,
                            "result": reply, "session_id": session});
    if let Some(u) = usage {
        result["usage"] = json!({
            "input_tokens": u["input_tokens"],
            "output_tokens": u["output_tokens"],
            "cache_read_input_tokens": u["cache_read"],
            "cache_write_input_tokens": u["cache_write"],
        });
        result["total_cost_usd"] = u["cost_usd"].clone();
        result["duration_ms"] = u["duration_ms"].clone();
    }
    out.push(result);
    Ok(out.iter().map(|v| v.to_string() + "\n").collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_replay_is_refused_whole() {
        let e = parse(
            "{\"atlas_replay\":2,\"body\":\"claude-stream\"}\n{}\n",
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, NEWER);
        assert_eq!(e.args["version"], 2);
        assert_eq!(e.args["max"], VERSION);
    }

    #[test]
    fn an_unknown_header_field_and_event_type_are_ignored() {
        let text = concat!(
            "{\"atlas_replay\":1,\"body\":\"neutral\",\"colour\":\"red\"}\n",
            "{\"tool\":\"Bash\",\"input\":{\"command\":\"ls\"},\"output\":\"a\",\"failed\":false}\n",
            "{\"hologram\":true}\n",
            "{\"reply\":\"done\"}\n"
        );
        let p = parse(text, None).unwrap();
        assert_eq!(p.replay.body, Body::Claude);
        assert!(p.replay.stdout.contains("\"tool_use\""));
        assert!(p.replay.stdout.contains("\"result\":\"done\""));
    }

    #[test]
    fn a_file_without_a_header_needs_the_body_named() {
        assert_eq!(parse("{}\n", None).unwrap_err().code, super::super::INVALID);
        let p = parse("{\"type\":\"result\"}\n", Some(Body::Opencode)).unwrap();
        assert_eq!(
            (p.replay.body, p.origin.as_str()),
            (Body::Opencode, "authored")
        );
    }

    #[test]
    fn an_unknown_body_and_a_broken_line_name_themselves() {
        let e = parse("{\"atlas_replay\":1,\"body\":\"gemini\"}\n", None).unwrap_err();
        assert!(e.message.contains("gemini"), "{}", e.message);
        let e = parse(
            "{\"atlas_replay\":1,\"body\":\"neutral\"}\nnot json\n",
            None,
        )
        .unwrap_err();
        assert!(e.message.contains("line 2"), "{}", e.message);
    }
}
