//! A signed audit export (R9, #711) is made by one process and checked by another, on another machine in the real
//! use: `atlas hostd --audit-tool` writes it, `atlas crew audit verify --file` reads it. These tests run both as real
//! processes, with the reader in another language and time zone and with the file as a Windows editor, `git` with
//! `autocrlf` or an e-mail gateway leaves it (CRLF line ends).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use atlas_core::audit_chain::hash_line;
use serde_json::{Value, json};

/// The hostd directory of a server: a crew log and one crewmate's, chained the way the writer leaves them.
fn hostd_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "atlas-cli-audit-export-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let crewmate = dir.join("crew").join("c1");
    std::fs::create_dir_all(&crewmate).unwrap();
    std::fs::write(
        crewmate.join("crewmate.json"),
        json!({"id": "c1", "name": "builder", "role": "r", "agent": "claude", "mode": "ask", "created_at": 1})
            .to_string(),
    )
    .unwrap();
    chain(
        &dir.join("crew-audit.jsonl"),
        &[("paused", json!({})), ("resumed", json!({}))],
    );
    let calls: Vec<_> = (0..6)
        .map(|i| {
            // A tool input with a quote, a backslash, a tab, a line break and non-ASCII text: what a JSON line
            // escapes, and where a reader that is not byte-exact would differ.
            let command = format!("echo \"é {i}\"\\n\t\r\nçã");
            (
                "tool_call",
                json!({"tool_name": "Bash", "tool_input": {"command": command}}),
            )
        })
        .collect();
    chain(&crewmate.join("audit.jsonl"), &calls);
    dir
}

fn chain(path: &Path, entries: &[(&str, Value)]) {
    let mut lines: Vec<String> = vec![];
    for (kind, extra) in entries {
        let prev = lines.last().map_or("0".repeat(64), |l| hash_line(l));
        let mut v = json!({"ts": 1_700_000_000 + lines.len(), "kind": kind, "seq": lines.len() + 1, "prev_hash": prev});
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        lines.push(v.to_string());
    }
    std::fs::write(path, format!("{}\n", lines.join("\n"))).unwrap();
}

fn atlas() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_atlas"));
    c.env("NO_COLOR", "1").env_remove("ATLAS_LANG");
    c
}

/// One request to the server's tool, as `crew audit export` sends it over ssh. The server is in English, in New York.
fn tool(dir: &Path, request: Value) -> String {
    use std::io::Write;
    let mut child = atlas()
        .args(["hostd", "--audit-tool", "--dir"])
        .arg(dir)
        .env("LC_ALL", "en_US.UTF-8")
        .env("TZ", "America/New_York")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// `atlas crew audit verify --file`, on a reader's machine: Brazilian Portuguese, a time zone 19 hours from the server.
fn verify(file: &Path, key: &str, extra: &[&str]) -> std::process::Output {
    atlas()
        .args(["crew", "audit", "verify", "--file"])
        .arg(file)
        .args(["--key", key])
        .args(extra)
        .env("LC_ALL", "pt_BR.UTF-8")
        .env("LANG", "pt_BR.UTF-8")
        .env("TZ", "Pacific/Kiritimati")
        .output()
        .unwrap()
}

struct Export {
    dir: PathBuf,
    text: String,
    key: String,
}

fn export(name: &str) -> Export {
    let dir = hostd_dir(name);
    let text = tool(&dir, json!({"op": "export", "with_content": true}));
    let key = serde_json::from_str::<Value>(&tool(&dir, json!({"op": "key"}))).unwrap()["public"]
        .as_str()
        .unwrap()
        .to_string();
    Export { dir, text, key }
}

fn written(e: &Export, file: &str, text: &str) -> PathBuf {
    let p = e.dir.join(file);
    std::fs::write(&p, text.as_bytes()).unwrap();
    p
}

fn json_out(o: &std::process::Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "{e}: {}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    })
}

// Acceptance (issue #711): the export verifies elsewhere, with only the file and the server's public key.
#[test]
fn an_export_made_in_one_process_verifies_in_another_in_any_language_and_time_zone() {
    let e = export("lang-tz");
    let file = written(&e, "ok.atlas-audit", &e.text);

    let o = verify(&file, &e.key, &["--json"]);
    let v = json_out(&o);
    assert_eq!(o.status.code(), Some(0), "{v}");
    assert_eq!(v["exit"], 0);
    assert_eq!(v["server_signature"]["valid"], true, "{v}");
    assert_eq!(v["server_signature"]["trusted"], true, "{v}");
    let logs: Vec<_> = v["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["log"].as_str().unwrap())
        .collect();
    assert_eq!(logs, ["crew", "mobile", "crewmate:c1"], "{v}");
    assert!(
        v["logs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["header_matches"] == true),
        "{v}"
    );

    // The text a person reads, in Portuguese: the same verdict.
    let human = verify(&file, &e.key, &[]);
    assert_eq!(
        human.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&human.stderr)
    );

    // The control: a byte of a line is found by the other process too, so the exit 0 above is not a reader that
    // trusts everything.
    let edited = written(&e, "edited.atlas-audit", &e.text.replacen("é 3", "é 9", 1));
    assert_eq!(verify(&edited, &e.key, &["--json"]).status.code(), Some(1));
}

// A copy that went through Windows keeps every byte of every line but the line ends. JSON escapes a carriage return
// inside a line, so a raw `\r\n` is never part of a genuine export: it is read as the `\n` that was signed. Anything
// else that changes a byte still fails.
#[test]
fn an_export_copied_through_crlf_line_ends_still_verifies_and_a_real_edit_in_it_still_fails() {
    let e = export("crlf");
    assert!(
        !e.text.contains('\r'),
        "the producer writes bare line feeds"
    );
    let crlf = e.text.replace('\n', "\r\n");

    let ok = written(&e, "crlf.atlas-audit", &crlf);
    let o = verify(&ok, &e.key, &["--json"]);
    let v = json_out(&o);
    assert_eq!(o.status.code(), Some(0), "{v}");
    assert_eq!(v["server_signature"]["valid"], true, "{v}");
    assert!(
        v["logs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["header_matches"] == true),
        "{v}"
    );

    // CRLF does not hide a change: the chain still breaks on an edited line, the signature on an edited header.
    let line = written(&e, "crlf-line.atlas-audit", &crlf.replacen("é 3", "é 9", 1));
    assert_eq!(verify(&line, &e.key, &["--json"]).status.code(), Some(1));
    let edited_header = crlf.replacen("\"isolated\"", "\"isolated_\"", 1);
    assert_ne!(edited_header, crlf, "the header names `isolated`");
    let header = written(&e, "crlf-header.atlas-audit", &edited_header);
    assert_ne!(verify(&header, &e.key, &["--json"]).status.code(), Some(0));
}
