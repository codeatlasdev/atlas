//! Running `hostd --audit-tool` on the server over ssh.

use super::*;

// ── the server side ──────────────────────────────────────────────────────────

/// Shell that runs one `--audit-tool` request as the crew user in its data dir. The request is JSON, quoted whole.
pub(super) fn tool_script(request: &Value) -> String {
    format!(
        "u=$({WHICH_USER}); printf %s {} | sudo -n -u \"$u\" {INSTALL_DIR}/atlas hostd --audit-tool --dir \"/var/lib/$u/.atlas\"",
        shq(&request.to_string())
    )
}

pub(super) async fn ask(ssh: SshPort, target: &str, request: &Value, what: &str) -> Result<Value> {
    let out = ssh
        .remote(target)
        .exec(&tool_script(request))
        .await
        .with_context(|| target.to_string())?;
    if out.code != 0 {
        bail!(transfer::explain_failure(
            target,
            what,
            out.code,
            &out.stderr
        ));
    }
    serde_json::from_str(&out.stdout)
        .with_context(|| t!("cmd_crew_audit_answer_unreadable", target = target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_reaches_the_server_as_one_quoted_argument() {
        let s = tool_script(&json!({"op": "verify", "crewmates": ["x'; rm -rf /; '"]}));
        // The whole request is one single-quoted word fed to printf, so an id can never run as shell.
        assert!(s.contains("printf %s '{"), "{s}");
        assert!(s.contains("hostd --audit-tool"), "{s}");
        assert!(!s.contains("x'; rm"), "{s}");
    }
}
