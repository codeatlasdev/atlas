//! The approval extension hostd gives omp: every tool call asks hostd before it runs.

use super::omp::EXTENSION_WAIT;

/// Public wrapper for use from runner.rs.
pub(crate) fn write_approval_extension_pub(
    path: &std::path::Path,
    hook_port: u16,
    hook_token: &str,
    pane_key: &str,
) -> Result<(), String> {
    write_approval_extension(path, hook_port, hook_token, pane_key)
}

/// Write the TypeScript omp approval extension to `path`.
/// The extension listens for `tool_call` events via the omp Extension API and
/// POSTs to hostd's `/hook/omp/decision` endpoint, blocking until the user
/// allows or denies the tool call (hostd waits [`CREWMATE_DECISION_WAIT`], 30 minutes).
pub(super) fn write_approval_extension(
    path: &std::path::Path,
    hook_port: u16,
    hook_token: &str,
    pane_key: &str,
) -> Result<(), String> {
    // The hook coordinates are written in, for an extension runtime that does not propagate env vars.
    let content = format!(
        r#"// Atlas hostd approval extension — generated, do not edit.
// FAIL-CLOSED: any error, timeout, non-2xx, or malformed reply blocks the tool call.

import {{ readFileSync }} from "node:fs";

export default function atlasApproval(pi) {{
    const HOST  = process.env.ATLAS_HOOK_HOST  || "127.0.0.1";
    const PORT  = process.env.ATLAS_HOOK_PORT  || "{port}";
    const TOKEN = process.env.ATLAS_HOOK_TOKEN || "{token}";
    const PANE  = process.env.ATLAS_PANE_KEY   || "{pane}";
    // This turn's own secret, from its env only (a file of the crewmate's is shared by its tasks).
    const TURN  = process.env.ATLAS_TURN_SECRET || "";

    // A turn that outlives hostd has a file that says where hostd is now, read for every call: a restart is not a
    // refusal, the same call is made again until hostd is back.
    const ENDPOINT = process.env.ATLAS_HOOK_ENDPOINT || "";
    const where = () => {{
        let port = PORT, token = TOKEN;
        try {{
            const file = ENDPOINT ? readFileSync(ENDPOINT, "utf8") : "";
            port = /^ATLAS_HOOK_PORT=(.+)$/m.exec(file)?.[1].trim() || port;
            token = /^ATLAS_HOOK_TOKEN=(.+)$/m.exec(file)?.[1].trim() || token;
        }} catch (_) {{}}
        return {{ url: `http://${{HOST}}:${{port}}/hook/omp/decision`, token }};
    }};
    const ask = async (body) => {{
        const until = Date.now() + {away_ms};
        for (;;) {{
            const {{ url, token }} = where();
            try {{
                return await fetch(url, {{
                    method: "POST",
                    headers: {{ "Content-Type": "application/json", "x-atlas-hook-token": token }},
                    body,
                    // Longer than hostd's own wait, which answers first (and audits it).
                    signal: AbortSignal.timeout({wait_ms}),
                }});
            }} catch (e) {{
                if (!ENDPOINT || (e && e.name === "TimeoutError") || Date.now() >= until) throw e;
            }}
            await new Promise((done) => setTimeout(done, 250));
        }}
    }};

    pi.on("tool_call", async (event) => {{
        // Fail-closed: the tool runs only on an explicit "allow"; every other end blocks it and says which.
        let reason = "the approval request failed";
        try {{
            const resp = await ask(JSON.stringify({{
                pane_key: PANE,
                turn: TURN,
                payload: {{ tool_name: event.toolName, tool_input: event.input, tool_use_id: event.toolCallId }},
            }}));
            if (!resp.ok) {{
                reason = `the approval request failed: hostd answered ${{resp.status}}`;
            }} else {{
                const data = await resp.json();
                // What hostd wants the agent to read as a message of its own (a mode change, an allowed call's
                // comment): a steering message, delivered whatever the decision.
                if (data && typeof data.steer === "string" && data.steer) {{
                    try {{ pi.sendUserMessage(data.steer, {{ deliverAs: "steer" }}); }} catch (_) {{}}
                }}
                if (data && data.decision === "allow") return;
                // The reason hostd gives (the owner's comment, a rail, nobody answered) comes back to the agent as is.
                reason = data && typeof data.message === "string" && data.message
                    ? data.message
                    : data && data.decision === "deny"
                        ? "the owner denied this tool call"
                        : "nobody answered the approval request in time";
            }}
        }} catch (e) {{
            reason = e && e.name === "TimeoutError"
                ? "nobody answered the approval request in time"
                : `the approval request failed: ${{e && e.message}}`;
        }}
        return {{ block: true, reason }};
    }});
}}
"#,
        port = hook_port,
        token = hook_token,
        pane = pane_key,
        wait_ms = EXTENSION_WAIT.as_millis(),
        away_ms = crate::crew::mcp::HOSTD_AWAY.as_millis(),
    );
    if let Some(parent) = path.parent() {
        // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
        std::fs::create_dir_all(parent).map_err(|e| format!("omp extension dir: {e}"))?;
    }
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::write(path, content).map_err(|e| format!("omp extension write: {e}"))
}

#[cfg(all(test, unix))]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // A tool call of omp waits out a restart of hostd: the file says where the new one is, and the same call is made there.
    #[tokio::test]
    async fn the_extension_asks_the_hostd_that_came_back() {
        let dir = tempfile::tempdir().unwrap();
        let ext = dir.path().join("ext.mjs");
        super::write_approval_extension(&ext, 1, "old", "crew:c:t").unwrap();
        let endpoint = dir.path().join("endpoint.env");
        std::fs::write(&endpoint, "ATLAS_HOOK_PORT=1\nATLAS_HOOK_TOKEN=old\n").unwrap();
        let run = format!(
            "const ext = (await import({ext:?})).default; let call; ext({{on: (_, f) => call = f, sendUserMessage() {{}}}}); \
             console.log(JSON.stringify(await call({{toolName: 'bash', input: {{}}, toolCallId: 'c9'}}) ?? 'allowed'));"
        );
        let node = tokio::process::Command::new("node")
            .args(["--input-type=module", "-e", &run])
            .env("ATLAS_HOOK_ENDPOINT", &endpoint)
            .env_remove("ATLAS_HOOK_PORT")
            .env_remove("ATLAS_HOOK_HOST")
            .env_remove("ATLAS_HOOK_TOKEN")
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        // Hostd is away for a moment, then listens on another port.
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            &endpoint,
            format!("ATLAS_HOOK_PORT={port}\nATLAS_HOOK_TOKEN=new\n"),
        )
        .unwrap();
        let served = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut asked = Vec::new();
            let mut buf = [0u8; 4096];
            while !String::from_utf8_lossy(&asked).contains("}}") {
                let n = s.read(&mut buf).await.unwrap();
                asked.extend_from_slice(&buf[..n]);
            }
            let body = r#"{"decision":"allow"}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&asked).into_owned()
        });
        let out = tokio::time::timeout(std::time::Duration::from_secs(30), node.wait_with_output())
            .await
            .expect("the extension never answered")
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "\"allowed\"");
        let asked = served.await.unwrap();
        assert!(asked.contains("x-atlas-hook-token: new"), "{asked}");
        assert!(asked.contains("\"tool_use_id\":\"c9\""), "{asked}");
    }
}
