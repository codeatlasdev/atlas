//! A failure of `atlas chat`: its code, cause and the next command, and the exit code of its kind (`docs/cli.md`).

use atlas_core::progress::Coded;
use atlas_i18n::t;
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub(crate) struct Fail {
    pub code: String,
    args: Map<String, Value>,
    /// English, hostd's or ours: what `--json` carries and what a code without a sentence prints.
    message: String,
}

impl Fail {
    pub(crate) fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            args: Map::new(),
            message: message.into(),
        }
    }

    pub(crate) fn arg(mut self, key: &str, value: &str) -> Self {
        self.args.insert(key.into(), value.into());
        self
    }

    pub(crate) fn value(mut self, key: &str, value: Value) -> Self {
        self.args.insert(key.into(), value);
        self
    }

    pub(crate) fn next(self, command: &str) -> Self {
        self.arg("next", command)
    }

    fn get(&self, key: &str) -> &str {
        self.args
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub(crate) fn exit_code(&self) -> i32 {
        match self.code.as_str() {
            "chat.unknown_conversation"
            | "chat.unknown_engine"
            | "chat.unknown_turn"
            | "chat.engine_missing"
            | "chat.ask_gone"
            | "chat.not_queued"
            | "chat.helper_gone"
            | "chat.picture_gone" => 3,
            "chat.hostd_down" | "chat.hostd_old" => 4,
            "chat.forbidden" | "chat.agent_refused" => 5,
            "chat.folder_not_trusted" => 6,
            "chat.busy"
            | "chat.release_cancelled"
            | "chat.released"
            | "chat.session_in_terminal"
            | "chat.unsupported"
            | "chat.record_newer"
            | "chat.record_unreadable"
            | "chat.too_many"
            | "chat.no_rule"
            | "chat.upgrading" => 7,
            "chat.not_sent" | "chat.turn_failed" | "chat.aside_failed" => 8,
            "chat.turn_stopped" | "chat.message_removed" | "chat.aside_stopped" => 9,
            _ => 1,
        }
    }

    /// The command to run, with the chat's id where hostd left a placeholder.
    fn next_command(&self) -> Option<String> {
        let next = self.get("next");
        let conversation = self.get("conversation");
        match (next.is_empty(), conversation.is_empty()) {
            (true, _) => self.default_next(),
            (_, true) => Some(next.into()),
            _ => Some(next.replace("<conversation>", conversation)),
        }
    }

    /// The step for a code hostd sends without one.
    fn default_next(&self) -> Option<String> {
        match self.code.as_str() {
            // The same command again.
            "chat.upgrading" => Some(
                std::iter::once("atlas".to_string())
                    .chain(
                        std::env::args()
                            .skip(1)
                            .map(|a| atlas_core::heavy::sh_quote(&a)),
                    )
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            "chat.picture_gone" => {
                Some("atlas chat send <conversation> <text> --image <file>".into())
            }
            "hostd.request_too_large" => {
                Some("atlas chat send <conversation> <shorter text>".into())
            }
            _ => None,
        }
    }

    pub(crate) fn sentence(&self) -> String {
        match self.code.as_str() {
            "chat.unknown_conversation" => t!("cmd_chat_err_unknown_conversation"),
            "chat.unknown_engine" => t!("cmd_chat_err_unknown_engine", agent = self.get("agent")),
            "chat.unknown_turn" => t!("cmd_chat_err_unknown_turn"),
            "chat.engine_missing" => t!("cmd_chat_err_engine_missing", agent = self.get("agent")),
            "chat.bad_folder" => t!("cmd_chat_err_bad_folder"),
            "chat.bad_session" => t!("cmd_chat_err_bad_session"),
            "chat.session_in_terminal" => t!("cmd_chat_err_session_in_terminal"),
            "chat.released" => t!("cmd_chat_err_released"),
            "chat.busy" => t!("cmd_chat_err_busy"),
            "chat.release_cancelled" => t!("cmd_chat_err_release_cancelled"),
            "chat.unsupported" => t!("cmd_chat_err_unsupported", agent = self.get("agent")),
            "chat.ask_gone" => t!("cmd_chat_err_ask_gone"),
            "chat.not_queued" => t!("cmd_chat_err_not_queued"),
            "chat.helper_gone" => t!("cmd_chat_err_helper_gone"),
            "chat.empty_message" => t!("cmd_chat_err_empty_message"),
            "chat.store_failed" => t!("cmd_chat_err_store_failed", why = self.message.as_str()),
            "chat.forbidden" => t!("cmd_chat_err_forbidden"),
            "chat.record_newer" => t!("cmd_chat_err_record_newer"),
            "chat.record_unreadable" => t!("cmd_chat_err_record_unreadable"),
            "chat.too_many" => t!("cmd_chat_err_too_many"),
            "chat.folder_not_trusted" => {
                t!("cmd_chat_err_folder_not_trusted", folder = self.get("root"))
            }
            "chat.hostd_down" => t!("cmd_chat_err_hostd_down"),
            "chat.hostd_old" => t!("cmd_chat_err_hostd_old"),
            "chat.agent_refused" => t!("cmd_chat_err_agent_refused"),
            "chat.not_sent" => t!("cmd_chat_err_not_sent", id = self.get("client_id")),
            "chat.turn_failed" => t!("cmd_chat_err_turn_failed"),
            "chat.turn_stopped" => t!("cmd_chat_err_turn_stopped"),
            "chat.aside_failed" => t!("cmd_chat_err_aside_failed", why = self.message.as_str()),
            "chat.aside_stopped" => t!("cmd_chat_aside_stopped"),
            "chat.message_removed" => t!("cmd_chat_err_message_removed"),
            "chat.no_rule" => t!("cmd_chat_err_no_rule"),
            "chat.picture_gone" => t!("cmd_chat_err_picture_gone"),
            "chat.upgrading" => t!("cmd_chat_err_upgrading"),
            "hostd.request_too_large" => t!("cmd_chat_err_request_too_large"),
            "chat.bad_picture" => t!(
                "cmd_chat_err_bad_picture",
                path = self.get("path"),
                why = self.message.as_str()
            ),
            "chat.bad_choice" => t!("cmd_chat_err_bad_choice"),
            "chat.bad_answer" => t!("cmd_chat_err_bad_answer"),
            "chat.bad_upload" => t!("cmd_chat_err_bad_upload", why = self.message.as_str()),
            "chat.bad_place" => t!("cmd_chat_err_bad_place"),
            _ => self.message.clone(),
        }
    }

    /// `--json`: `{"error": {"code", "message", "args", "next"}}` on stdout; else the sentence and the command on stderr.
    pub(crate) fn exit(&self, json: bool) -> ! {
        if json {
            super::out(
                &json!({"error": {"code": self.code, "message": self.message,
                                  "args": self.args, "next": self.next_command()}})
                .to_string(),
            );
        } else {
            // A person gets the sentence and the command; a pipe keeps the code an agent branches on.
            let drawn = atlas_i18n::chrome::drawn();
            let error = atlas_i18n::chrome::error();
            match drawn {
                Some(_) => eprintln!("{error} {}", self.sentence()),
                None => eprintln!("{error} {} [{}]", self.sentence(), self.code),
            }
            if let Some(runs) = self.args.get("runs") {
                runs_lines(runs, |l| eprintln!("{l}"));
            }
            if let Some(next) = self.next_command() {
                match drawn {
                    Some(out) => eprintln!("{}", out.next(&next, "")),
                    None => eprintln!("{}", t!("cmd_chat_next", command = next)),
                }
            }
        }
        std::process::exit(self.exit_code());
    }
}

/// What a folder would run, one line each.
pub(crate) fn runs_lines(runs: &Value, print: impl Fn(&str)) {
    for run in runs.as_array().into_iter().flatten() {
        let of = |k: &str| run[k].as_str().unwrap_or_default();
        let new = if run["new"] == true {
            format!("  ({})", t!("cmd_chat_new"))
        } else {
            String::new()
        };
        print(&format!(
            "  {} {}: {}  [{}]{new}",
            of("kind"),
            of("name"),
            of("command"),
            of("file")
        ));
    }
}

impl From<anyhow::Error> for Fail {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast_ref::<Coded>() {
            Some(c) => Self {
                // The client's own "the connection is gone" codes mean the same to a script: no hostd.
                code: if c.code == "hostd.closed" || c.code == "hostd.disconnected" {
                    "chat.hostd_down".into()
                } else {
                    c.code.into()
                },
                args: c.args.clone(),
                message: c.message.clone(),
            },
            None => Self::new("chat.failed", &e.to_string()),
        }
    }
}
