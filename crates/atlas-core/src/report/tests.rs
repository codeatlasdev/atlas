use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};

use super::*;

/// A server on loopback that answers each request with the next of `answers`, and hands over
/// `(request line, body)` of each.
pub(crate) fn server(answers: &[(u16, &str)]) -> (String, Receiver<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let answers: Vec<(u16, String)> = answers.iter().map(|(s, b)| (*s, b.to_string())).collect();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for (status, answer) in answers {
            let (stream, _) = listener.accept().unwrap();
            let mut read = BufReader::new(stream);
            let (mut head, mut line, mut length) = (String::new(), String::new(), 0);
            read.read_line(&mut head).unwrap();
            while read.read_line(&mut line).unwrap() > 2 {
                if let Some((k, v)) = line.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    length = v.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; length];
            read.read_exact(&mut body).unwrap();
            let _ = tx.send((head.trim().to_string(), String::from_utf8(body).unwrap()));
            let _ = write!(
                read.get_mut(),
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, rx)
}

fn part(id: &str, text: &str) -> Part {
    Part {
        id: id.into(),
        text: text.into(),
    }
}

fn draft() -> Draft {
    Draft {
        kind: "error".into(),
        note: "I clicked Start".into(),
        parts: vec![
            part("app_log", "started\ntoken=ghp_abcdefghij0123456789"),
            part(
                "error",
                "\u{1b}[31mboom\u{1b}[0m at /Users/ana/secret-project/x.ts",
            ),
        ],
        ..Default::default()
    }
}

#[test]
fn what_is_built_has_no_secrets_no_user_name_and_no_terminal_escapes() {
    let r = build(&draft()).unwrap();
    let all = serde_json::to_string(&r).unwrap();
    for leak in ["ghp_", "/Users/ana", "\\u001b"] {
        assert!(!all.contains(leak), "{leak} in {all}");
    }
    let ids: Vec<&str> = r.parts.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["error", "app_log"], "shown in a fixed order");
    // Removing a part removes it; the same error keeps its fingerprint.
    let mut less = draft();
    less.parts.retain(|p| p.id == "error");
    let smaller = build(&less).unwrap();
    assert_eq!(smaller.parts.len(), 1);
    assert_eq!(smaller.fingerprint, r.fingerprint);
    assert_eq!(
        build(&Draft::from(r.clone())).unwrap(),
        r,
        "building twice changes nothing"
    );
}

#[test]
fn a_report_without_anything_or_with_an_unknown_part_is_refused() {
    let empty = Draft {
        kind: "manual".into(),
        ..Default::default()
    };
    assert!(build(&empty).is_err());
    let mut d = draft();
    d.parts.push(part("environment_variables", "HOME=/x"));
    assert!(build(&d).is_err());
}

#[test]
fn a_long_log_keeps_its_end_and_a_long_error_its_start() {
    let long = format!("first{}last", "é".repeat(MAX_PART));
    let r = build(&Draft {
        kind: "error".into(),
        parts: vec![part("error", &long), part("stderr_log", &long)],
        ..Default::default()
    })
    .unwrap();
    assert!(r.parts.iter().all(|p| p.text.len() <= MAX_PART));
    assert!(r.parts[0].text.starts_with("first"));
    assert!(r.parts[1].text.ends_with("last"));
}

#[test]
fn a_build_with_the_switch_off_keeps_the_report_as_a_file() {
    let home = tempfile::tempdir().unwrap();
    let report = build(&draft()).unwrap();
    let out = Outbound::new(None, "curl-must-not-run");
    let got = send(home.path(), &out, &report, 1000).unwrap();
    let Outcome::NotSent { why, saved } = got else {
        panic!("{got:?}")
    };
    if !crate::outbound::SEND_ENABLED {
        assert_eq!(why, Refusal::Disabled);
    }
    let kept: Report = serde_json::from_slice(&std::fs::read(saved).unwrap()).unwrap();
    assert_eq!(kept, report);
}

#[test]
fn the_same_error_is_sent_once_and_can_be_deleted() {
    let home = tempfile::tempdir().unwrap();
    let (url, got) = server(&[(201, r#"{"ok":true,"number":7}"#), (200, r#"{"ok":true}"#)]);
    let out = Outbound::new(Some(url), "curl");
    let report = build(&draft()).unwrap();
    assert_eq!(
        send(home.path(), &out, &report, 1000).unwrap(),
        Outcome::Sent { number: 7 }
    );
    assert_eq!(
        send(home.path(), &out, &report, 2000).unwrap(),
        Outcome::Already { number: 7 }
    );
    assert_eq!(delete(home.path(), &out, 7, 3000).unwrap(), Ok(true));
    assert_eq!(delete(home.path(), &out, 7, 3000).unwrap(), Ok(false));

    let (line, body) = got.recv().unwrap();
    assert!(line.starts_with("POST /api/report "), "{line}");
    let sent: serde_json::Value = serde_json::from_str(&body).unwrap();
    let key = sent["key"].as_str().unwrap().to_string();
    assert!(is_hex(&key, 32));
    let shown = serde_json::to_string(&report).unwrap();
    assert_eq!(
        body,
        format!(r#"{},"key":"{key}"}}"#, shown.strip_suffix('}').unwrap()),
        "the bytes of the preview plus the key are the whole message"
    );
    let (line, body) = got.recv().unwrap();
    assert!(line.starts_with("DELETE /api/report "), "{line}");
    assert!(body.contains(&key));
}

#[test]
fn a_refused_report_stays_on_disk_and_the_retry_reuses_its_key() {
    let home = tempfile::tempdir().unwrap();
    let (url, got) = server(&[(429, "{}"), (201, r#"{"number":3}"#)]);
    let out = Outbound::new(Some(url), "curl");
    let report = build(&draft()).unwrap();
    let first = send(home.path(), &out, &report, 10).unwrap();
    let Outcome::NotSent { why, saved } = first else {
        panic!("{first:?}")
    };
    assert_eq!(why, Refusal::Refused(429));
    assert!(saved.exists());
    assert_eq!(
        send(home.path(), &out, &report, 20).unwrap(),
        Outcome::Sent { number: 3 }
    );
    assert!(!saved.exists(), "a sent report is not left to send again");
    let key = |b: String| serde_json::from_str::<serde_json::Value>(&b).unwrap()["key"].clone();
    assert_eq!(key(got.recv().unwrap().1), key(got.recv().unwrap().1));
}

#[test]
fn an_unreachable_server_says_offline() {
    let home = tempfile::tempdir().unwrap();
    // A port that was free a moment ago and has no listener.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let out = Outbound::new(Some(format!("http://127.0.0.1:{port}/api")), "curl");
    let got = send(home.path(), &out, &build(&draft()).unwrap(), 10).unwrap();
    assert!(
        matches!(
            got,
            Outcome::NotSent {
                why: Refusal::Offline,
                ..
            }
        ),
        "{got:?}"
    );
}

/// `site/functions` reads this file in its tests: the real producer's shape. `UPDATE_FIXTURES=1` writes it.
#[test]
fn the_report_fixture_is_what_the_client_sends() {
    let mut report = build(&draft()).unwrap();
    report.version = "1.5.0-alpha.32".into();
    report.os = "macos".into();
    report.arch = "aarch64".into();
    report.channel = "alpha".into();
    check_fixture(
        "report.json",
        &Wire {
            report: &report,
            key: "0123456789abcdef0123456789abcdef",
        },
    );
}

pub(crate) fn check_fixture(name: &str, value: &impl Serialize) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/report")
        .join(name);
    let text = format!("{}\n", serde_json::to_string_pretty(value).unwrap());
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        kept.replace("\r\n", "\n"),
        text,
        "run with UPDATE_FIXTURES=1"
    );
}
