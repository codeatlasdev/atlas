//! `pane_file_put`: a file for the agent of a terminal, kept in Atlas's own folder of that terminal, beside its record
//! and removed with it (`Session::remove_files`). Never in the project.

use std::sync::Arc;

use atlas_core::progress::{Coded, Failure};
use serde_json::{Value, json};

use crate::protocol::HostCmd;
use crate::server::Hub;

pub(crate) const CREWMATE: &str = "pane.crewmate";
pub(crate) const ENDED: &str = "pane.ended";

pub(crate) fn refused(code: &'static str, pane: &str) -> Coded {
    let why = if code == CREWMATE {
        "that terminal is a crewmate's: send it a task"
    } else {
        "no agent of yours runs in that terminal any more"
    };
    Coded::new(code, json!({"pane": pane, "next": "atlas agent ls"}), why)
}

/// `pane_file_put`, off the runtime.
pub(crate) async fn answer(hub: &Arc<Hub>, cmd: HostCmd) -> Result<Value, Failure> {
    let HostCmd::PaneFilePut {
        pane,
        upload,
        seq,
        data,
        last,
        name,
    } = cmd
    else {
        unreachable!("only `pane_file_put` is sent here");
    };
    let hub = hub.clone();
    tokio::task::spawn_blocking(move || put(&hub, &pane, (&upload, seq, &data, last, &name)))
        .await
        .unwrap_or_else(|e| Err(Failure::from(e.to_string())))
}

/// One piece; blocking.
pub(crate) fn put(
    hub: &Arc<Hub>,
    pane: &str,
    (upload, seq, data, last, name): (&str, u32, &str, bool, &str),
) -> Result<Value, Failure> {
    if crate::crew::pane::is_crewmate_pane(pane) {
        return Err(refused(CREWMATE, pane).into());
    }
    let pty = crate::mail::agent_terminal(hub, pane).ok_or_else(|| refused(ENDED, pane))?;
    let session = hub.get(&pty).map_err(|_| refused(ENDED, pane))?;
    // Two pieces of one upload never interleave.
    let _held = hub.pane_uploads.lock();
    crate::uploads::file(&session.files_dir(), upload, seq, data, last, name)
}
