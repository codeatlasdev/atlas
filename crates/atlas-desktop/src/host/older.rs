//! What the app says when the terminal host that runs is older than it (tests).

use super::*;

/// The commands of a hostd from before `computer_list` and before the mode `fast`, read with the same serde
/// attributes as `HostCmd`, so its refusals are serde's real words.
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
#[allow(dead_code)]
enum OlderCmd {
    Info,
    Exec { mode: OlderMode },
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum OlderMode {
    Slow,
}

/// What that hostd answers a request with, worded and framed as `atlas_host::server` does.
pub(super) async fn refused_by_an_older_hostd(cmd: &str, args: Value) -> HostFail {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("h.sock");
    let listener = atlas_core::ipc::Listener::bind(&sock).unwrap();
    tokio::spawn(async move {
        let (r, mut w) = atlas_core::ipc::split(listener.accept().await.unwrap());
        let mut r = BufReader::new(r).lines();
        r.next_line().await.unwrap();
        w.write_all(b"{\"ok\":true}\n").await.unwrap();
        while let Ok(Some(line)) = r.next_line().await {
            let e = serde_json::from_str::<OlderCmd>(&line).unwrap_err();
            let id = serde_json::from_str::<Value>(&line).unwrap()["id"]
                .as_u64()
                .unwrap();
            let reply = atlas_host::protocol::reply(id, Err(format!("bad request: {e}")));
            w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        }
    });
    let hub = HostHub::default();
    let c = HostClient::connect(&sock, "t", "test").await.unwrap();
    hub.clients.write().await.insert(LOCAL.into(), c);
    hub.call_coded(cmd, args).await.unwrap_err()
}

// Windows, app alpha.34 on a running alpha.33 host: "Computers and servers" showed serde's refusal, with the names of
// every command of the host.
#[tokio::test]
async fn a_command_an_older_host_does_not_know_is_a_code_without_the_command_list() {
    let e = refused_by_an_older_hostd("computer_list", json!({})).await;
    let v = serde_json::to_value(&e).unwrap();
    assert_eq!(v["code"], "hostd.unknown_command", "{v}");
    assert_eq!(v["args"], json!({"command": "computer_list"}));
    let said = v.to_string();
    assert!(
        !said.contains("expected") && !said.contains("exec"),
        "{said}"
    );
}

/// serde says the same words for a value of a known command: that is not an old host's missing command.
#[tokio::test]
async fn an_unknown_value_inside_a_known_command_stays_the_hosts_own_words() {
    let e = refused_by_an_older_hostd("exec", json!({"mode": "fast"})).await;
    let HostFail::Text(said) = e else {
        panic!("{e:?}")
    };
    assert!(
        said.starts_with("bad request: unknown variant `fast`"),
        "{said}"
    );
}
