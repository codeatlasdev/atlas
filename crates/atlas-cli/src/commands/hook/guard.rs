//! What the hook says to the harness: the session-start context for an Atlas project, the denial of `Bash` commands
//! that would start the interactive `atlas dev` TUI (including `bun|npm|pnpm|yarn dev` when that script is it), and
//! the agent guard's answer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use atlas_work::guard::{self, Call, Ctx};
use serde_json::Value;

use super::Harness;

const MAX_STATUS_LINES: usize = 25;

fn find_root(start: &Path) -> Option<PathBuf> {
    atlas_config::find_root(start)
}

/// Session-start context for an Atlas project, `None` outside one.
pub(super) fn session_context(cwd: &Path) -> Option<String> {
    let root = find_root(cwd)?;
    let mut said = match atlas_tui::status::live_status(&root) {
        Ok(table) => {
            let lines: Vec<&str> = table.trim().lines().collect();
            let shown = if lines.len() > MAX_STATUS_LINES {
                let mut v: Vec<String> = lines[..MAX_STATUS_LINES]
                    .iter()
                    .map(|l| (*l).to_string())
                    .collect();
                v.push(format!("… ({} more lines)", lines.len() - MAX_STATUS_LINES));
                v.join("\n")
            } else {
                lines.join("\n")
            };
            format!(
                "atlas dev is RUNNING for {}:\n{shown}\nUse the atlas MCP tools (atlas_status, atlas_logs, atlas_restart, …) to inspect or control it. Never run `atlas dev` yourself.",
                root.display()
            )
        }
        Err(_) => format!(
            "atlas dev is NOT running for {}. If you need the stack, start it with the atlas MCP tool `atlas_up`. Never run `atlas dev` yourself; the atlas MCP tools and `atlas dev status` are safe.",
            root.display()
        ),
    };
    if let Some(others) = atlas_work::status::session_note(cwd) {
        said = format!("{said}\n{others}");
    }
    Some(said)
}

/// Said to the person when the guard itself fails and the call goes through.
pub(super) const BROKEN: &str = "atlas guard: internal error, this call was not checked"; // i18n-ignore: hook protocol

/// What the guard says: a refusal, nothing, or [`BROKEN`].
pub(super) type Answer = Result<Option<String>, &'static str>;

/// Denial reason of a `PreToolUse` input: the TUI first, then the guard.
pub(super) fn pre_tool_use_denial(input: &Value, cwd: &Path) -> Answer {
    let tool_input = input.get("tool_input");
    let text = |key: &str| tool_input.and_then(|i| i.get(key)).and_then(Value::as_str);
    if input.get("tool_name").and_then(Value::as_str) == Some("Bash")
        && let Some(command) = text("command")
    {
        let run_dir = text("cwd").map_or_else(|| cwd.to_path_buf(), PathBuf::from);
        if let Some(reason) = block_reason(command, &run_dir) {
            return Ok(Some(reason));
        }
    }
    guard_denial(Harness::ClaudeCode, input, cwd)
}

/// The agent guard's refusal of this tool call. A bug in the guard must not lock the agent out of every tool: the call
/// goes through and the person is told (the registered command discards stderr).
pub(super) fn guard_denial(harness: Harness, input: &Value, cwd: &Path) -> Answer {
    catch_unwind(AssertUnwindSafe(|| refusal(harness, input, cwd))).map_err(|_| BROKEN)
}

fn refusal(harness: Harness, input: &Value, cwd: &Path) -> Option<String> {
    let (call, session) = if harness == Harness::Omp {
        let own = input.get("session_id").and_then(Value::as_str);
        let session = own.map(|id| guard::root_session(id, input.get("session_header")));
        (guard::from_omp(input)?, session)
    } else {
        let mut call = guard::from_hook(input)?;
        if let Call::Bash { cwd, .. } = &mut call {
            *cwd = input
                .get("tool_input")
                .and_then(|i| i.get("cwd"))
                .and_then(Value::as_str)
                .map(PathBuf::from);
        }
        (call, guard::hook_session(input).map(str::to_string))
    };
    let ctx = context(cwd, session.as_deref());
    let refusal = guard::decide(&call, &ctx);
    warn(&ctx);
    refusal.map(|r| r.message)
}

fn warn(ctx: &Ctx) {
    for warning in ctx.warnings() {
        eprintln!("{warning}");
    }
}

fn context(cwd: &Path, session: Option<&str>) -> Ctx {
    let env = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    Ctx::read(cwd, env, session)
}

/// git's `pre-push`: `Err` refuses the push, and so does anything that stops the guard from answering.
pub(super) fn pre_push(refs: &str) -> Result<(), String> {
    catch_unwind(|| {
        let cwd = std::env::current_dir().map_err(|e| format!("refused: {e}"))?;
        let ctx = context(&cwd, None);
        let refs = guard::parse_push_lines(refs);
        let refusal = guard::decide_push(&refs, &ctx, &|a, b| ctx.is_ancestor(a, b));
        warn(&ctx);
        match refusal {
            Some(r) => Err(r.message),
            None => Ok(()),
        }
    })
    .unwrap_or_else(|_| Err("refused: the pre-push guard failed".into())) // i18n-ignore: for the agent
}

const REASON_ATLAS_DEV: &str = "atlas dev is an interactive TUI: never start it from a shell. Use the atlas MCP tools (atlas_status, atlas_logs, atlas_restart, …) or `atlas dev status`. If it is not running, start it with the MCP tool `atlas_up`.";
const REASON_PKG_DEV: &str = "This project's dev script runs `atlas dev` (interactive TUI) — never start it from a shell. Use the atlas MCP tools or `atlas dev status` to inspect it, and start it with the MCP tool `atlas_up` if it is down.";

/// Block reason when `command` (run from `cwd`) would start the interactive stack.
/// Only commands inside an Atlas project (atlas.yaml in `cwd` or a parent) are judged.
pub fn block_reason(command: &str, cwd: &Path) -> Option<String> {
    let root = find_root(cwd)?;
    for raw in split_commands(command) {
        let segment = strip_env_assignments(raw.trim());
        if let Some(args) = atlas_dev_args(segment)
            && !has_safe_flag(args)
        {
            return Some(REASON_ATLAS_DEV.to_string());
        }
        if is_package_dev(segment) && dev_script_is_atlas_dev(&root) {
            return Some(REASON_PKG_DEV.to_string());
        }
    }
    None
}

/// Split on `&&`, `||`, `;` and newlines (a single `|` or `&` does not separate).
fn split_commands(command: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, bytes) = (0, command.as_bytes());
    let mut i = 0;
    while i < bytes.len() {
        let sep = match bytes[i] {
            b';' | b'\n' => 1,
            b'&' | b'|' if bytes.get(i + 1) == Some(&bytes[i]) => 2,
            _ => 0,
        };
        if sep > 0 {
            parts.push(&command[start..i]);
            i += sep;
            start = i;
        } else {
            i += 1;
        }
    }
    parts.push(&command[start..]);
    parts
}

/// Drop leading `VAR=value ` assignments (`\w+=\S*` each).
fn strip_env_assignments(mut s: &str) -> &str {
    loop {
        let Some(end) = s.find(char::is_whitespace) else {
            return s;
        };
        let word = &s[..end];
        let Some((name, _)) = word.split_once('=') else {
            return s;
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return s;
        }
        s = s[end..].trim_start();
    }
}

/// `atlas dev <args>` / `/path/to/atlas dev <args>` / `bunx|npx atlas dev <args>`:
/// the argument string after `dev`. `None` when the segment is not that command, or when
/// the arguments contain a lone `&` or `|` (a pipeline/background: not judged, as before).
fn atlas_dev_args(segment: &str) -> Option<&str> {
    let first = segment.split_whitespace().next()?;
    // `segment` is trimmed, so `first` is its literal prefix.
    let after_first = &segment[first.len()..];
    let after = if first == "atlas" || first.ends_with("/atlas") {
        after_first
    } else if matches!(first, "bunx" | "npx") {
        after_first.trim_start().strip_prefix("atlas")?
    } else {
        return None;
    };
    // `\s+dev` then end-of-string or whitespace + args free of `;&|`.
    let after = after.strip_prefix(char::is_whitespace)?.trim_start();
    let args = after.strip_prefix("dev")?;
    if args.is_empty() {
        return Some("");
    }
    (args.starts_with(char::is_whitespace) && !args.contains([';', '&', '|'])).then_some(args)
}

/// A subcommand (`status`, `stop`, `url`, `share`, `proxy`), or `--status`, `--ci`, `--headless` (also `--flag=…`), `-h`,
/// `--help`, never start the TUI.
fn has_safe_flag(args: &str) -> bool {
    if matches!(
        args.split_whitespace().next(),
        Some("status" | "stop" | "url" | "share" | "proxy")
    ) {
        return true;
    }
    args.split_whitespace().any(|t| {
        matches!(t, "--status" | "--ci" | "--headless" | "-h" | "--help")
            || ["--status=", "--ci=", "--headless="]
                .iter()
                .any(|p| t.starts_with(p))
    })
}

/// `bun|npm|pnpm|yarn [run] dev [...]`.
fn is_package_dev(segment: &str) -> bool {
    let mut it = segment.split_whitespace();
    if !matches!(it.next(), Some("bun" | "npm" | "pnpm" | "yarn")) {
        return false;
    }
    match it.next() {
        Some("dev") => true,
        Some("run") => it.next() == Some("dev"),
        _ => false,
    }
}

/// `package.json` `scripts.dev` is `atlas dev …`.
fn dev_script_is_atlas_dev(root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join("package.json")) else {
        return false;
    };
    let Ok(pkg) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    pkg.get("scripts")
        .and_then(|s| s.get("dev"))
        .and_then(Value::as_str)
        .is_some_and(|dev| {
            let mut it = dev.split_whitespace();
            it.next() == Some("atlas") && it.next() == Some("dev")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::hook::{Event, Harness, respond};
    use serde_json::json;

    struct Fixture {
        _tmp: tempfile::TempDir,
        proj: PathBuf,
        plain: PathBuf,
    }

    fn fixture(dev_script: Option<&str>) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (proj, plain) = (root.join("proj"), root.join("plain"));
        std::fs::create_dir_all(proj.join("a/b")).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(proj.join("atlas.yaml"), "name: demo\nservices: {}\n").unwrap();
        if let Some(d) = dev_script {
            std::fs::write(
                proj.join("package.json"),
                json!({ "scripts": { "dev": d } }).to_string(),
            )
            .unwrap();
        }
        Fixture {
            _tmp: tmp,
            proj,
            plain,
        }
    }

    fn pre(harness: Harness, command: &str, cwd: &Path) -> Option<Value> {
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "cwd": cwd,
        });
        respond(harness, Event::PreToolUse, &input.to_string())
            .map(|s| serde_json::from_str(&s).unwrap())
    }

    #[test]
    fn denies_interactive_atlas_dev_and_allows_the_rest_for_both_harnesses() {
        let f = fixture(Some("atlas dev"));
        let cases: &[(&str, bool, bool)] = &[
            // (command, in project, expect deny)
            ("atlas dev", true, true),
            ("cd x && atlas dev", true, true),
            ("FOO=1 BAR=2 atlas dev -d .", true, true),
            ("/Users/a/.atlas/bin/atlas dev", true, true),
            ("npx atlas dev", true, true),
            ("bunx atlas dev -d .", true, true),
            ("bun run dev", true, true),
            ("bun dev", true, true),
            ("pnpm dev", true, true),
            ("npm run dev", true, true),
            ("yarn dev", true, true),
            ("echo hi; atlas dev", true, true),
            ("echo hi\natlas dev", true, true),
            ("false || atlas dev", true, true),
            ("atlas dev --status", true, false),
            ("atlas dev status", true, false),
            ("atlas dev status --json", true, false),
            ("atlas dev url web", true, false),
            ("atlas dev proxy status", true, false),
            ("atlas dev web", true, true),
            ("atlas dev --ci", true, false),
            ("atlas dev --ci --timeout 5", true, false),
            ("atlas dev --headless", true, false),
            ("atlas dev --status=1", true, false),
            ("atlas dev -h", true, false),
            ("atlas dev --help", true, false),
            ("npx atlas dev --status", true, false),
            ("echo atlas dev is cool", true, false),
            ("atlas devx", true, false),
            ("atlas development", true, false),
            ("myatlas dev", true, false),
            ("atlas mcp", true, false),
            ("atlas dev | tee log", true, false),
            ("bun run build", true, false),
            ("bun run devx", true, false),
            ("npm test", true, false),
            ("ls", true, false),
            ("", true, false),
            // Outside an atlas project nothing is judged.
            ("atlas dev", false, false),
            ("bun run dev", false, false),
        ];
        for harness in [Harness::ClaudeCode, Harness::Codex] {
            for &(cmd, in_proj, deny) in cases {
                let cwd = if in_proj {
                    f.proj.join("a/b")
                } else {
                    f.plain.clone()
                };
                let got = pre(harness, cmd, &cwd);
                assert_eq!(got.is_some(), deny, "{harness:?} {cmd:?} in_proj={in_proj}");
                if let Some(v) = got {
                    let h = &v["hookSpecificOutput"];
                    assert_eq!(h["hookEventName"], "PreToolUse");
                    assert_eq!(h["permissionDecision"], "deny");
                    assert!(
                        h["permissionDecisionReason"]
                            .as_str()
                            .unwrap()
                            .contains("atlas")
                    );
                    assert_eq!(v.as_object().unwrap().len(), 1, "only hookSpecificOutput");
                }
            }
        }
    }

    #[test]
    fn package_dev_is_only_blocked_when_the_script_is_atlas_dev() {
        let plain_script = fixture(Some("vite"));
        assert!(pre(Harness::Codex, "bun run dev", &plain_script.proj).is_none());
        let none = fixture(None);
        assert!(pre(Harness::Codex, "pnpm dev", &none.proj).is_none());
        let ws = fixture(Some("  atlas   dev --timeout 9"));
        assert!(pre(Harness::ClaudeCode, "npm run dev", &ws.proj).is_some());
        // Reason differs: package-script vs direct.
        let v = pre(Harness::ClaudeCode, "npm run dev", &ws.proj).unwrap();
        assert!(
            v["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains("dev script")
        );
    }

    #[test]
    fn other_tools_and_missing_fields_are_ignored() {
        let f = fixture(Some("atlas dev"));
        let run = |v: Value| respond(Harness::ClaudeCode, Event::PreToolUse, &v.to_string());
        assert!(
            run(json!({"tool_name":"Edit","tool_input":{"command":"atlas dev"},"cwd":f.proj}))
                .is_none()
        );
        assert!(run(json!({"tool_name":"Bash","cwd":f.proj})).is_none());
        assert!(run(json!({"tool_name":"Bash","tool_input":null,"cwd":f.proj})).is_none());
        assert!(
            run(json!({"tool_name":"Bash","tool_input":{"command":42},"cwd":f.proj})).is_none()
        );
        assert!(run(json!({})).is_none());
        assert!(run(json!(null)).is_none());
        // tool_input.cwd wins over the session cwd (command runs elsewhere).
        let elsewhere = run(
            json!({"tool_name":"Bash","tool_input":{"command":"atlas dev","cwd":f.plain},"cwd":f.proj}),
        );
        assert!(elsewhere.is_none());
    }

    #[test]
    fn malformed_stdin_means_no_output() {
        for bad in ["", "   ", "not json", "{", "[1,2]"] {
            for e in [Event::SessionStart, Event::PreToolUse] {
                assert!(
                    respond(Harness::ClaudeCode, e, bad).is_none(),
                    "{bad:?} {e:?}"
                );
            }
        }
    }

    #[test]
    fn session_start_not_running_in_project_and_silent_outside() {
        let f = fixture(None);
        let input = |cwd: &Path| {
            json!({"hook_event_name":"SessionStart","source":"startup","cwd":cwd}).to_string()
        };
        for harness in [Harness::ClaudeCode, Harness::Codex] {
            let out = respond(harness, Event::SessionStart, &input(&f.proj.join("a"))).unwrap();
            let v: Value = serde_json::from_str(&out).unwrap();
            let h = &v["hookSpecificOutput"];
            assert_eq!(h["hookEventName"], "SessionStart");
            let ctx = h["additionalContext"].as_str().unwrap();
            assert!(ctx.contains("NOT running"), "{ctx}");
            assert!(ctx.contains(f.proj.to_str().unwrap()), "{ctx}");
            assert!(ctx.contains("Never run `atlas dev` yourself"));
            assert_eq!(v.as_object().unwrap().len(), 1);
            assert!(respond(harness, Event::SessionStart, &input(&f.plain)).is_none());
        }
    }

    #[test]
    fn session_start_reports_running_stack_and_truncates() {
        let f = fixture(None);
        let services: serde_json::Map<String, Value> = (0..40)
            .map(|i| {
                (
                    format!("svc{i:02}"),
                    json!({"state":"running","port":3000 + i,"health":null}),
                )
            })
            .collect();
        std::fs::create_dir_all(f.proj.join(".logs")).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        // Our own pid is alive, so the status file counts as a live run.
        std::fs::write(
            f.proj.join(".logs/.tui-status.json"),
            json!({"pid": std::process::id(), "updated_at": now, "services": services}).to_string(),
        )
        .unwrap();
        let out = respond(
            Harness::Codex,
            Event::SessionStart,
            &json!({"cwd": f.proj}).to_string(),
        )
        .unwrap();
        let ctx =
            serde_json::from_str::<Value>(&out).unwrap()["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .to_string();
        assert!(ctx.contains("atlas dev is RUNNING"), "{ctx}");
        assert!(ctx.contains("svc00"), "{ctx}");
        assert!(ctx.contains("more lines)"), "{ctx}");
        assert!(!ctx.contains("svc39"), "{ctx}");
    }

    #[test]
    fn split_and_assignment_helpers() {
        assert_eq!(
            split_commands("a && b || c; d\ne"),
            ["a ", " b ", " c", " d", "e"]
        );
        assert_eq!(split_commands("a | b & c"), ["a | b & c"]);
        assert_eq!(strip_env_assignments("A=1 B=x/y cmd arg"), "cmd arg");
        assert_eq!(strip_env_assignments("cmd A=1"), "cmd A=1");
        assert_eq!(strip_env_assignments("=1 cmd"), "=1 cmd");
        assert_eq!(strip_env_assignments("A-B=1 cmd"), "A-B=1 cmd");
    }
}
