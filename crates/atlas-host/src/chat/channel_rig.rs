//! The chat rig for the channel tests: engines that answer every turn with the words a test gave them.

use std::path::PathBuf;
use std::sync::Arc;

use super::tests::Rig;
use super::*;
use crate::server::Hub;

pub(crate) struct ChannelRig {
    rig: Rig,
    pub(crate) hub: Arc<Hub>,
}

impl ChannelRig {
    pub(crate) fn new() -> Self {
        let rig = Rig::new();
        std::fs::write(
            rig.path("replay.mjs"),
            include_str!("testdata/channel-agent.mjs"),
        )
        .unwrap();
        let hub = rig.hub.clone();
        Self { rig, hub }
    }

    pub(crate) fn work(&self) -> PathBuf {
        self.rig.path("work")
    }

    pub(crate) async fn open(&self, agent: &str) -> String {
        self.rig.open(agent).await
    }

    /// What `agent` answers every turn.
    pub(crate) fn reply(&self, agent: &str, words: &str) {
        self.rig.script(agent, words);
    }

    /// `agent` takes a turn and never ends it until told to stop.
    pub(crate) fn hang(&self, agent: &str) {
        self.rig.script(agent, "!hang");
    }

    /// Every message the engine `agent` was given.
    pub(crate) fn told(&self, agent: &str) -> String {
        std::fs::read_to_string(self.rig.path(&format!("{agent}.told"))).unwrap_or_default()
    }

    /// The chat of `item` is gone from this computer.
    pub(crate) fn end(&self, item: &str) {
        let conversation = item.strip_prefix("chat:").unwrap();
        self.hub.chat.open.lock().remove(conversation);
        std::fs::remove_dir_all(record::dir(&self.hub.dir, conversation).unwrap()).unwrap();
    }

    /// Another daemon over the same folder.
    pub(crate) fn restart(mut self) -> Self {
        let hub = Hub::scratch(&self.hub.dir).unwrap();
        *hub.chat.bins.lock() = self.hub.chat.bins.lock().clone();
        *hub.chat.home.lock() = self.hub.chat.home.lock().clone();
        self.hub = hub;
        self
    }
}
