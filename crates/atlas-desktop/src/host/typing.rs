//! What a person types, on its way to a program: kept while the host stands still, never dropped in silence.

use futures_util::FutureExt;
use serde_json::{Value, json};

use super::{HostFail, HostHub, UNANSWERED};

impl HostHub {
    /// Type into a pty. A host that is silent is waited for, not given up on: what it was sent reaches the program, in
    /// order, once it goes on, and what was typed behind it is as good. `say` hears it, as a `host://event`. An error
    /// when the host refused the input, or went away with the answer still due.
    pub async fn write_pty(&self, args: Value, say: impl Fn(Value)) -> Result<Value, HostFail> {
        let (host, pty) = (self.route(&args), args["pty"].clone());
        let client = self.client_coded(&host).await?;
        let silence = match self.call_coded("pty_write", args).await {
            Err(HostFail::Coded(c)) if c.code == UNANSWERED => HostFail::Coded(c),
            answer => return answer,
        };
        let waiting =
            |on: bool| say(json!({"ev": "pty_input", "pty": pty, "waiting": on, "host": true}));
        waiting(true);
        let mut silent = self.silent.subscribe();
        let _ = silent.wait_for(|s| !s.contains(&host)).await;
        waiting(false);
        match client.closed().now_or_never() {
            Some(()) => Err(silence),
            None => Ok(json!({})),
        }
    }
}

#[cfg(test)]
mod tests {
    use atlas_host::HostClient;

    use super::super::LOCAL;
    use super::*;

    /// A hostd frozen after its hello: it reads nothing until `awake`, then answers and hands on what was typed.
    /// `hang_up`: it dies instead.
    async fn hostd_that_freezes(
        mut awake: tokio::sync::watch::Receiver<bool>,
        hang_up: bool,
    ) -> (
        tempfile::TempDir,
        HostHub,
        tokio::sync::mpsc::UnboundedReceiver<String>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("h.sock");
        let listener = atlas_core::ipc::Listener::bind(&sock).unwrap();
        let (tx, typed) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let (r, mut w) = atlas_core::ipc::split(listener.accept().await.unwrap());
            let mut r = BufReader::new(r).lines();
            r.next_line().await.unwrap();
            w.write_all(b"{\"ok\":true}\n").await.unwrap();
            awake.wait_for(|on| *on).await.unwrap();
            if hang_up {
                return;
            }
            while let Ok(Some(line)) = r.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                if v["cmd"] == "pty_write" {
                    let _ = tx.send(v["args"]["data"].as_str().unwrap().to_string());
                }
                let reply = json!({"id": v["id"], "ok": true, "data": {}});
                w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            }
        });
        let c = HostClient::connect(&sock, "t", "test").await.unwrap();
        let hub = HostHub::default();
        hub.clients.write().await.insert(LOCAL.into(), c);
        (tmp, hub, typed)
    }

    // Seen in the real app: hostd stood still for 40 s, "b", "c" and "d" were typed, and only "b" reached the program:
    // the first key had no answer after 10 s, which counted as refused, and what waited behind it was thrown away.
    #[tokio::test]
    async fn keys_typed_while_the_host_stands_still_all_arrive_in_order_and_it_is_said() {
        let (wake, awake) = tokio::sync::watch::channel(false);
        let (_tmp, hub, mut typed) = hostd_that_freezes(awake, false).await;
        tokio::time::pause(); // the call deadlines pass at once
        let said = parking_lot::Mutex::new(Vec::new());
        for key in ["b", "c", "d"] {
            hub.write_pty(json!({"pty": "p", "data": key}), |ev| {
                assert_eq!(ev["pty"], "p");
                said.lock().push(ev["waiting"] == true);
                let _ = wake.send(true);
            })
            .await
            .unwrap();
            assert_eq!(typed.recv().await.as_deref(), Some(key));
        }
        assert_eq!(*said.lock(), [true, false]);
    }

    #[tokio::test]
    async fn keys_a_host_died_with_are_an_error() {
        let (wake, awake) = tokio::sync::watch::channel(false);
        let (_tmp, hub, _typed) = hostd_that_freezes(awake, true).await;
        tokio::time::pause();
        let e = hub
            .write_pty(json!({"pty": "p", "data": "b"}), |_| {
                let _ = wake.send(true);
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&e, HostFail::Coded(c) if c.code == UNANSWERED),
            "{e:?}"
        );
    }
}
