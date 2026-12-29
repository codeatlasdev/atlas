//! `atlas term kill` refuses a terminal whose end would lose work (#1573).

use atlas_i18n::t;
use serde_json::{Value, json};

/// The refusal of `term kill` when ending `pty` would lose work (`pty_running`; no answer is no permission).
fn refusal(pty: &str, running: Option<&Value>) -> Option<Value> {
    let r = running.filter(|r| r["loses"].is_boolean());
    if r.is_some_and(|r| r["loses"] == false) {
        return None;
    }
    let known = r.is_some_and(|r| r["known"] == true);
    let mut args = r.cloned().unwrap_or_else(|| json!({}));
    args["pty"] = json!(pty);
    let code = if known {
        "term.would_lose"
    } else {
        "term.unknown_loss"
    };
    let message = "not closed: ending this terminal would lose work; --force ends it anyway";
    Some(json!({"code": code, "args": args, "message": message}))
}

/// Exit with [`refusal`] when there is one.
pub(super) fn refuse_loss(pty: &str, running: Option<&Value>, json_output: bool) {
    let Some(no) = refusal(pty, running) else {
        return;
    };
    if json_output {
        println!("{no}");
    } else {
        let a = &no["args"];
        let line = if no["code"] == "term.would_lose" {
            t!(
                "cmd_hostd_term_would_lose",
                name = a["name"].as_str().unwrap_or(pty),
                helpers = a["helpers"].as_u64().unwrap_or(0),
                commands = a["command_count"].as_u64().unwrap_or(0)
            )
        } else {
            t!("cmd_hostd_term_unknown_loss", pty = pty)
        };
        eprintln!("{line}");
        for command in a["commands"].as_array().into_iter().flatten() {
            eprintln!("  {}", command.as_str().unwrap_or_default());
        }
    }
    std::process::exit(3);
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn a_terminal_with_helpers_is_refused_with_a_code_and_one_that_loses_nothing_is_not() {
        let busy =
            json!({"loses": true, "known": true, "name": "omp", "helpers": 6, "command_count": 1});
        let no = refusal("abc", Some(&busy)).unwrap();
        assert_eq!(no["code"], "term.would_lose");
        assert_eq!(
            (no["args"]["pty"].as_str(), no["args"]["helpers"].as_u64()),
            (Some("abc"), Some(6))
        );
        assert!(refusal("abc", Some(&json!({"loses": false, "known": true}))).is_none());
        // A hostd that cannot say is not a hostd saying nothing runs.
        assert_eq!(refusal("abc", None).unwrap()["code"], "term.unknown_loss");
    }
}
