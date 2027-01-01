//! One engine, one adapter: what it can do, declared, and how it is started. A new engine is one file with an
//! [`Adapter`] and its [`Driver`], a line in [`ALL`], recorded frames and the conformance test. A client asks
//! [`Capabilities`], never the engine's name.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use serde::Serialize;
use serde_json::Value;

use super::driver::{Driver, ModelInfo, Options};
use super::trust::Source;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Capabilities {
    /// A message can be added to the running turn.
    pub steer: bool,
    /// The engine's permission requests come as cards.
    pub approvals: bool,
    /// The engine's questions come as cards.
    pub questions: bool,
    pub images: bool,
    /// Another model or effort applies to the next message of the same session.
    pub models: bool,
    pub effort: bool,
    /// Permission modes can be switched.
    pub modes: bool,
    /// A terminal can carry on the same session, and what it did can be read back.
    pub terminal: bool,
    /// A question is answered beside the turn, from the conversation and without entering it.
    pub aside: bool,
    /// How the person's words reach one of its helpers.
    pub helpers: HelperWay,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HelperWay {
    /// `chat_tell` hands them to a helper that runs.
    Direct,
    /// Only through the main agent, as a message of the conversation.
    #[default]
    Relay,
}

pub(crate) trait Adapter: Send + Sync {
    /// The id of the agent in `agents.json`.
    fn agent(&self) -> &str;

    /// The engine starts in an empty folder of hostd's and is told the project's with `--cwd`.
    fn starts_outside(&self) -> bool {
        false
    }
    fn capabilities(&self) -> Capabilities;
    /// The program to start, for an engine that is not one of `agents.json`.
    fn command(&self) -> Option<&str> {
        None
    }
    /// A keeper may hold the engine, so that it outlives hostd: its journal rebuilds everything.
    fn survives(&self) -> bool {
        true
    }
    /// The session id is hostd's to choose (else the engine names it in its first frames).
    fn mints_session(&self) -> bool {
        false
    }
    /// The arguments of the process that stays for the chat. `None`: one process per turn ([`Driver::turn_args`]).
    fn args(&self, session: &str, resume: bool) -> Option<Vec<String>>;
    fn driver(&self, cwd: PathBuf, resume: Option<String>) -> Box<dyn Driver>;
    /// The arguments of a process that only says which models the engine has: no turn, no saved session, no hook.
    fn probe_args(&self) -> Vec<String>;
    /// The driver of that process: it also asks what a new chat in `folder` would run, by the engine's own settings.
    fn prober(&self, folder: PathBuf) -> Box<dyn Driver> {
        self.driver(folder, None)
    }
    /// The arguments that print settings of the engine its prober cannot ask for ([`Adapter::read_settings`]).
    fn settings_args(&self) -> Option<Vec<String>> {
        None
    }
    fn read_settings(&self, _printed: &Value, _own: &mut Options) {}
    /// The arguments that hold the engine to `mode`, for one that only takes it at its start.
    fn mode_args(&self, _mode: Option<&str>) -> Vec<String> {
        Vec::new()
    }
    /// The models, for a probe that prints a list instead of speaking its protocol.
    fn listed_models(&self, _stdout: &str) -> Option<Vec<ModelInfo>> {
        None
    }
    /// What this engine loads from the folder it runs in: hostd starts it only once the person trusts that.
    fn loads(&self) -> &'static [Source] {
        &[]
    }
    /// The `mcpServers` file under the person's home, for an engine that does not say its servers itself.
    fn servers_file(&self) -> Option<&'static str> {
        None
    }
    /// The engine's own record says the person trusted one of `folders`. Read only.
    fn trusts(&self, _home: &Path, _folders: &[PathBuf]) -> bool {
        false
    }
}

/// An adapter as a chat holds it: an ACP agent's is made from the person's settings.
pub(crate) type AdapterRef = Arc<dyn Adapter>;

/// Every engine with a chat of its own.
pub(crate) static ALL: LazyLock<Vec<AdapterRef>> = LazyLock::new(|| {
    vec![
        Arc::new(super::claude::ClaudeAdapter),
        Arc::new(super::omp::OmpAdapter),
        Arc::new(super::codex::CodexAdapter),
        Arc::new(super::opencode::OpencodeAdapter),
    ]
});

/// The engine called `agent`: one with a chat of its own, else one that speaks ACP, built in or the person's.
pub(crate) fn of(home: &Path, agent: &str) -> Option<AdapterRef> {
    if let Some(own) = ALL.iter().find(|a| a.agent() == agent) {
        return Some(own.clone());
    }
    let built_in = atlas_core::agents::acp_all()
        .iter()
        .find(|a| a.id == agent)
        .cloned();
    let def = built_in.or_else(|| {
        atlas_core::agents::acp_of_person(home)
            .into_iter()
            .find(|a| a.id == agent)
    })?;
    Some(super::acp::of(def))
}

/// The agents of the person who is at `home` that speak ACP.
pub(crate) fn acp(home: &Path) -> Vec<AdapterRef> {
    atlas_core::agents::acp_all()
        .iter()
        .cloned()
        .chain(atlas_core::agents::acp_of_person(home))
        .map(|def| super::acp::of(def) as AdapterRef)
        .collect()
}
