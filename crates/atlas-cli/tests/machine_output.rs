//! Machine output is never translated: the same bytes under `ATLAS_LANG=en` and `ATLAS_LANG=pt-BR`.
//!
//! Scripts, agents and the desktop parse `--json`, the MCP server and the JSON Schema; a catalog
//! must never reach them. This drives the real binary over every machine surface listed in
//! [`MACHINE`] in both languages and compares stdout, stderr and the exit code byte for byte.
//! A new `--json` command, or any command whose output a program reads, gets a row here in the
//! same PR. The last test proves the harness has teeth: a human command DOES differ.

#![cfg(unix)]

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use atlas_core::scaling::HANG;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

/// One machine surface: the arguments and what goes to stdin.
struct Row {
    name: &'static str,
    args: &'static [&'static str],
    stdin: &'static str,
    /// Top-level JSON keys that are live measurements (machine load, free memory) and differ between
    /// two runs of the same command in any language: compared by presence, not by value.
    live: &'static [&'static str],
    /// stdout is JSON-RPC, one message per line: a server may answer in any order, so lines are
    /// compared sorted by `id` (each line still byte for byte).
    json_rpc: bool,
}

const MCP_SESSION: &str = concat!(
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"atlas_config","arguments":{}}}"#,
    "\n",
);

const MACHINE: &[Row] = &[
    Row {
        name: "config schema",
        args: &["config", "schema"],
        stdin: "",
        live: &[],
        json_rpc: false,
    },
    Row {
        name: "heavy status --json",
        args: &["heavy", "status", "--json"],
        stdin: "",
        live: &["load", "mem_available_pct"],
        json_rpc: false,
    },
    Row {
        name: "mcp: initialize, tools/list, atlas_config",
        args: &["mcp", "--dir", "."],
        stdin: MCP_SESSION,
        live: &[],
        json_rpc: true,
    },
    // Outside a repository: the refusal document.
    Row {
        name: "status --json",
        args: &["status", "--json"],
        stdin: "",
        live: &[],
        json_rpc: false,
    },
    // `atlas install` runs the installed binary and reads the first line (`atlas <version>`).
    Row {
        name: "version",
        args: &["version"],
        stdin: "",
        live: &[],
        json_rpc: false,
    },
];

/// Run `atlas` with `lang` as the display language in a throwaway HOME and project.
fn run(home: &Path, args: &[&str], stdin: &str, lang: &str) -> Output {
    let mut cmd = Command::new(BIN);
    cmd.args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("ATLAS_LANG", lang)
        .env("ATLAS_HEAVY_DIR", home.join("heavy"))
        .env_remove("LANGUAGE")
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn atlas");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    // stdin is closed by the drop above: a stdio server ends on EOF.
    finish(child, args, HANG)
}

/// Wait for `child`, reading both pipes while it runs so a long answer never blocks it. One still running after `limit` is
/// a failure that says what it had printed and what it was doing (#1299), and is killed.
fn finish(mut child: Child, args: &[&str], limit: Duration) -> Output {
    fn drain(mut pipe: impl Read + Send + 'static) -> (Arc<Mutex<Vec<u8>>>, JoinHandle<()>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let into = got.clone();
        let reader = std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                into.lock().unwrap().extend_from_slice(&chunk[..n]);
            }
        });
        (got, reader)
    }
    let (stdout, out_reader) = drain(child.stdout.take().unwrap());
    let (stderr, err_reader) = drain(child.stderr.take().unwrap());
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            // Its state (`R` busy, `S` waiting) and, where `ps` knows it, what it waits on.
            let state = Command::new("ps")
                .args(["-o", "stat=,wchan=,time=", "-p", &child.id().to_string()])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_else(|e| format!("unknown ({e})"));
            let _ = child.kill();
            let _ = child.wait();
            // Its pipes end with it, unless a process below it holds them: then what was read so far is what there is.
            let end = Instant::now() + HANG;
            while !(out_reader.is_finished() && err_reader.is_finished()) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            let text =
                |b: &Mutex<Vec<u8>>| String::from_utf8_lossy(&b.lock().unwrap()).into_owned();
            panic!(
                "atlas {args:?} did not exit within {limit:?}\nstate (stat wchan time): {state}\nstdout: {}\nstderr: {}",
                text(&stdout),
                text(&stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    out_reader.join().unwrap();
    err_reader.join().unwrap();
    let take = |b: Arc<Mutex<Vec<u8>>>| std::mem::take(&mut *b.lock().unwrap());
    Output {
        status,
        stdout: take(stdout),
        stderr: take(stderr),
    }
}

// The harness itself: a command that never exits fails with what it had printed, not with "did not exit" alone.
#[test]
fn a_command_that_does_not_exit_reports_what_it_printed() {
    let tmp = tempfile::tempdir().unwrap();
    let printed = tmp.path().join("printed");
    let child = Command::new("sh")
        .args([
            "-c",
            "echo half an answer; echo why >&2; : > \"$0\"; exec sleep 600",
        ])
        .arg(&printed)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + HANG;
    while !printed.exists() {
        assert!(Instant::now() < end, "the fixture printed nothing");
        std::thread::sleep(Duration::from_millis(20));
    }
    let failed = std::panic::catch_unwind(|| finish(child, &["stuck"], Duration::ZERO))
        .expect_err("it never exits");
    let said = failed.downcast_ref::<String>().unwrap();
    for part in ["did not exit", "stdout: half an answer", "stderr: why"] {
        assert!(said.contains(part), "{part:?} is not in {said}");
    }
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("atlas.yaml"),
        "name: i18n-fixture\nservices:\n  web:\n    command: echo hi\n",
    )
    .unwrap();
    dir
}

/// stdout as text, with the live measurements of `live` (top-level JSON keys) blanked: they are not
/// text of a language, and they change between two runs a second apart. JSON-RPC output is put in
/// `id` order, since arrival order is the server's scheduling, not a language.
fn stable(stdout: &[u8], live: &[&str], json_rpc: bool) -> String {
    if json_rpc {
        let text = String::from_utf8_lossy(stdout);
        let mut lines: Vec<(String, &str)> = text
            .lines()
            .map(|l| {
                let id = serde_json::from_str::<serde_json::Value>(l)
                    .ok()
                    .and_then(|v| v.get("id").map(|id| id.to_string()))
                    .unwrap_or_default();
                (id, l)
            })
            .collect();
        lines.sort();
        return lines.into_iter().map(|(_, l)| format!("{l}\n")).collect();
    }
    if live.is_empty() {
        return String::from_utf8_lossy(stdout).into_owned();
    }
    let mut v: serde_json::Value = serde_json::from_slice(stdout).expect("a live row prints JSON");
    for key in live {
        let object = v.as_object_mut().expect("a live row prints a JSON object");
        assert!(
            object.contains_key(*key),
            "`{key}` is missing from the output"
        );
        object.insert((*key).to_owned(), serde_json::Value::Null);
    }
    v.to_string()
}

// Regression: CI on #530 failed because `atlas mcp` answered request 3 before request 2 in one of the two runs. JSON-RPC
// lets a server answer in any order; the comparison is per response, byte for byte, never by arrival order.
#[test]
fn json_rpc_responses_are_compared_by_id_not_by_arrival_order() {
    let a = b"{\"id\":1,\"r\":\"x\"}\n{\"id\":2,\"r\":\"tools\"}\n{\"id\":3,\"r\":\"config\"}\n";
    let swapped =
        b"{\"id\":1,\"r\":\"x\"}\n{\"id\":3,\"r\":\"config\"}\n{\"id\":2,\"r\":\"tools\"}\n";
    let translated = b"{\"id\":1,\"r\":\"x\"}\n{\"id\":3,\"r\":\"configura\xc3\xa7\xc3\xa3o\"}\n{\"id\":2,\"r\":\"tools\"}\n";
    assert_eq!(stable(a, &[], true), stable(swapped, &[], true));
    assert_ne!(stable(a, &[], true), stable(translated, &[], true));
}

#[test]
fn machine_output_is_byte_identical_in_every_language() {
    let dir = project();
    for row in MACHINE {
        let en = run(dir.path(), row.args, row.stdin, "en");
        let pt = run(dir.path(), row.args, row.stdin, "pt-BR");
        assert!(!en.stdout.is_empty(), "{}: no output to compare", row.name);
        assert_eq!(
            en.status.code(),
            pt.status.code(),
            "{}: exit code",
            row.name
        );
        assert_eq!(
            stable(&en.stdout, row.live, row.json_rpc),
            stable(&pt.stdout, row.live, row.json_rpc),
            "{}: stdout differs between en and pt-BR",
            row.name
        );
        assert_eq!(
            String::from_utf8_lossy(&en.stderr),
            String::from_utf8_lossy(&pt.stderr),
            "{}: stderr differs between en and pt-BR",
            row.name
        );
    }
}

// `config lang --json` reports the language, so its `language` value is the one field that
// follows ATLAS_LANG. Everything else, the keys and the identifiers, is the same in every language.
#[test]
fn config_lang_json_has_stable_keys_and_untranslated_identifiers() {
    let dir = project();
    let json = |lang: &str| -> serde_json::Value {
        let out = run(dir.path(), &["config", "lang", "--json"], "", lang);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let (en, pt) = (json("en"), json("pt-BR"));
    assert_eq!(en["language"], "en");
    assert_eq!(pt["language"], "pt-BR");
    for v in [&en, &pt] {
        assert_eq!(
            v["source"], "env",
            "an identifier, never a translated sentence"
        );
        assert!(v["preference"].is_null());
        // A release build lists exactly en and pt-BR; a debug build adds the pseudo-locale `en-XA` (a layout tool).
        assert_eq!(
            v["supported"],
            if cfg!(debug_assertions) {
                serde_json::json!(["en", "pt-BR", "en-XA"])
            } else {
                serde_json::json!(["en", "pt-BR"])
            }
        );
    }
    let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&en), keys(&pt));
}

// The harness must be able to fail: a command meant for humans IS translated.
#[test]
fn the_harness_sees_a_translated_human_command() {
    let dir = project();
    let en = run(dir.path(), &["config", "lang"], "", "en");
    let pt = run(dir.path(), &["config", "lang"], "", "pt-BR");
    let (en, pt) = (
        String::from_utf8_lossy(&en.stdout),
        String::from_utf8_lossy(&pt.stdout),
    );
    assert!(en.contains("Display language: en"), "{en}");
    assert!(pt.contains("Idioma de exibição: pt-BR"), "{pt}");
}

// The prefixes around a human error are translated; what follows them is the command's own text, and an error with
// `--json` or a stable machine code is not touched (the rows above). A usage error (clap) and a runtime error
// (`anyhow` in main) both go through `chrome`.
#[test]
fn the_error_prefixes_of_a_human_command_follow_the_language() {
    let dir = project();
    let first_line = |args: &[&str], lang: &str| -> String {
        let out = run(dir.path(), args, "", lang);
        assert!(!out.status.success(), "{args:?} must fail");
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    // clap: unknown flag, with a tip underneath.
    assert!(first_line(&["config", "check", "--dirr"], "en").starts_with("error: "));
    assert!(first_line(&["config", "check", "--dirr"], "pt-BR").starts_with("erro: "));
    let tip = |lang: &str| {
        String::from_utf8_lossy(&run(dir.path(), &["config", "check", "--dirr"], "", lang).stderr)
            .into_owned()
    };
    assert!(
        tip("en").contains("tip: a similar argument"),
        "{}",
        tip("en")
    );
    assert!(
        tip("pt-BR").contains("dica: a similar argument"),
        "{}",
        tip("pt-BR")
    );
    // anyhow in main: a failing command prints the red prefix and its message.
    let bad = ["deploy", "nosuch"];
    let (en, pt) = (first_line(&bad, "en"), first_line(&bad, "pt-BR"));
    assert!(en.contains("error:"), "{en}");
    assert!(pt.contains("erro:"), "{pt}");
    // The text after the prefix is the command's own message, in the same language (the catalog's value, never typed
    // here): `deploy` in a folder with no atlas.yaml deploy section fails with `cmd_deploy_ctx_no_deploy_section`.
    let message =
        |lang: &str| atlas_i18n::translate(lang, "cmd_deploy_ctx_no_deploy_section", None);
    assert_ne!(message("en"), message("pt-BR"));
    assert!(en.ends_with(&message("en")), "{en}");
    assert!(pt.ends_with(&message("pt-BR")), "{pt}");
}

#[test]
fn config_lang_saves_and_unsets_the_preference_file() {
    let dir = project();
    let lang_file = dir.path().join(".atlas").join("language");
    let ok = |args: &[&str], lang: &str| {
        let out = run(dir.path(), args, "", lang);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // The environment variable wins over the file, and the command says so.
    let set = run(dir.path(), &["config", "lang", "pt_br"], "", "en");
    assert!(set.status.success());
    assert_eq!(std::fs::read_to_string(&lang_file).unwrap(), "pt-BR\n");
    assert!(String::from_utf8_lossy(&set.stderr).contains("ATLAS_LANG=en"));
    let shown = ok(&["config", "lang"], "en");
    assert!(shown.contains("Saved preference: pt-BR"), "{shown}");
    // Without ATLAS_LANG the saved preference is the language: the same command in pt-BR.
    let mut cmd = Command::new(BIN);
    let out = cmd
        .args(["config", "lang", "--json"])
        .env("HOME", dir.path())
        .env_remove("ATLAS_LANG")
        .env_remove("LANGUAGE")
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANG")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (v["language"].as_str(), v["source"].as_str()),
        (Some("pt-BR"), Some("file"))
    );
    // Unset removes the file.
    ok(&["config", "lang", "--unset"], "en");
    assert!(!lang_file.exists());
    // An unsupported tag fails and leaves nothing behind.
    let bad = run(dir.path(), &["config", "lang", "klingon"], "", "en");
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("Unsupported language"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
    assert!(!lang_file.exists());
}
