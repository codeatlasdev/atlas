use serde_json::{Value, json};

use super::Engine;

/// What one engine prints, as its recorded frames shape it.
impl Engine {
    /// Greeted and given the message: it takes it.
    pub(super) fn hello(self) -> Vec<String> {
        let lines: &[&str] = match self {
            Engine::Claude => &[
                r#">{"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}"#,
                r#">{"type":"user","uuid":"00000000-0000-4000-8000-000000000001"}"#,
                r#"{"type":"command_lifecycle","command_uuid":"00000000-0000-4000-8000-000000000001","state":"started"}"#,
                r#"{"type":"stream_event","event":{"type":"message_start"}}"#,
            ],
            Engine::Omp => &[
                r#"{"type":"ready","protocolVersion":1,"supportedProtocolVersions":[1,2]}"#,
                r#">{"id":"neg","type":"negotiate_protocol","protocolVersion":2}"#,
                r#">{"id":"p1","type":"prompt","message":"go"}"#,
                r#"{"id":"p1","type":"response","command":"prompt","success":true}"#,
                r#"{"type":"agent_start"}"#,
            ],
            Engine::Codex => &[
                r#">{"id":1,"method":"initialize"}"#,
                r#"{"id":1,"result":{}}"#,
                r#">{"method":"initialized"}"#,
                r#">{"id":2,"method":"thread/start"}"#,
                r#"{"id":2,"result":{"thread":{"id":"0199-thread"},"model":"gpt-5.5-codex"}}"#,
                r#">{"id":3,"method":"skills/list"}"#,
                r#">{"id":4,"method":"model/list"}"#,
                r#">{"id":5,"method":"turn/start"}"#,
                r#"{"id":5,"result":{"turn":{"id":"turn-1"}}}"#,
            ],
            Engine::Opencode => &[r#"{"type":"step_start","sessionID":"ses_fake","part":{}}"#],
        };
        lines.iter().map(|l| l.to_string()).collect()
    }

    pub(super) fn piece(self, i: usize, word: &str) -> String {
        match self {
            Engine::Claude => format!(
                r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{word}"}}}}}}"#
            ),
            Engine::Omp => format!(
                r#"{{"type":"message_update","messageId":"msg-1","assistantMessageEvent":{{"type":"text_delta","delta":"{word}","contentIndex":0}}}}"#
            ),
            Engine::Codex => format!(
                r#"{{"method":"item/agentMessage/delta","params":{{"itemId":"msg-1","delta":"{word}"}}}}"#
            ),
            // Each text of its run is a message of its own.
            Engine::Opencode => format!(
                r#"{{"type":"text","sessionID":"ses_fake","part":{{"id":"prt_{i}","type":"text","text":"{word}"}}}}"#
            ),
        }
    }

    /// The message is whole and the turn is over.
    pub(super) fn end(self, text: &str) -> Vec<String> {
        match self {
            Engine::Claude => vec![
                r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"}}}"#.into(),
                r#"{"type":"stream_event","event":{"type":"message_stop"}}"#.into(),
                r#"{"type":"result","subtype":"success","is_error":false,"result":"done"}"#.into(),
            ],
            Engine::Omp => vec![
                format!(
                    r#"{{"type":"message_end","messageId":"msg-1","message":{{"role":"assistant","content":[{{"type":"text","text":"{text}"}}],"stopReason":"stop"}}}}"#
                ),
                r#"{"type":"prompt_result","id":"p1","agentInvoked":true,"status":"completed","sessionSettled":true}"#.into(),
            ],
            Engine::Codex => vec![
                format!(
                    r#"{{"method":"item/completed","params":{{"item":{{"type":"agentMessage","id":"msg-1","text":"{text}","phase":"final_answer"}}}}}}"#
                ),
                r#"{"method":"turn/completed","params":{"turn":{"id":"turn-1","status":"completed"}}}"#.into(),
            ],
            // Its process ends with its input, which is closed from the start.
            Engine::Opencode => vec![],
        }
    }

    /// A command, held at the gate `go` while it runs, with a helper working where the engine says of one.
    pub(super) fn command(self) -> Vec<String> {
        let lines: &[&str] = match self {
            Engine::Claude => &[
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Task","input":{"description":"look","subagent_type":"explore"}},{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"make"}}]}}"#,
                "!wait go",
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b1","content":"made"},{"type":"tool_result","tool_use_id":"t1","content":"seen"}]}}"#,
            ],
            Engine::Omp => &[
                r#"{"type":"tool_execution_start","toolCallId":"b1","toolName":"bash","args":{"command":"make"}}"#,
                r#"{"type":"subagent_lifecycle","payload":{"id":"Helper","status":"started","agent":"task"}}"#,
                "!wait go",
                r#"{"type":"subagent_lifecycle","payload":{"id":"Helper","status":"completed","agent":"task"}}"#,
                r#"{"type":"tool_execution_end","toolCallId":"b1","toolName":"bash","result":{"content":[{"type":"text","text":"made"}]},"isError":false}"#,
            ],
            Engine::Codex => &[
                r#"{"method":"item/started","params":{"item":{"type":"commandExecution","id":"b1","command":"make"}}}"#,
                "!wait go",
                r#"{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"b1","command":"make","status":"completed","exitCode":0,"aggregatedOutput":"made"}}}"#,
            ],
            // It reports a call once it is over.
            Engine::Opencode => &[
                "!wait go",
                r#"{"type":"tool_use","sessionID":"ses_fake","part":{"type":"tool","id":"b1","tool":"shell","state":{"status":"completed","input":{"command":"make"},"output":"made"}}}"#,
            ],
        };
        lines.iter().map(|l| l.to_string()).collect()
    }

    /// The card it waits on, the answer it expects, and what a person says to it.
    pub(super) fn card(self, question: bool) -> (Vec<String>, Value) {
        let (lines, answer): (&[&str], Value) = match (self, question) {
            (Engine::Claude, false) => (
                &[
                    r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"make"},"tool_use_id":"b1"}}"#,
                    r#">{"type":"control_response"}"#,
                ],
                json!({"allow": true}),
            ),
            (Engine::Claude, true) => (
                &[
                    r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which?","options":[{"label":"a"}]}]},"tool_use_id":"q1"}}"#,
                    r#">{"type":"control_response"}"#,
                ],
                json!({"answers": {"Which?": "a"}}),
            ),
            (Engine::Omp, false) => (
                &[
                    r#"{"type":"extension_ui_request","id":"r1","method":"select","title":"Allow tool: bash","options":["Approve","Deny"],"approval":true}"#,
                    r#">{"type":"extension_ui_response","id":"r1"}"#,
                ],
                json!({"allow": true}),
            ),
            (Engine::Omp, true) => (
                &[
                    r#"{"type":"extension_ui_request","id":"r1","method":"select","title":"Which?","options":["a","b"]}"#,
                    r#">{"type":"extension_ui_response","id":"r1"}"#,
                ],
                json!({"answers": {"value": "a"}}),
            ),
            (Engine::Codex, false) => (
                &[
                    r#"{"id":100,"method":"item/commandExecution/requestApproval","params":{"itemId":"b1","command":"make","cwd":"/w"}}"#,
                    r#">{"id":100}"#,
                ],
                json!({"allow": true}),
            ),
            (Engine::Codex, true) => (
                &[
                    r#"{"id":100,"method":"item/tool/requestUserInput","params":{"questions":[{"id":"q1","question":"Which?","options":[{"label":"a"}]}]}}"#,
                    r#">{"id":100}"#,
                ],
                json!({"answers": {"q1": "a"}}),
            ),
            // `opencode run` asks nothing.
            (Engine::Opencode, _) => (&[], Value::Null),
        };
        (lines.iter().map(|l| l.to_string()).collect(), answer)
    }
}
