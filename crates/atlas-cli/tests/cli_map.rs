//! The map of the command line (#1585): words released before keep working, a group alone answers, and an agent learns
//! it all in one call. Each row drives the real binary.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

fn atlas(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("ATLAS_LANG", "en")
        .env_remove("ATLAS_HEAVY_JOB")
        .output()
        .unwrap()
}

/// What a command says, so that two spellings can be told to be one command.
fn said(o: &Output) -> (Option<i32>, String, String) {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (o.status.code(), text(&o.stdout), text(&o.stderr))
}

/// One row of the alias table each: the old words parse as the new ones, so their help is the new command's.
#[test]
fn every_old_spelling_is_the_new_command() {
    let t = tempfile::tempdir().unwrap();
    for (old, new) in [
        (&["run", "--help"][..], &["work", "run", "--help"][..]),
        (&["wt", "--help"], &["work", "--help"]),
        (&["wt", "rm", "--help"], &["work", "done", "--help"]),
        (&["wt", "gc", "--help"], &["work", "clean", "--help"]),
        (
            &["wt", "create", "--help"],
            &["work", "new", "--open", "--help"],
        ),
        (
            &["heavy", "status", "--help"],
            &["machine", "queue", "status", "--help"],
        ),
        (
            &["cache", "gc", "--help"],
            &["machine", "cache", "gc", "--help"],
        ),
        (
            &["proxy", "start", "--help"],
            &["dev", "proxy", "start", "--help"],
        ),
        (&["url", "--help"], &["dev", "url", "--help"]),
        (&["share", "--help"], &["dev", "share", "--help"]),
        (&["down", "--help"], &["dev", "stop", "--help"]),
        (&["desktop", "--help"], &["app", "--help"]),
        (
            &["browser", "fill", "--help"],
            &["app", "browser", "fill", "--help"],
        ),
        (&["file", "open", "--help"], &["app", "open", "--help"]),
        (&["file", "diff", "--help"], &["app", "diff", "--help"]),
    ] {
        let (was, is) = (said(&atlas(t.path(), old)), said(&atlas(t.path(), new)));
        assert_eq!(was.0, Some(0), "{old:?}: {}", was.2);
        assert_eq!(was, is, "{old:?}");
    }
    // And they run: the old JSON documents keep their shape.
    for old in [
        &["heavy", "status", "--json"][..],
        &["cache", "status", "--json"],
    ] {
        let out = atlas(t.path(), old);
        assert_eq!(out.status.code(), Some(0), "{old:?}: {}", said(&out).2);
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(doc.is_object(), "{old:?}");
    }
}

#[test]
fn a_group_typed_alone_answers_and_is_never_an_error() {
    let t = tempfile::tempdir().unwrap();
    for group in [
        &["machine"][..],
        &["machine", "queue"],
        &["machine", "cache"],
        &["crew"],
    ] {
        let out = atlas(t.path(), group);
        assert_eq!(out.status.code(), Some(0), "{group:?}: {}", said(&out).2);
        assert!(!out.stdout.is_empty(), "{group:?}");
    }
}

#[test]
fn without_a_terminal_atlas_alone_is_the_help_with_no_colour() {
    let t = tempfile::tempdir().unwrap();
    let alone = said(&atlas(t.path(), &[]));
    assert_eq!(alone, said(&atlas(t.path(), &["--help"])));
    assert_eq!(alone.0, Some(0));
    assert!(
        alone.1.contains("atlas help --json") && !alone.1.contains('\x1b'),
        "{}",
        alone.1
    );
    let version = said(&atlas(t.path(), &["--version"])).1;
    assert_eq!(version, format!("atlas {}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn an_agent_learns_the_whole_cli_in_one_call_and_a_wrong_word_names_the_right_one() {
    let t = tempfile::tempdir().unwrap();
    let out = atlas(t.path(), &["help", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let tree: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(tree["groups"][0]["commands"][0], "work");
    for (typed, next) in [
        ("status", "atlas work status"),
        ("stauts", "atlas work status"),
    ] {
        let out = atlas(t.path(), &[typed, "--json"]);
        assert_eq!(out.status.code(), Some(2), "{typed}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            (
                doc["ok"].as_bool(),
                doc["code"].as_str(),
                doc["next"].as_str()
            ),
            (Some(false), Some("cli.unknown_command"), Some(next))
        );
    }
}
