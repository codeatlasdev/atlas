//! SCRATCH (E1 acceptance, not committed): a protocol-level Atlas Mobile phone. Real iroh dial and the real
//! `pair` command, so scopes, the audit and pushes behave as for the app.
//!   e1_phone pair <atlas-mobile://pair?...> <state.json>
//!   e1_phone call <state.json> <cmd> '<args json>' [watch_secs]
use std::time::Duration;

use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a[1].as_str() {
        "pair" => {
            let u = url::Url::parse(&a[2]).unwrap();
            let q: Vec<(String, String)> = u.query_pairs().map(|(k, v)| (k.into(), v.into())).collect();
            let get = |k: &str| q.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone()).unwrap();
            let addrs: Vec<String> = q.iter().filter(|(k, _)| k == "addr").map(|(_, v)| v.clone()).collect();
            let key = SecretKey::generate();
            let st = json!({"key": hex(&key.to_bytes()), "node": get("node"), "addrs": addrs});
            let r = run(&st, "pair", json!({"code": get("code"), "name": "E1 phone"}), 0, Some(key)).await;
            std::fs::write(&a[3], st.to_string()).unwrap();
            println!("{r}");
        }
        _ => {
            let st: Value = serde_json::from_str(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
            let args: Value = serde_json::from_str(&a[4]).unwrap();
            let secs: u64 = a.get(5).map(|s| s.parse().unwrap()).unwrap_or(0);
            println!("{}", run(&st, &a[3], args, secs, None).await);
        }
    }
}

fn hex(b: &[u8; 32]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn unhex(s: &str) -> [u8; 32] {
    let mut o = [0u8; 32];
    for i in 0..32 { o[i] = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap(); }
    o
}

async fn run(st: &Value, cmd: &str, args: Value, watch: u64, key: Option<SecretKey>) -> Value {
    let key = key.unwrap_or_else(|| SecretKey::from_bytes(&unhex(st["key"].as_str().unwrap())));
    let ep = Endpoint::builder(iroh::endpoint::presets::Minimal).secret_key(key).bind().await.unwrap();
    let id: PublicKey = st["node"].as_str().unwrap().parse().unwrap();
    let mut addr = EndpointAddr::new(id);
    for s in st["addrs"].as_array().unwrap() {
        if let Ok(sa) = s.as_str().unwrap().parse::<std::net::SocketAddr>() { addr = addr.with_ip_addr(sa); }
    }
    let conn = ep.connect(addr, b"atlas-mobile/1").await.expect("dial");
    let (mut send, recv) = conn.open_bi().await.unwrap();
    let mut recv = BufReader::new(recv);
    let t0 = std::time::Instant::now();
    send.write_all((json!({"id": 1, "cmd": cmd, "args": args}).to_string() + "\n").as_bytes()).await.unwrap();
    let mut reply = Value::Null;
    let mut pushes = vec![];
    let end = std::time::Instant::now() + Duration::from_secs(watch.max(1) + 20);
    let mut buf = String::new();
    loop {
        if reply != Value::Null && std::time::Instant::now() >= t0 + Duration::from_secs(watch) { break; }
        if std::time::Instant::now() > end { break; }
        buf.clear();
        match tokio::time::timeout(Duration::from_millis(500), recv.read_line(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(_)) => {
                let v: Value = serde_json::from_str(&buf).unwrap_or(Value::Null);
                if v["id"] == 1 { reply = v; reply["_ms"] = json!(t0.elapsed().as_millis() as u64); } else { pushes.push(json!({"t_ms": t0.elapsed().as_millis() as u64, "push": v})); }
            }
            Err(_) => {}
        }
    }
    conn.close(0u32.into(), b"bye");
    json!({"reply": reply, "pushes": pushes})
}
