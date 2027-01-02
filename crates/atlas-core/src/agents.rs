//! The built-in coding agents: one list for the CLI, hostd, Atlas Desktop and Atlas Mobile.
//!
//! `data/agents.json` is the only place an agent is named: id, label, binary, the `atlas setup` name that
//! wires its hooks, launch flags, and what it can do (a one-shot run for commit messages, a session
//! directory the desktop lists, whether a headless crewmate can pause for approval). Rust embeds the file
//! here; the desktop frontend imports it (`apps/desktop/src/lib/agentRegistry.ts`) and Atlas Mobile reads a
//! Dart file generated from it (`bun scripts/gen-agents-dart.ts`, checked for staleness by
//! `bun test scripts`). Adding an agent is one entry in that file.
//!
//! The desktop's `agent::registry` builds its full `Agent` type from these definitions, adding
//! custom-agent support, `which` resolution and `tail_args`.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

/// A built-in agent definition (one entry of `data/agents.json`).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDef {
    pub id: String,
    pub label: String,
    pub bin: String,
    /// The name `atlas setup <name>` takes: it installs the hooks that report this agent's state.
    pub setup: String,
    /// Variables the agent sets in the shells of its own session: how a command knows an agent runs it.
    #[serde(default)]
    pub env_markers: Vec<String>,
    pub yolo_args: Vec<String>,
    /// Passed when the agent is NOT launched with `yolo_args`: its ask mode said explicitly, so a user's own
    /// settings cannot make it bypass permissions on its own (`claude --permission-mode default`).
    pub ask_args: Vec<String>,
    /// Resume argv; `{session}` is replaced by the session id (or file, for omp).
    pub resume: Vec<String>,
    /// The flag that carries the initial prompt into the TUI, e.g. `--prompt`.
    /// `None` means the prompt is positional (appended as a bare argument).
    pub prompt_flag: Option<String>,
    /// How the CLI answers one prompt (on stdin) and exits, with no tools and no saved session: what AI
    /// commit messages run. `None`: no such invocation is verified, so the agent is not offered there.
    pub one_shot: Option<Vec<String>>,
    /// Where its session files live under `$HOME`, for the desktop's session list. `None`: not readable.
    pub sessions_dir: Option<String>,
    /// The vendor's own install line (what `atlas crew login` prints and a crew server runs).
    pub install: String,
    /// The environment variable the CLI reads its API key from (a custom provider's key).
    pub key_env: String,
    /// Whether a headless crewmate of this agent can pause a tool call for the user's approval.
    pub can_ask: bool,
    /// hostd has a chat for it (`atlas-host/src/chat`): the app offers "chat or terminal".
    #[serde(default)]
    pub chat: bool,
    /// Whether a headless crewmate of this agent can end its run at a held tool call and continue the same session
    /// after the answer, possibly days later (`crew::runner::suspend`): every call reaches hostd's decision (it asks, or its
    /// `gate` does) and its CLI resumes a session non-interactively (`resume`). A crewmate of an agent that cannot suspend
    /// keeps the live wait.
    #[serde(default)]
    pub suspend: bool,
    /// Its hooks report as soon as it starts (omp, claude `SessionStart`), so one of it that reported nothing is still
    /// starting or waits for a sign-in. The others report from their first prompt.
    #[serde(default)]
    pub reports_at_start: bool,
    /// How a headless crewmate of this agent carries on a conversation another running task holds (`session: continue`,
    /// `crew::runner::session`): `flag`, in a copy the CLI makes when asked (claude `--fork-session`, opencode `--fork`); `own`,
    /// the CLI copies it by itself when the session is open in another process (omp, measured); `None`: it cannot, so the
    /// task starts a new conversation instead of writing the same one.
    #[serde(default)]
    pub fork: Option<String>,
    /// How a headless crewmate of this agent takes the task's standing rules as a system prompt of its own, apart from the
    /// conversation a compaction summary restates (#1065): `every`, at every invocation, a resumed one included (claude
    /// `--append-system-prompt`); `new_session`, only in a session it starts, which keeps that system prompt for good and
    /// ignores a new one on resume (omp, recorded in atlas-host's `crew/engine/testdata/omp_append_system_prompt.json`);
    /// `None`: the rules are in the prompt.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// Whether a headless crewmate of this agent records the cost of its turns in US dollars (`usd_per_day` of a crew
    /// budget counts only these). Every engine reports tokens; a terminal agent reports nothing.
    pub reports_usd: bool,
    /// Whether a headless crewmate of this agent runs the model its owner picks: hostd gives the crewmate's `engine.model` to the
    /// engine on every turn (codex `config.toml`, opencode `opencode.json`, claude and omp `--model`; omp's resumed session also
    /// through its RPC, `engine::omp`).
    #[serde(default)]
    pub takes_model: bool,
    /// How hostd decides the tool calls of a headless crewmate of this agent when the agent cannot ask itself
    /// (`can_ask` false): `pre_tool_use_hook` (a command hook the engine runs before each call) or `plugin`. `None`:
    /// hostd does not see its calls. A terminal agent is not gated by this; only a crewmate with an `engine` is.
    pub gate: Option<String>,
    /// Whether the agent has a tool that writes to the stdin of a process an earlier call started, which its gate
    /// never sees (codex `write_stdin`): hostd holds the start of a program that would execute what it reads.
    pub stdin_tool: bool,
    /// The package names the agent is published under, which `npx`, `bunx` and `pnpm dlx` fetch and run
    /// (`policy::nested`: starting an agent that way is starting the agent).
    #[serde(default)]
    pub packages: Vec<String>,
}

/// An agent a project chat speaks to over the Agent Client Protocol (`data/acp-agents.json`, or an entry of
/// `acpAgents` in the person's `~/.atlas/desktop/settings.json`). Its abilities are what it declares when asked.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct AcpAgent {
    pub id: String,
    pub label: String,
    /// Program name (looked up on the login-shell PATH) or absolute path.
    pub command: String,
    pub args: Vec<String>,
    /// The vendor's own install line; empty for the person's own entry.
    pub install: String,
    /// What the person runs to sign in.
    pub sign_in: String,
    /// Where the ACP command is documented; empty for the person's own entry.
    pub proof: String,
}

impl Default for AcpAgent {
    fn default() -> Self {
        let none = String::new;
        Self {
            id: none(),
            label: none(),
            command: none(),
            args: Vec::new(),
            install: none(),
            sign_in: none(),
            proof: none(),
        }
    }
}

static ACP: LazyLock<Vec<AcpAgent>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/acp-agents.json"))
        .expect("data/acp-agents.json is valid")
});

/// The agents Atlas knows how to start over ACP, in display order.
pub fn acp_all() -> &'static [AcpAgent] {
    &ACP
}

/// The person's own ACP agents: `acpAgents` of their desktop settings file under `home`. An entry counts with an id
/// of `a-z0-9-` (at most 32) that no other agent uses and with a command; anything else is dropped.
pub fn acp_of_person(home: &std::path::Path) -> Vec<AcpAgent> {
    let Ok(text) = std::fs::read_to_string(home.join(".atlas/desktop/settings.json")) else {
        return Vec::new();
    };
    let settings: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let mut out: Vec<AcpAgent> = Vec::new();
    for entry in settings["acpAgents"].as_array().into_iter().flatten() {
        let Ok(mut a) = serde_json::from_value::<AcpAgent>(entry.clone()) else {
            continue;
        };
        let slug = !a.id.is_empty()
            && a.id.len() <= 32
            && a.id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let taken =
            get(&a.id).is_some() || acp_all().iter().chain(&out).any(|other| other.id == a.id);
        if !slug || taken || a.command.trim().is_empty() {
            continue;
        }
        if a.label.trim().is_empty() {
            a.label = a.id.clone();
        }
        out.push(a);
    }
    out
}

static DEFS: LazyLock<Vec<AgentDef>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/agents.json")).expect("data/agents.json is valid")
});

/// Every built-in agent, in display order.
pub fn all() -> &'static [AgentDef] {
    &DEFS
}

/// Look up a built-in agent by id.
pub fn get(id: &str) -> Option<&'static AgentDef> {
    all().iter().find(|a| a.id == id)
}

/// The built-in whose binary is `bin` (a bare program name).
pub fn by_bin(bin: &str) -> Option<&'static AgentDef> {
    all().iter().find(|a| a.bin == bin)
}

/// What Atlas itself sets in a process an agent runs in: a crewmate's, a project chat's engine, and an agent the app
/// launched. A terminal pane's key is not one: every terminal has it, the person's too.
const ATLAS_MARKERS: [&str; 3] = ["ATLAS_CREWMATE_ID", "ATLAS_CHAT_ID", "ATLAS_AGENT"];

/// The environment variables that say an agent runs this process.
pub fn agent_markers() -> impl Iterator<Item = &'static str> {
    ATLAS_MARKERS.into_iter().chain(
        all()
            .iter()
            .flat_map(|a| a.env_markers.iter().map(String::as_str)),
    )
}

/// Whether an agent runs this process. `env`: the value of a variable, when it is set.
pub fn inside_agent(env: impl Fn(&str) -> Option<String>) -> bool {
    agent_markers().any(|k| env(k).is_some_and(|v| !v.is_empty()))
}

/// Takes the markers of whoever runs the tests out of this process, so the suite's clients, and every command it starts,
/// are the person's. An agent runs these suites as well as a person does: without this, hostd refuses its tests what it
/// refuses an agent. A test about an agent sets its marker itself.
///
/// # Safety
/// Only from a `ctor`: no other thread may run.
#[cfg(any(test, feature = "test-fixtures"))]
pub unsafe fn run_suite_as_a_person() {
    for marker in agent_markers() {
        // SAFETY: the caller is the only thread.
        unsafe { std::env::remove_var(marker) };
    }
}

/// Whether `home` is the `HOME` of an instance an agent started for its own tests (`atlas desktop --agent`):
/// `/tmp/atlas-agent-<name>/home`. Nothing of the person's lives there.
pub fn agent_instance_home(home: &std::path::Path) -> bool {
    home.ends_with("home")
        && home
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n.to_string_lossy().starts_with("atlas-agent-"))
}

impl AgentDef {
    /// Build argv for launching this agent: [bin, yolo_args?, prompt_args?]. `ask_args` are the crew launch's own
    /// (`atlas-host`'s `runner::launch_argv`); a phone's or the desktop's launch keeps the user's settings.
    /// Used by the crew runner (atlas-host). Desktop uses prompt_argv() directly.
    pub fn argv(&self, yolo: bool, prompt: Option<&str>) -> Vec<String> {
        let mut v = vec![self.bin.clone()];
        if yolo {
            v.extend(self.yolo_args.iter().cloned());
        }
        v.extend(prompt_argv(self.prompt_flag.as_deref(), prompt));
        v
    }
}

/// The prompt portion of argv: [flag, prompt] (flagged) or [prompt] (positional).
/// Empty/whitespace-only prompt produces no args.
pub fn prompt_argv(flag: Option<&str>, prompt: Option<&str>) -> Vec<String> {
    let Some(p) = prompt.filter(|p| !p.trim().is_empty()) else {
        return Vec::new();
    };
    let mut v = Vec::new();
    if let Some(f) = flag {
        v.push(f.to_string());
    }
    v.push(p.to_string());
    v
}

/// The one rule for the name of an agent: letters and digits of any script, and `_ - . /`. Anything else becomes `-`,
/// so a name holds no sentence and no line of its own where it is said (`atlas agent ls`, a session's introduction).
pub fn clean_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            // The combining marks of a decomposed letter are part of it.
            if c.is_alphanumeric() || "_-./".contains(c) || ('\u{300}'..='\u{36f}').contains(&c) {
                c
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> serde_json::Value {
        serde_json::from_str(include_str!("../data/agents.json")).unwrap()
    }

    // Contract: Atlas Desktop (`agentRegistry.ts`) and Atlas Mobile (`agent_registry_data.dart`) read the same
    // file; what Rust serializes from the parsed list must be that file, key for key, so a field the
    // struct drops or renames can never hide from them.
    #[test]
    fn the_parsed_list_serializes_back_to_the_file_the_other_languages_read() {
        assert_eq!(serde_json::to_value(all()).unwrap(), file());
    }

    // The invariants every consumer relies on: unique slug ids (settings keys, tab ids, wire values), a
    // bare binary name (the root helper allows exactly these names), and `{session}` in resume argv.
    #[test]
    fn every_entry_is_well_formed_and_ids_and_binaries_are_unique() {
        assert!(all().len() >= 4);
        for (i, a) in all().iter().enumerate() {
            assert!(
                !a.id.is_empty()
                    && a.id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                "{}: id is lowercase alphanumerics",
                a.id
            );
            assert!(!a.label.is_empty() && !a.setup.is_empty() && !a.install.is_empty());
            assert!(
                !a.bin.is_empty() && !a.bin.contains('/') && !a.bin.contains(char::is_whitespace),
                "{}: bin is a bare program name",
                a.id
            );
            assert!(
                a.resume.iter().any(|t| t.contains("{session}")),
                "{}: resume argv carries the session",
                a.id
            );
            assert!(
                a.key_env
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c == '_')
            );
            // A run can only end at a held call that reached hostd's decision (the agent asked, or its gate did), and continues
            // through its own `resume`.
            assert!(
                !a.suspend || a.can_ask || a.gate.is_some(),
                "{}: suspend needs a call that reaches hostd's decision",
                a.id
            );
            if let Some(one_shot) = &a.one_shot {
                assert_eq!(
                    one_shot[0], a.bin,
                    "{}: one_shot starts with the binary",
                    a.id
                );
            }
            for b in &all()[..i] {
                assert_ne!(a.id, b.id);
                assert_ne!(a.bin, b.bin);
                assert_ne!(a.setup, b.setup);
            }
        }
    }

    // OpenCode is a built-in everywhere (launch, hooks via `atlas setup opencode`, crew engine, sign-in,
    // install), so it is listed. What it lacks is verified, not forgotten: no one-shot invocation with tools
    // off (commit messages would hand it the diff with tools on) and no session reader.
    #[test]
    fn opencode_is_built_in_with_hooks_and_without_the_two_capabilities_it_has_not_got() {
        let o = get("opencode").expect("opencode is built in");
        assert_eq!((o.bin.as_str(), o.setup.as_str()), ("opencode", "opencode"));
        assert_eq!(o.prompt_flag.as_deref(), Some("--prompt"));
        assert!(o.one_shot.is_none() && o.sessions_dir.is_none() && !o.can_ask);
        assert_eq!(o.gate.as_deref(), Some("plugin"));
        let ids: Vec<_> = all().iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["omp", "claude", "codex", "opencode"]);
    }

    // An ACP agent is offered only with a proven command and a way to get it and sign in, and never under the id of
    // an agent with a chat of its own.
    #[test]
    fn every_acp_agent_says_how_to_get_it_and_takes_no_built_in_id() {
        for (i, a) in acp_all().iter().enumerate() {
            assert!(get(&a.id).is_none(), "{}: a built-in's id", a.id);
            assert!(acp_all()[..i].iter().all(|b| b.id != a.id), "{}", a.id);
            for (what, text) in [
                ("command", &a.command),
                ("install", &a.install),
                ("sign_in", &a.sign_in),
                ("proof", &a.proof),
            ] {
                assert!(!text.is_empty(), "{}: {what}", a.id);
            }
        }
    }

    #[test]
    fn the_persons_own_acp_entries_are_read_and_bad_ones_dropped() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".atlas/desktop");
        std::fs::create_dir_all(&dir).unwrap();
        let settings = serde_json::json!({"acpAgents": [
            {"id": "mine", "command": "/opt/mine", "args": ["serve"]},
            {"id": "claude", "command": "x"},
            {"id": "gemini", "command": "x"},
            {"id": "Bad Id", "command": "x"},
            {"id": "empty", "command": " "},
            "nonsense",
            {"id": "mine", "command": "twice"},
        ]});
        std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
        let found = acp_of_person(home.path());
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].id.as_str(), found[0].label.as_str()),
            ("mine", "mine")
        );
        assert_eq!(found[0].args, ["serve"]);
        assert!(acp_of_person(&home.path().join("nobody")).is_empty());
    }

    #[test]
    fn lookup_by_id_and_by_binary() {
        assert_eq!(get("claude").unwrap().setup, "claude-code");
        assert_eq!(by_bin("codex").unwrap().id, "codex");
        assert!(get("nope").is_none() && by_bin("nope").is_none());
    }

    #[test]
    fn argv_adds_yolo_flags_and_the_prompt_the_way_the_agent_takes_it() {
        assert_eq!(
            get("claude").unwrap().argv(true, Some("hi")),
            ["claude", "--dangerously-skip-permissions", "hi"]
        );
        assert_eq!(
            get("opencode").unwrap().argv(false, Some("hi")),
            ["opencode", "--prompt", "hi"]
        );
        assert_eq!(get("omp").unwrap().argv(false, Some("  ")), ["omp"]);
    }

    // #642: an agent that can ask names its ask mode explicitly (`ask_args`) when a crew launches it, so a
    // user's own settings (a `defaultMode` of bypass) cannot widen what a crewmate's terminal agent may do
    // unasked. `argv` itself is unchanged (a phone's launch and the desktop keep their own settings).
    #[test]
    fn the_ask_flags_name_an_ask_mode_for_an_agent_that_can_ask_and_never_a_bypass_one() {
        assert_eq!(
            get("claude").unwrap().ask_args,
            ["--permission-mode", "default"]
        );
        for a in all() {
            assert!(
                a.ask_args.iter().all(|y| !a.yolo_args.contains(y)),
                "{}: ask and yolo flags overlap",
                a.id
            );
            assert!(a.can_ask || a.ask_args.is_empty(), "{}", a.id);
        }
        assert_eq!(
            get("claude").unwrap().argv(false, Some("hi")),
            ["claude", "hi"]
        );
    }

    // R15 (#712, #1093): the four headless engines end their run at a held call and resume their session after the answer.
    // claude and omp end it themselves (`interrupt`, the RPC abort); codex and opencode are killed by hostd (their hook and
    // plugin can only deny, which the model works around). Each has the resume argv hostd passes the new turn.
    #[test]
    fn every_headless_engine_suspends_and_resumes_its_session() {
        for a in all() {
            assert!(a.suspend, "{}", a.id);
        }
        assert_eq!(get("codex").unwrap().resume, ["resume", "{session}"]);
        assert_eq!(get("opencode").unwrap().resume, ["--session", "{session}"]);
    }

    // R16: what hostd gates for an engine that cannot ask is data here, not a list in Rust. An agent that asks needs
    // no gate, and only codex has a tool that feeds a running process behind its gate.
    #[test]
    fn the_gate_is_named_for_exactly_the_engines_that_cannot_ask_and_the_stdin_tool_for_codex() {
        for a in all() {
            assert_eq!(a.gate.is_some(), !a.can_ask, "{}", a.id);
            assert_eq!(a.stdin_tool, a.id == "codex", "{}", a.id);
        }
        assert_eq!(
            get("codex").unwrap().gate.as_deref(),
            Some("pre_tool_use_hook")
        );
    }
}
