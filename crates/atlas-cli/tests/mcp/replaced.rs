//! `atlas update` under a running `atlas mcp` (#866): the real binary, replaced while it serves.

use super::*;

struct Served {
    child: Child,
    replies: BufReader<std::process::ChildStdout>,
    bin: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `atlas mcp` run from a private copy of the binary, initialized by `client`.
fn serve(client: &str) -> Served {
    let dir = tempfile::TempDir::new().unwrap();
    let bin = dir.path().join("atlas");
    std::fs::copy(BIN, &bin).unwrap();
    let mut child = Command::new(&bin)
        .args(["mcp", "--dir", dir.path().to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let replies = BufReader::new(child.stdout.take().unwrap());
    let mut served = Served {
        child,
        replies,
        bin,
        _dir: dir,
    };
    served.call(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","clientInfo":{"name":client,"version":"1"}}}),
    );
    served
}

impl Served {
    fn call(&mut self, request: Value) -> Value {
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        let mut reply = String::new();
        self.replies.read_line(&mut reply).unwrap();
        serde_json::from_str(&reply).unwrap_or_else(|e| panic!("bad reply {reply:?}: {e}"))
    }

    fn status(&mut self) -> String {
        let reply = self.call(json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"atlas_status","arguments":{}}}));
        reply["result"]["content"].to_string()
    }

    /// What an update does: a new file renamed over the running one.
    fn update(&self) {
        let new = self.bin.with_extension("new");
        std::fs::copy(BIN, &new).unwrap();
        std::fs::rename(new, &self.bin).unwrap();
    }
}

#[test]
fn an_idle_server_under_omp_exits_once_its_binary_is_replaced() {
    let mut s = serve("omp-coding-agent");
    assert!(!s.status().contains("Atlas was updated"));
    s.update();
    // stdin stays open: the exit is the server's own doing.
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = s.child.try_wait().unwrap() {
            break status;
        }
        assert!(start.elapsed() < HANG, "the old server never exited");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
}

#[test]
fn a_client_that_never_respawns_keeps_the_server_and_is_told_to_reconnect() {
    let mut s = serve("claude-code");
    assert!(!s.status().contains("/mcp reconnect"));
    s.update();
    // Past the check interval: it must still be there to answer.
    std::thread::sleep(Duration::from_millis(1500));
    let told = s.status();
    assert!(told.contains("/mcp reconnect atlas"), "{told}");
}
