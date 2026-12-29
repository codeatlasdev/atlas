//! A phone's `agent_send` carries a `command_id`. The reply can be lost with the link (hostd updated, the network
//! changed): the phone then gives the words back, and sending them again must not type them twice. Kept in
//! `<dir>/mobile/sends.json` so a successor hostd knows them too.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::protocol::HostCmd;
use crate::pty::Out;
use crate::server::Hub;

const KEPT: usize = 128;

pub(crate) struct Sends {
    file: PathBuf,
    done: Mutex<VecDeque<String>>,
    /// The sends being typed. A repeat that arrives meanwhile waits for the first one's answer; any other send goes on,
    /// however long that one takes.
    typing: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Sends {
    pub(super) fn load(file: PathBuf) -> Self {
        // tree-access: hostd's own file (`<dir>/mobile/sends.json`)
        let done = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            file,
            done: Mutex::new(done),
            typing: Mutex::default(),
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
        let gate = self.typing.lock().entry(key.clone()).or_default().clone();
        {
            let _first = gate.lock().await;
            self.once(&key, id, tx, send).await;
        }
        let mut typing = self.typing.lock();
        // This one and the map's: no repeat is waiting.
        if Arc::strong_count(&gate) <= 2 {
            typing.remove(&key);
        }
    }

    async fn once<F: Future<Output = ()>>(
        &self,
        key: &str,
        id: u64,
        tx: Out,
        send: impl FnOnce(Out) -> F,
    ) {
        if self.done.lock().iter().any(|k| k == key) {
            let _ = tx.force(crate::protocol::reply(id, Ok(json!({}))));
            return;
        }
        let (out, mut answers) = crate::pty::out_channel();
        send(out).await;
        let Some(line) = answers.recv().await else {
            return;
        };
        if serde_json::from_str::<Value>(&line).is_ok_and(|v| v["ok"] == true) {
            let mut done = self.done.lock();
            done.push_back(key.to_string());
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal that takes no input holds its own send, not the ones to other terminals or from other phones.
    #[tokio::test]
    async fn a_send_that_hangs_holds_only_its_own_repeat() {
        let tmp = tempfile::tempdir().unwrap();
        let sends = Arc::new(Sends::load(tmp.path().join("sends.json")));
        let typed = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        let (tx, mut stuck) = crate::pty::out_channel();
        let start = |id: u64| {
            let (sends, typed, release, tx) =
                (sends.clone(), typed.clone(), release.clone(), tx.clone());
            tokio::spawn(async move {
                sends
                    .run("phone a".into(), id, tx, |out| async move {
                        typed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let _go = release.acquire().await.unwrap();
                        let _ = out.force(crate::protocol::reply(id, Ok(json!({}))));
                    })
                    .await;
            })
        };
        let first = start(1);
        while typed.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        let repeat = start(2);

        let (tx, mut other) = crate::pty::out_channel();
        let send = sends.run("phone b".into(), 3, tx, |out| async move {
            let _ = out.force(crate::protocol::reply(3, Ok(json!({}))));
        });
        tokio::time::timeout(atlas_core::scaling::HANG, send)
            .await
            .expect("another send waited for the one that hangs");
        assert!(other.recv().await.unwrap().contains("\"ok\":true"));

        release.add_permits(1);
        first.await.unwrap();
        repeat.await.unwrap();
        for _ in 0..2 {
            assert!(stuck.recv().await.unwrap().contains("\"ok\":true"));
        }
        assert_eq!(typed.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(sends.typing.lock().is_empty());
    }
}
