//! Windows has no keeper yet (#1568, `docs/dev-notes/windows-keeper.md`): a crash of hostd ends its terminals.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Hub, ServeOpts};
use crate::pty::Session;

pub(super) struct Held;

impl Held {
    pub(super) async fn begin(
        _dir: &Path,
        _scroll_dir: &Path,
        _program: Option<&PathBuf>,
        _opts: &ServeOpts,
        _sessions: &mut HashMap<String, Arc<Session>>,
    ) -> Self {
        Self
    }

    pub(super) fn may_run(&self, _scroll_dir: &Path, _id: &str) -> bool {
        false
    }

    pub(super) fn chats_in(&self) -> Option<std::path::PathBuf> {
        None
    }

    pub(super) fn watch(&mut self, _hub: &Arc<Hub>) {}

    pub(super) fn before_sweep(&self, _hub: &Hub) {}

    pub(super) fn quit(&self) {}
}
