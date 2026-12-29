//! A phone's `agent_send` carries a `command_id`. The reply can be lost with the link (hostd updated, the network
//! changed): the phone then gives the words back, and sending them again must not type them twice. Kept in
//! `<dir>/mobile/sends.json` so a successor hostd knows them too.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::protocol::HostCmd;
use crate::pty::Out;
use crate::server::Hub;

const KEPT: usize = 128;

pub(crate) struct Sends {
    file: PathBuf,
    /// Held across a send: a repeat that arrives while the first is being typed waits for its answer.
    done: tokio::sync::Mutex<VecDeque<String>>,
}

impl Sends {
    pub(super) fn load(file: PathBuf) -> Self {
        let done = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            file,
            done: tokio::sync::Mutex::new(done),
        }
    }

    /// Answers request `id` on `tx`: with `ok` when `key` was already done, else with what `send` answers. Only a
    /// send that succeeded is remembered.
    async fn run<F: Future<Output = ()>>(
        &self,
        key: String,
        id: u64,
        tx: Out,
        send: impl FnOnce(Out) -> F,
    ) {
        let mut done = self.done.lock().await;
        if done.contains(&key) {
            let _ = tx.force(crate::protocol::reply(id, Ok(json!({}))));
            return;
        }
        let (out, mut answers) = crate::pty::out_channel();
        send(out).await;
        let Some(line) = answers.recv().await else {
            return;
        };
        if serde_json::from_str::<Value>(&line).is_ok_and(|v| v["ok"] == true) {
            done.push_back(key);
            if done.len() > KEPT {
                done.pop_front();
            }
            let text = json!(&*done).to_string();
            if let Err(e) = crate::paths::write_private(&self.file, text.as_bytes()) {
                // i18n-ignore: log
                eprintln!("hostd: mobile: saving the sends: {e}");
            }
        }
        let _ = tx.force(line);
    }
}

/// Answers the `agent_send` of phone `node` in `line`, which carries a `command_id`, off the session's loop.
pub(super) fn spawn(
    hub: &Arc<Hub>,
    node: &str,
    cmd: HostCmd,
    conn_id: u64,
    id: u64,
    tx: &Out,
    line: String,
) {
    let raw: Value = serde_json::from_str(&line).unwrap_or_default();
    let command = raw["args"]["command_id"].as_str().unwrap_or_default();
    let key = format!("{node} {command}");
    let (hub, tx) = (hub.clone(), tx.clone());
    tokio::spawn(async move {
        let sends = hub.mobile.sends.clone();
        sends
            .run(key, id, tx, |out| {
                crate::care::daemon::answer_guarded(hub, cmd, conn_id, id, out, None, line)
            })
            .await;
    });
}
