//! The capture browsers of a crew server: their status and install.

use super::*;

/// What `atlas crew browsers status` found: `ready` when nothing is missing, else one `problems` line per
/// missing piece, as the CLI wrote them (`node: Node 18.19.1 found, need >= 20 …`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CrewBrowsersStatus {
    pub ready: bool,
    pub problems: Vec<String>,
}

/// Read `atlas crew browsers status` output: exit 0 is ready, exit 1 lists the missing pieces on stdout (each
/// prefixed `✗ `, colour already off); anything else (ssh refused, sudo asks for a password) is the error.
fn parse_browsers_status(
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<CrewBrowsersStatus, String> {
    let lines = |s: &str| -> Vec<String> {
        s.lines()
            .map(|l| l.trim().trim_start_matches('✗').trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    };
    match code {
        Some(0) => Ok(CrewBrowsersStatus {
            ready: true,
            problems: vec![],
        }),
        Some(1) if !lines(stdout).is_empty() => Ok(CrewBrowsersStatus {
            ready: false,
            problems: lines(stdout),
        }),
        _ => {
            let why = lines(stderr)
                .pop()
                .or_else(|| lines(stdout).pop())
                .unwrap_or_else(|| t!("native_crew_browsers_status_failed"));
            Err(why)
        }
    }
}

/// `atlas crew browsers status <target>`: needs the admin SSH target (the one that can `sudo`), not the crew
/// service user.
#[tauri::command]
pub async fn crew_browsers_status(
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
) -> Result<CrewBrowsersStatus, String> {
    let argv = browsers_argv(
        "status",
        &target,
        port,
        sudo_password.is_some(),
        identity.as_deref(),
    );
    let stdin = if sudo_password.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = atlas_command(&argv, stdin)
        .await?
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| t!("native_updates_cannot_run_atlas", error = e.to_string()))?;
    if let Some(pw) = sudo_password
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(format!("{pw}\n").as_bytes()).await;
    }
    // A server that never answers must not leave the row on "Checking…".
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        child.wait_with_output(),
    )
    .await
    .map_err(|_| t!("native_remote_no_answer", target = &target, seconds = 120))?
    .map_err(|e| {
        t!(
            "native_crew_wait_failed",
            program = "atlas",
            error = e.to_string()
        )
    })?;
    parse_browsers_status(
        out.status.code(),
        &atlas_tui::runtime::text::strip_ansi(&String::from_utf8_lossy(&out.stdout)),
        &atlas_tui::runtime::text::strip_ansi(&String::from_utf8_lossy(&out.stderr)),
    )
}

/// `atlas crew browsers install <target>`, streaming each line as `crew://install-line` like the server install.
#[tauri::command]
pub async fn crew_browsers_install(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
) -> Result<(), String> {
    let argv = browsers_argv(
        "install",
        &target,
        port,
        sudo_password.is_some(),
        identity.as_deref(),
    );
    run_streamed(app, argv, sudo_password, "atlas crew browsers install")
        .await
        .map_err(|e| e.detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `atlas crew browsers status` printed, as the CLI's own test wrote it (`UPDATE_FIXTURES=1` there).
    fn cli_fixture(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../atlas-cli/src/commands/crew/fixtures")
            .join(name);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    // Incident class: the screen reads the CLI's printed text. The real output for a host whose capture runtime has
    // nothing installed lists each missing piece; the real output for a ready host says ready.
    #[test]
    fn status_reads_the_real_cli_output() {
        let missing =
            atlas_tui::runtime::text::strip_ansi(&cli_fixture("browsers-status-missing.txt"));
        let s = parse_browsers_status(Some(1), &missing, "").unwrap();
        assert!(!s.ready);
        assert!(
            s.problems[0].starts_with("runtime: Node.js v"),
            "{:?}",
            s.problems
        );
        assert!(
            s.problems
                .iter()
                .any(|p| p.starts_with("browser: not installed"))
        );
        assert!(
            s.problems
                .iter()
                .all(|p| !p.contains('✗') && !p.contains('\x1b'))
        );

        let ready = atlas_tui::runtime::text::strip_ansi(&cli_fixture("browsers-status-ready.txt"));
        assert_eq!(
            parse_browsers_status(Some(0), &ready, "").unwrap(),
            CrewBrowsersStatus {
                ready: true,
                problems: vec![]
            }
        );

        // Contract with the screen: `testdata/crew/crew_browsers_status.json` is what
        // `crew_browsers_status` really serializes; `browsers.test.ts` feeds it to the frontend's own reader.
        // `UPDATE_FIXTURES=1` regenerates it.
        let fresh = serde_json::json!({
            "missing": s,
            "ready": parse_browsers_status(Some(0), &ready, "").unwrap(),
        });
        contract_fixture("crew_browsers_status.json", &fresh);
    }

    // A failure that is not "pieces missing" is an error with the reason, never an empty "missing" list.
    #[test]
    fn status_failures_are_errors_not_empty_lists() {
        let e = parse_browsers_status(Some(1), "", "Error: cannot reach ubuntu@srv: refused\n")
            .unwrap_err();
        assert_eq!(e, "Error: cannot reach ubuntu@srv: refused");
        assert!(parse_browsers_status(None, "", "").is_err());
    }
}
