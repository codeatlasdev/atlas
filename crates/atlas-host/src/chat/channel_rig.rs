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

    /// The chat of `item` asks nothing from now on.
    pub(crate) fn bypass(&self, item: &str) {
        let conversation = item.strip_prefix("chat:").unwrap();
        let chat = super::commands::chat(&self.hub, conversation).unwrap();
        chat.with(&self.hub, |inner, cx, _| {
            inner.record.mode = Some(super::driver::BYPASS.into());
            inner.save(cx.hub);
        });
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

/// Every claude chat `hub` opens answers each turn with `words`; its files are kept in `dir`.
pub(crate) fn fake_claude(hub: &Hub, dir: &std::path::Path, words: &str) {
    use std::os::unix::fs::PermissionsExt;
    let engine = dir.join("chat-claude");
    let replay = include_str!("testdata/channel-agent.mjs");
    std::fs::write(dir.join("replay.mjs"), replay).unwrap();
    std::fs::write(dir.join("claude.jsonl"), words).unwrap();
    let at = dir.display();
    let run = format!("#!/bin/sh\nexec node {at}/replay.mjs {at}/claude.jsonl {at} \"$@\"\n");
    std::fs::write(&engine, run).unwrap();
    std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
    *hub.chat.bins.lock() = Some(Arc::new(move |_: &str| Ok(engine.clone())));
    *hub.chat.home.lock() = Some(dir.into());
}
