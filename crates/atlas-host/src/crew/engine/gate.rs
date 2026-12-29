//! The gate in front of an engine that cannot ask (R16, #713): what hostd gives `codex exec` and `opencode run` so
//! that each tool call they make is decided by `approval::decide` before it runs, as omp's extension and claude's
//! permission-prompt tool already do for theirs.
//!
//! One description, rendered per engine like [`super::launch::McpServer`]:
//!
//! * codex: `-c` overrides of one run. A `PreToolUse` command hook (`atlas crew gate codex`) asks hostd and exits 2 to
//!   block; a `UserPromptSubmit` hook tells hostd the hooks run at all. codex fails open when a hook does not run
//!   (measured: a missing command, exit 1, a timeout, a reply that is not JSON), so the gate itself exits 2 on every
//!   error of its own and hostd checks the rest ([`crate::crew::approval`] `gate_*`: readiness and a tally).
//!   Hosted web search and sub-agents are switched off, because their calls never reach a hook.
//! * opencode: a plugin hostd writes beside the omp extension, loaded through the inline config. It decides in
//!   `tool.execute.before` and turns the permission floor (`ask` for everything, which `opencode run` rejects when
//!   nobody answers) into an allow only for a call it let through, so a plugin that does not load, or crashes, ends
//!   in refused calls and never in run ones.
//!
//! What the two share is hostd's side: [`normalized`] gives the call the names `classify` and the policy know, and
//! [`inert`] names the tools that change nothing outside the agent.

use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::agents::hook_server::CREWMATE_DECISION_WAIT;

/// How long a `PreToolUse` hook may run: hostd's own wait (30 minutes) and 90 s more, so the innermost wait, hostd's,
/// ends first and says why (codex's own limit would *allow* the call).
pub(crate) const HOOK_TIMEOUT: Duration =
    Duration::from_secs(CREWMATE_DECISION_WAIT.as_secs() + 90);
/// How long the readiness hook may run.
const READY_TIMEOUT: Duration = Duration::from_secs(30);

/// Test seam: what runs as `atlas crew gate <engine>` (a test binary is not `atlas`).
#[cfg(test)]
pub(crate) static TEST_GATE_COMMAND: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

/// `'<this executable>' crew gate <kind>`: the command of every hook, quoted for the shell codex runs it in.
pub(crate) fn command(kind: &str) -> String {
    #[cfg(test)]
    if let Some(over) = TEST_GATE_COMMAND.get() {
        return over;
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "atlas".into());
    format!("{} crew gate {kind}", shell_quote(installed_path(&exe)))
}

/// Where the running executable is installed: Linux reports `<path> (deleted)` once an update replaced the file, and the
/// new binary is at `<path>`. A hook command naming the deleted path does not exist, and codex lets a call run when its hook
/// cannot start (L1 of the review of #962).
fn installed_path(exe: &str) -> &str {
    exe.strip_suffix(" (deleted)").unwrap_or(exe)
}

/// `s` as one word of a POSIX shell line.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A TOML basic string (a JSON string is one).
fn toml_str(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

/// Whether hostd checks the engine's stream against what its gate decided. Always, except in a unit test whose fake engine
/// has no hook to run: a test that exercises the gate sets [`TEST_GATE_COMMAND`], and only then is the check on.
pub(crate) fn tripwire_armed() -> bool {
    #[cfg(test)]
    return TEST_GATE_COMMAND.get().is_some();
    #[cfg(not(test))]
    true
}

/// The environment an isolated codex turn gets so the shell it starts for a command reads none of the crewmate's own init files
/// (Q1 of the last review of #962): zsh reads `$ZDOTDIR/.zshenv` on every start, login or not, and `ZDOTDIR` names a directory
/// only root can put files in. (bash reads `~/.bashrc` only when interactive, and `allow_login_shell=false` keeps it from
/// reading the profile files.)
pub(crate) const CODEX_SHELL_ENV: [(&str, &str); 1] = [("ZDOTDIR", "/var/empty")];

/// The `-c` overrides a codex run gets.
pub(crate) fn codex_overrides(kind: &str) -> Vec<String> {
    let cmd = toml_str(&command(kind));
    let hook = |timeout: Duration| {
        format!(
            "{{type=\"command\",command={cmd},timeout={}}}",
            timeout.as_secs()
        )
    };
    let mut v = vec![];
    for kv in [
        // Hooks on, whatever a project or the crewmate's own file says (measured: `-c` wins over both).
        "features.hooks=true".to_string(),
        // The two tools no hook sees: removed (measured: gone from the tools the model is sent).
        "web_search=\"disabled\"".to_string(),
        "features.multi_agent=false".to_string(),
        // No process that keeps its stdin open (M3 of #1110): `write_stdin` types into a process an earlier call started and
        // codex hooks it never, nor does its stream show an item for it, so a call through it would be invisible to hostd. With
        // TTY sessions off, `exec_command` refuses `tty=true` and every other command's stdin is closed, so `write_stdin`
        // fails with "stdin is closed for this session" (measured on 0.172.0 and 0.177.1). A crewmate is headless: nothing
        // needs an interactive terminal program.
        "features.unified_exec_tty=false".to_string(),
        // No shell snapshot (O3 of the final review): codex writes `shell_snapshots/<id>.sh` where the crewmate can write and
        // sources it in every command it runs, so a function planted there could redefine an approved command.
        "features.shell_snapshot=false".to_string(),
        // No login shell: `<shell> -c <command>` reads no profile (`/etc/profile`, `~/.bash_profile`, `~/.zprofile`), where the
        // crewmate could redefine an approved command (P4 of the re-review; measured on 0.175 that the stream then reports `-c`).
        "allow_login_shell=false".to_string(),
        format!(
            "hooks.UserPromptSubmit=[{{hooks=[{}]}}]",
            hook(READY_TIMEOUT)
        ),
        format!(
            "hooks.PreToolUse=[{{matcher=\"*\",hooks=[{}]}}]",
            hook(HOOK_TIMEOUT)
        ),
    ] {
        v.push("-c".to_string());
        v.push(kv);
    }
    v
}

/// The name a plugin is registered as, and the folder of its files in the crewmate's runtime directory.
pub(crate) const OPENCODE_PLUGIN_DIR: &str = "opencode-atlas";

/// What opencode's inline config gets from the gate: the plugin, and a permission floor of `ask` for everything with
/// Code Mode (`execute`) denied, so every tool call is a direct one that the plugin sees. `plugin_dir` is where
/// [`write_opencode_plugin`] wrote the plugin.
pub(crate) fn opencode_config(plugin_dir: &std::path::Path) -> Value {
    json!({
        "plugins": [{ "package": plugin_dir.to_string_lossy() }],
        "permissions": [
            { "action": "*", "resource": "*", "effect": "ask" },
            { "action": "execute", "resource": "*", "effect": "deny" },
        ],
    })
}

/// How the plugin reaches hostd: where it is now, and the same request again while it is away.
fn opencode_transport() -> String {
    format!(
        r#"import {{ readFileSync }} from "node:fs";

const ENDPOINT = process.env.ATLAS_HOOK_ENDPOINT || "";

// A turn that outlives hostd has a file that says where hostd is now, read for every try.
function where() {{
  let port = process.env.ATLAS_HOOK_PORT;
  let token = process.env.ATLAS_HOOK_TOKEN;
  try {{
    const file = ENDPOINT ? readFileSync(ENDPOINT, "utf8") : "";
    port = /^ATLAS_HOOK_PORT=(.+)$/m.exec(file)?.[1].trim() || port;
    token = /^ATLAS_HOOK_TOKEN=(.+)$/m.exec(file)?.[1].trim() || token;
  }} catch (_) {{}}
  return {{ port, token }};
}}

// A restart of hostd is not a refusal: the same request is made again until hostd is back.
async function post(path, body, waitMs) {{
  const until = Date.now() + {away_ms};
  for (;;) {{
    const {{ port, token }} = where();
    try {{
      return await fetch(`http://127.0.0.1:${{port}}${{path}}`, {{
        method: "POST",
        headers: {{ "Content-Type": "application/json", "x-atlas-hook-token": token }},
        body,
        signal: AbortSignal.timeout(waitMs),
      }});
    }} catch (e) {{
      if (!ENDPOINT || (e && e.name === "TimeoutError") || Date.now() >= until) throw e;
    }}
    await new Promise((done) => setTimeout(done, 250));
  }}
}}

"#,
        away_ms = crate::crew::mcp::HOSTD_AWAY.as_millis(),
    )
}

/// The opencode plugin: dependency-free, one file. See the module docs for what it does and why it fails closed.
pub(crate) fn opencode_plugin_source() -> String {
    format!(
        r#"// Atlas hostd gate for opencode: generated, do not edit.
// FAIL-CLOSED: a call runs only after hostd answered "allow"; every other end blocks it and says which.

{transport}const WAIT_MS = {wait_ms};

async function ask(tool, input, session) {{
  const {{ port, token }} = where();
  const pane = process.env.ATLAS_PANE_KEY;
  if (!port || !token || !pane) return {{ allow: false, reason: "hostd's gate has no endpoint (not started by hostd)" }};
  try {{
    const body = JSON.stringify({{ pane_key: pane, turn: process.env.ATLAS_TURN_SECRET || "", payload: {{ tool_name: tool, tool_input: input, session_id: session }} }});
    const resp = await post("/hook/opencode/decision", body, WAIT_MS);
    if (!resp.ok) return {{ allow: false, reason: `the approval request failed: hostd answered ${{resp.status}}` }};
    const data = await resp.json();
    if (data && data.decision === "allow") return {{ allow: true }};
    const reason = data && typeof data.message === "string" && data.message
      ? data.message
      : data && data.decision === "deny"
        ? "the owner denied this tool call"
        : "nobody answered the approval request in time";
    return {{ allow: false, reason }};
  }} catch (e) {{
    return {{ allow: false, reason: e && e.name === "TimeoutError"
      ? "nobody answered the approval request in time"
      : `the approval request failed: ${{e && e.message}}` }};
  }}
}}

async function ready() {{
  const {{ port, token }} = where();
  const pane = process.env.ATLAS_PANE_KEY;
  const id = process.env.ATLAS_CREWMATE_ID;
  if (!port || !token || !pane || !id) return;
  try {{
    const body = JSON.stringify({{ pane_key: pane, nonce: process.env.ATLAS_GATE_NONCE || "" }});
    await post(`/crew/${{id}}/gate_ready`, body, 10000);
  }} catch (_) {{}}
}}

export default {{
  id: "atlas-gate",
  async setup(ctx) {{
    // The calls hostd let through and have not ended: a permission check that has no call id of its own (an edit's)
    // belongs to one of them.
    const allowed = new Set();
    const inflight = new Map();
    const bump = (session, by) => inflight.set(session, Math.max(0, (inflight.get(session) || 0) + by));
    await ctx.tool.hook("execute.before", async (event) => {{
      const r = await ask(event.tool, event.input, event.sessionID);
      if (!r.allow) throw new Error(r.reason);
      allowed.add(event.id);
      bump(event.sessionID, 1);
    }});
    await ctx.tool.hook("execute.after", async (event) => {{
      allowed.delete(event.id);
      bump(event.sessionID, -1);
    }});
    await ctx.permission.hook("evaluate", async (event) => {{
      const id = event.source && event.source.id;
      // A check with no call id of its own (an edit's) belongs to the one call in flight in its session: with several
      // in flight it cannot be told which, and nothing decided it (L3 of the review).
      const decided = id ? allowed.has(id) : (inflight.get(event.sessionID) || 0) === 1;
      if (decided) {{
        event.effect = "allow";
      }} else {{
        event.effect = "deny";
        event.message = "hostd did not decide this call";
      }}
    }});
    await ready();
  }},
}};
"#,
        wait_ms = (CREWMATE_DECISION_WAIT + Duration::from_secs(60)).as_millis(),
        transport = opencode_transport(),
    )
}

/// Write the plugin into `<crewmate_dir>/opencode-atlas/` (`index.js`, and a `package.json` that makes it a module) and
/// return the folder.
pub(crate) fn write_opencode_plugin(
    crewmate_dir: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let dir = crewmate_dir.join(OPENCODE_PLUGIN_DIR);
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::create_dir_all(&dir).map_err(|e| format!("opencode plugin dir: {e}"))?;
    for (name, body) in [
        ("index.js", opencode_plugin_source()),
        (
            "package.json",
            json!({"name": "atlas-gate", "private": true, "type": "module"}).to_string(),
        ),
    ] {
        // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
        std::fs::write(dir.join(name), body).map_err(|e| format!("opencode plugin {name}: {e}"))?;
    }
    Ok(dir)
}

// ── what hostd makes of a gated engine's call ────────────────────────────────

/// The tools that change nothing outside the agent: plans, goals, a question to the user, a listing of MCP resources.
/// In `ask` they would cost a card each. [`crate::crew::approval`] never lets a mode hold them (a rail, a policy rule
/// and a `deny` still can).
const INERT: &[&str] = &[
    "update_plan",
    "get_goal",
    "create_goal",
    "update_goal",
    "request_user_input",
    "list_mcp_resources",
    "list_mcp_resource_templates",
    "question",
];

/// Whether `tool` of a gated engine is one of [`INERT`].
pub(crate) fn inert(tool: &str) -> bool {
    INERT.contains(&tool)
}

/// The call as `classify` and the policy read it: the shell is `Bash` whatever the engine calls it, and a patch is
/// `apply_patch` with its text as `input` (where `paths_of` reads the files it names), so `edits` mode and the
/// protected-path rail see the same thing for every engine. Anything else is as reported.
pub(crate) fn normalized(tool: &str, input: &Value) -> (String, Value) {
    match tool {
        "shell" => ("Bash".into(), input.clone()),
        "patch" | "apply_patch" => {
            let text = input["command"]
                .as_str()
                .or_else(|| input["patchText"].as_str())
                .or_else(|| input["input"].as_str());
            match text {
                Some(t) => ("apply_patch".into(), json!({"input": t})),
                None => ("apply_patch".into(), input.clone()),
            }
        }
        "Bash" => match input["command"].as_str().and_then(lone_patch) {
            Some(patch) => ("apply_patch".into(), json!({"input": patch})),
            None => ("Bash".into(), input.clone()),
        },
        _ => (tool.to_string(), input.clone()),
    }
}

/// What the tripwire compares between a call hostd allowed and a call the engine's stream says ran (M1 of the review of
/// #962): the shell by its command (whitespace collapsed), a patch by the files it names, an MCP call by its tool and its arguments. `tool` and `input`
/// are the call as [`normalized`] reads it (the hook's) or as the stream reports it. `None` for a call the stream never
/// reports (an inert tool, `view_image`), which must not pay for one that does run.
pub(crate) fn fingerprint(tool: &str, input: &Value) -> Option<String> {
    let (tool, input) = normalized(tool, input);
    match tool.as_str() {
        "Bash" => {
            let cmd = input["command"]
                .as_str()
                .or_else(|| input["cmd"].as_str())?;
            Some(format!(
                "Bash:{}",
                cmd.split_whitespace().collect::<Vec<_>>().join(" ")
            ))
        }
        // A patch by the files it touches (N4 of the second review): the hook has the patch text (paths as written), the stream
        // the changes (absolute paths); `approval::State::gate_seen` matches the two spellings.
        "apply_patch" => {
            if let Some(changes) = input["changes"].as_array() {
                let mut files: Vec<&str> =
                    changes.iter().filter_map(|c| c["path"].as_str()).collect();
                files.sort_unstable();
                return Some(format!("apply_patch@stream:{}", files.join("\0")));
            }
            let text = input["input"]
                .as_str()
                .or_else(|| input["command"].as_str())
                .unwrap_or_default();
            let mut files: Vec<&str> = text
                .lines()
                .filter_map(|l| {
                    [
                        "*** Add File: ",
                        "*** Update File: ",
                        "*** Delete File: ",
                        "*** Move to: ",
                    ]
                    .iter()
                    .find_map(|h| l.strip_prefix(h))
                })
                .map(str::trim)
                .collect();
            files.sort_unstable();
            Some(format!("apply_patch:{}", files.join("\0")))
        }
        // An MCP call by its tool and its arguments (M1 of #1110): a call whose arguments differ between what the hook was
        // asked about and what the stream says ran is not the call the gate decided. A digest, not the arguments: they can
        // hold a file's worth of text and a secret, and the tally lives in memory for the turn only.
        t if t.starts_with("mcp") || t.contains("__") => {
            let mut canon = String::new();
            canonical_json(&input, &mut canon);
            Some(format!(
                "mcp:{t}:{}",
                hex::encode(Sha256::digest(canon.as_bytes()))
            ))
        }
        _ => None,
    }
}

/// `v` as JSON that does not depend on how it was spelled: keys sorted, an absent or null object is `{}`, and a number that is
/// a whole one has no fraction (codex's stream reports an argument written `1.0` as `1.0` and its hook as `1`: measured on
/// 0.172.0).
fn canonical_json(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("{}"),
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                canonical_value(&m[k], out);
            }
            out.push('}');
        }
        other => canonical_value(other, out),
    }
}

/// [`canonical_json`] below the top level, where null is null.
fn canonical_value(v: &Value, out: &mut String) {
    match v {
        Value::Object(_) => canonical_json(v, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_value(x, out);
            }
            out.push(']');
        }
        Value::Number(n) => match n.as_f64() {
            // 2^53: every whole float below it is an integer an `i64` holds exactly.
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => {
                out.push_str(&(f as i64).to_string());
            }
            _ => out.push_str(&n.to_string()),
        },
        other => out.push_str(&other.to_string()),
    }
}

/// The patch of a command that is nothing but `apply_patch <<'EOF' ... EOF`: how codex's shell gives it a patch.
/// Anything chained after the heredoc, or before the program, is not a lone patch and stays a shell command.
fn lone_patch(cmd: &str) -> Option<&str> {
    let cmd = cmd.trim();
    let rest = cmd.strip_prefix("apply_patch")?;
    let (first, body) = rest.split_once('\n')?;
    let marker = first.trim().strip_prefix("<<")?.trim_start_matches('-');
    let marker = marker.trim_matches(|c| c == '\'' || c == '"');
    if marker.is_empty() || marker.contains(char::is_whitespace) {
        return None;
    }
    let (patch, tail) = body.rsplit_once('\n').map_or((body, ""), |(p, t)| (p, t));
    // The heredoc ends at its marker, which is the last line; nothing may follow it.
    (tail.trim() == marker && !patch.lines().any(|l| l.trim() == marker)).then_some(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hook_command_names_the_installed_path_after_an_update_replaced_the_binary() {
        assert_eq!(
            installed_path("/usr/local/lib/atlas-crew/atlas (deleted)"),
            "/usr/local/lib/atlas-crew/atlas"
        );
        assert_eq!(
            installed_path("/usr/local/lib/atlas-crew/atlas"),
            "/usr/local/lib/atlas-crew/atlas"
        );
    }

    #[test]
    fn a_lone_apply_patch_heredoc_is_a_patch_and_anything_else_stays_a_shell_command() {
        let patch = "*** Begin Patch\n*** Add File: a.txt\n+hi\n*** End Patch";
        for cmd in [
            format!("apply_patch <<'EOF'\n{patch}\nEOF"),
            format!("apply_patch <<EOF\n{patch}\nEOF\n"),
            format!("apply_patch <<\"PATCH\"\n{patch}\nPATCH"),
        ] {
            let (tool, input) = normalized("Bash", &json!({"command": cmd}));
            assert_eq!(tool, "apply_patch", "{cmd}");
            assert_eq!(input["input"], patch, "{cmd}");
        }
        for cmd in [
            // something chained after it: the rest runs too
            format!("apply_patch <<'EOF'\n{patch}\nEOF\nrm -rf x"),
            // something before it
            format!("cd x && apply_patch <<'EOF'\n{patch}\nEOF"),
            // the marker appears inside: the heredoc ends early and the tail is a command
            "apply_patch <<'EOF'\nx\nEOF\nrm -rf x\nEOF".to_string(),
            "apply_patch".to_string(),
            "ls".to_string(),
        ] {
            let (tool, input) = normalized("Bash", &json!({"command": cmd}));
            assert_eq!(tool, "Bash", "{cmd}");
            assert_eq!(input["command"], cmd);
        }
    }

    #[test]
    fn each_engines_names_become_the_ones_policy_rules_are_written_for() {
        assert_eq!(normalized("shell", &json!({"command": "ls"})).0, "Bash");
        let (t, i) = normalized(
            "apply_patch",
            &json!({"command": "*** Begin Patch\n*** End Patch"}),
        );
        assert_eq!(
            (t.as_str(), i["input"].as_str()),
            ("apply_patch", Some("*** Begin Patch\n*** End Patch"))
        );
        assert_eq!(
            normalized("mcp__atlas__capture", &json!({"a": 1})).0,
            "mcp__atlas__capture"
        );
        assert_eq!(normalized("write", &json!({"path": "a"})).0, "write");
    }

    #[test]
    fn the_inert_tools_are_state_only_and_never_a_shell_a_write_or_an_mcp_tool() {
        for t in ["update_plan", "get_goal", "question", "request_user_input"] {
            assert!(inert(t), "{t}");
        }
        for t in [
            "Bash",
            "shell",
            "apply_patch",
            "write",
            "edit",
            "view_image",
            "web_search",
            "mcp__atlas__delegate",
        ] {
            assert!(!inert(t), "{t}");
        }
    }

    // The shape codex parses (measured on 0.172.0): a TOML array of tables inline, `timeout` in seconds, the hook command
    // as one string. A path with a space or a quote must survive the shell.
    #[test]
    fn the_codex_overrides_name_both_hooks_with_a_timeout_that_outlives_hostds_wait() {
        let v = codex_overrides("codex");
        let flags: Vec<&str> = v
            .iter()
            .filter(|s| *s == "-c")
            .map(|s| s.as_str())
            .collect();
        assert_eq!(flags.len(), 8);
        let all = v.join("\n");
        assert!(all.contains("features.hooks=true"), "{all}");
        assert!(all.contains("web_search=\"disabled\""), "{all}");
        assert!(all.contains("features.multi_agent=false"), "{all}");
        assert!(all.contains("features.shell_snapshot=false"), "{all}");
        assert!(all.contains("features.unified_exec_tty=false"), "{all}");
        assert!(
            all.contains(&format!(
                "timeout={}",
                CREWMATE_DECISION_WAIT.as_secs() + 90
            )),
            "{all}"
        );
        assert!(
            all.contains("hooks.PreToolUse=[{matcher=\"*\",hooks=[{type=\"command\",command="),
            "{all}"
        );
        assert!(
            all.contains("hooks.UserPromptSubmit=[{hooks=[{type=\"command\",command="),
            "{all}"
        );
        assert!(all.contains("crew gate codex"), "{all}");
    }

    // M1 of #1110: the fingerprint of an MCP call carries its arguments by value, so two spellings of the same call agree and
    // any difference of value, depth or tool does not.
    #[test]
    fn an_mcp_fingerprint_is_the_tool_and_the_arguments_by_value() {
        let fp = |tool: &str, args: Value| fingerprint(tool, &args).unwrap();
        let base = fp(
            "mcp__s__t",
            json!({"b": 2, "a": {"z": 1, "y": [1, 2.5, "x"]}}),
        );
        let respelled: Value =
            serde_json::from_str(r#"{"a": {"y": [1.0, 2.5, "x"], "z": 1}, "b": 2.0}"#).unwrap();
        assert_eq!(base, fp("mcp__s__t", respelled));
        for other in [
            json!({"b": 2, "a": {"z": 1, "y": [1, 2.5, "y"]}}),
            json!({"b": 3, "a": {"z": 1, "y": [1, 2.5, "x"]}}),
            json!({"b": 2, "a": {"z": 1, "y": [2.5, 1, "x"]}}),
            json!({"b": 2, "a": {"z": 1, "y": [1, 2.5, "x"]}, "extra": null}),
            json!({"b": "2", "a": {"z": 1, "y": [1, 2.5, "x"]}}),
        ] {
            assert_ne!(base, fp("mcp__s__t", other.clone()), "{other}");
        }
        assert_ne!(
            base,
            fp(
                "mcp__s__u",
                json!({"b": 2, "a": {"z": 1, "y": [1, 2.5, "x"]}})
            )
        );
        // No arguments: absent, null and `{}` are one call; a fractional or huge number is not rounded into another.
        assert_eq!(fp("mcp__s__t", json!(null)), fp("mcp__s__t", json!({})));
        assert_ne!(
            fp("mcp__s__t", json!({"n": 1.5})),
            fp("mcp__s__t", json!({"n": 1}))
        );
        assert_ne!(
            fp("mcp__s__t", json!({"n": 9007199254740993u64})),
            fp("mcp__s__t", json!({"n": 9007199254740992u64}))
        );
        // The arguments of a call are never in the key: a secret or a file's text does not sit in the tally.
        assert!(!fp("mcp__s__t", json!({"token": "hunter2"})).contains("hunter2"));
    }

    #[test]
    fn the_shell_quoting_of_the_atlas_path_survives_a_space_and_a_quote() {
        assert_eq!(shell_quote("/usr/bin/atlas"), "'/usr/bin/atlas'");
        assert_eq!(shell_quote("/a b/it's"), "'/a b/it'\\''s'");
    }

    #[test]
    fn the_opencode_config_is_a_fail_closed_floor_with_code_mode_denied() {
        let c = opencode_config(std::path::Path::new("/run/x/opencode-atlas"));
        assert_eq!(c["plugins"][0]["package"], "/run/x/opencode-atlas");
        assert_eq!(c["permissions"][0]["effect"], "ask");
        assert_eq!(c["permissions"][1]["action"], "execute");
        assert_eq!(c["permissions"][1]["effect"], "deny");
    }
}
