//! Move an omp session to the folder its tab is in before resuming it (#1439). `omp --resume` goes back to the
//! directory saved in the session, whatever it was started in; `omp session pack` + `unpack --cwd` keeps the
//! session's id and makes that directory the new one.

use std::io::BufRead;
use std::path::Path;

use crate::host::{HostHub, LOCAL};
use crate::worktree::exec_on;

const TIMEOUT_MS: u64 = 60_000;

/// The session file to resume in `cwd`: `file` itself when it is already there, else the moved copy.
/// `omp` is the argv that runs omp on `host`.
pub async fn relocate(
    hub: &HostHub,
    host: &str,
    omp: &[&str],
    file: &str,
    cwd: &str,
) -> Result<String, String> {
    let root = Path::new("/");
    let head = if host == LOCAL {
        let f = std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?;
        // The title slot and the header are the first two lines.
        std::io::BufReader::new(f)
            .lines()
            .take(4)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{file}: {e}"))?
            .join("\n")
    } else {
        exec_on(hub, host, root, &["head", "-n", "4", file], TIMEOUT_MS)
            .await?
            .stdout
    };
    let Some(saved) = header_cwd(&head) else {
        return Ok(file.to_string());
    };
    let same = if host == LOCAL {
        // `/tmp` and `/private/tmp` are one folder.
        let real = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| p.into());
        real(&saved) == real(cwd)
    } else {
        let test = ["sh", "-c", r#"[ "$1" -ef "$2" ]"#, "sh", &saved, cwd];
        exec_on(hub, host, root, &test, TIMEOUT_MS).await?.code == Some(0)
    };
    if same {
        return Ok(file.to_string());
    }
    let archive = format!("{file}.atlas-move.tar");
    let run = async |args: &[&str]| -> Result<String, String> {
        let argv = [omp, args].concat();
        let out = exec_on(hub, host, Path::new(cwd), &argv, TIMEOUT_MS).await?;
        match out.code {
            Some(0) => Ok(out.stdout),
            _ => Err(out.stderr.trim().to_string()),
        }
    };
    run(&["session", "pack", file, &archive]).await?;
    let unpacked = run(&["session", "unpack", &archive, "--cwd", cwd]).await;
    if host == LOCAL {
        let _ = std::fs::remove_file(&archive);
    } else {
        let _ = exec_on(hub, host, root, &["rm", "-f", &archive], TIMEOUT_MS).await;
    }
    let unpacked = unpacked?;
    session_path(&unpacked).ok_or_else(|| format!("omp session unpack named no file: {unpacked}"))
}

/// What makes `agent`'s resume run in `cwd` (a tab the user moved). `codex resume` otherwise stops at a prompt whose
/// default is the session's old folder.
pub fn resume_in(agent: &str, cwd: &str) -> Vec<String> {
    match agent {
        "codex" => vec!["--cd".into(), cwd.into()],
        _ => Vec::new(),
    }
}

/// The `cwd` of the `{"type":"session"}` header among a session file's first lines.
fn header_cwd(head: &str) -> Option<String> {
    head.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "session")
        .and_then(|v| v["cwd"].as_str().map(str::to_string))
}

/// The session file `omp session unpack` printed; it may add notes on other lines.
fn session_path(out: &str) -> Option<String> {
    out.lines()
        .map(str::trim)
        .find(|l| l.ends_with(".jsonl"))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    // #1439: after Move tab there, Restart left Codex asking which folder to use, the old one selected.
    #[test]
    fn codex_is_told_the_folder_of_a_moved_tab() {
        assert_eq!(resume_in("codex", "/w-fix"), ["--cd", "/w-fix"]);
        assert!(resume_in("omp", "/w-fix").is_empty());
        assert!(resume_in("claude", "/w-fix").is_empty());
    }

    // Shapes recorded from omp 19.8.10 (ids and paths invented).
    #[test]
    fn reads_the_folder_a_session_belongs_to_past_its_title_slot() {
        let head = concat!(
            r#"{"type":"title","v":1,"title":"Add pay worktree","source":"auto"}"#,
            "\n",
            r#"{"type":"session","version":3,"id":"01a2a230-0000-7000-8000-000000000001","cwd":"/code/shop-search"}"#,
            "\n",
            r#"{"type":"message","cwd":"/elsewhere"}"#,
        );
        assert_eq!(header_cwd(head).as_deref(), Some("/code/shop-search"));
        assert_eq!(header_cwd("not json\n"), None);
    }

    #[test]
    fn takes_the_unpacked_file_and_not_the_note_after_it() {
        let out = "/home/u/.omp/agent/sessions/--code-shop-pay--/2026_01a2.jsonl\n\
                   Replaced the local copy of this session (01a2).\n";
        assert_eq!(
            session_path(out).as_deref(),
            Some("/home/u/.omp/agent/sessions/--code-shop-pay--/2026_01a2.jsonl")
        );
        assert_eq!(session_path("error: archive not found\n"), None);
    }
}
