//! One engine, one adapter: what it can do, declared, and how it is started. A new engine is one file with an
//! [`Adapter`] and its [`Driver`], a line in [`ALL`], recorded frames and the conformance test. A client asks
//! [`Capabilities`], never the engine's name.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::driver::{Driver, ModelInfo};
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
}

pub(crate) trait Adapter: Sync {
    /// The id of the agent in `agents.json`.
    fn agent(&self) -> &'static str;

    /// The engine starts in an empty folder of hostd's and is told the project's with `--cwd`.
    fn starts_outside(&self) -> bool {
        false
    }
    fn capabilities(&self) -> Capabilities;
    /// The session id is hostd's to choose (else the engine names it in its first frames).
    fn mints_session(&self) -> bool {
        false
    }
    /// The arguments of the process that stays for the chat. `None`: one process per turn ([`Driver::turn_args`]).
    fn args(&self, session: &str, resume: bool) -> Option<Vec<String>>;
    fn driver(&self, cwd: PathBuf, resume: Option<String>) -> Box<dyn Driver>;
    /// The arguments of a process that only says which models the engine has: no turn, no saved session.
    fn probe_args(&self) -> Vec<String>;
    /// The models, for a probe that prints a list instead of speaking its protocol.
    fn listed_models(&self, _stdout: &str) -> Option<Vec<ModelInfo>> {
        None
    }
    /// What this engine loads from the folder it runs in: hostd starts it only once the person trusts that.
    fn loads(&self) -> &'static [Source] {
        &[]
    }
    /// The engine's own record says the person trusted one of `folders`. Read only.
    fn trusts(&self, _home: &Path, _folders: &[PathBuf]) -> bool {
        false
    }
}

/// Every engine a project chat can drive.
pub(crate) static ALL: &[&dyn Adapter] = &[
    &super::claude::ClaudeAdapter,
    &super::omp::OmpAdapter,
    &super::codex::CodexAdapter,
    &super::opencode::OpencodeAdapter,
];

pub(crate) fn of(agent: &str) -> Option<&'static dyn Adapter> {
    ALL.iter().copied().find(|a| a.agent() == agent)
}
