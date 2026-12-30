//! Each harness describes a tool call in its own JSON; these turn them into a [`Call`], or `None` for a tool the guard
//! has no opinion on (reads, searches, MCP…).

use std::io::Read as _;
use std::path::PathBuf;

use serde_json::{Map, Value};

use super::{Call, Lang};

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str().filter(|s| !s.is_empty())
}

/// `*** Add|Update|Delete File: p` and `*** Move to: p` lines of a Codex `apply_patch` body.
fn patch_paths(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| {
            let l = l.strip_prefix("*** ")?;
            ["Add File: ", "Update File: ", "Delete File: ", "Move to: "]
                .iter()
                .find_map(|p| l.strip_prefix(p))
        })
        .map(|p| p.trim().to_string())
        .collect()
}

/// `PreToolUse` payload of Claude Code (`Write`, `Edit`, `MultiEdit`, `NotebookEdit`, `Bash`, `PowerShell`, `Monitor`)
/// and Codex (`Bash`, `apply_patch`): `{ session_id, tool_name, tool_input, cwd }`
/// (<https://code.claude.com/docs/en/hooks>, <https://developers.openai.com/codex/hooks>).
pub fn from_hook(payload: &Value) -> Option<Call> {
    let input = payload.get("tool_input")?;
    match payload.get("tool_name")?.as_str()? {
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
            let path = str_of(input, "file_path").or_else(|| str_of(input, "notebook_path"))?;
            Some(Call::Write {
                paths: vec![path.to_string()],
            })
        }
        "apply_patch" => Some(Call::Write {
            paths: patch_paths(str_of(input, "command")?),
        }),
        "Bash" | "PowerShell" | "Monitor" => Some(Call::Bash {
            command: str_of(input, "command")?.to_string(),
            cwd: None,
        }),
        _ => None,
    }
}

/// The agent session a hook payload belongs to. A subagent's calls carry the parent's (Claude Code and Codex), so a
/// session and its subagents own worktrees together.
pub fn hook_session(payload: &Value) -> Option<&str> {
    str_of(payload, "session_id")
}

const CHAIN_LIMIT: usize = 8;

/// The header entry of an omp session file (after the padded title line): only the start of the file is read.
fn session_header(file: &str) -> Option<Value> {
    let mut buf = vec![0; 16 * 1024];
    let n = std::fs::File::open(file).ok()?.read(&mut buf).ok()?;
    for line in String::from_utf8_lossy(&buf[..n]).split('\n').take(3) {
        let entry: Value = serde_json::from_str(line).ok()?;
        if entry.get("type").and_then(Value::as_str) == Some("session") {
            return Some(entry);
        }
    }
    None
}

/// The session that owns the worktrees an omp agent creates: its own, or for a `task` subagent the root session of the
/// chain (`parentSession` followed only while `forkTrigger` is `task`). Anything unreadable leaves the session's own id.
pub fn root_session(own: &str, header: Option<&Value>) -> String {
    let mut id = own.to_string();
    let mut header = header.cloned();
    let mut depth = 0;
    while let Some(h) = header.filter(|h| str_of(h, "forkTrigger") == Some("task")) {
        let parent = str_of(&h, "parentSession").and_then(session_header);
        let Some(next) = parent
            .as_ref()
            .and_then(|p| str_of(p, "id"))
            .filter(|_| depth < CHAIN_LIMIT)
        else {
            return own.to_string();
        };
        id = next.to_string();
        header = parent;
        depth += 1;
    }
    id
}

fn has_scheme(p: &str) -> bool {
    p.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

/// How omp's file tools read a path argument. `None`: not a file of a checkout (`local://…`, `ssh://…`).
fn omp_path(raw: &str) -> Option<String> {
    let mut p = raw;
    if let Some(rest) = p.strip_prefix(':')
        && (rest.starts_with(['/', '\\', '~'])
            || rest.starts_with("./")
            || rest.starts_with("../")
            || rest.get(1..2) == Some(":"))
    {
        p = rest;
    }
    if let Some(rest) = p.strip_prefix('@')
        && (rest.starts_with('/') || rest == "~" || rest.starts_with("~/"))
    {
        p = rest;
    }
    if p.get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
    {
        return Some(p[7..].to_string());
    }
    (!has_scheme(p)).then(|| p.to_string())
}

/// A sloppy `@@:open` header's path as omp reads it: JSON-quoted or bare.
fn header_path(rest: &str) -> Option<String> {
    let p = rest.trim();
    let all = p
        .split_whitespace()
        .last()
        .is_some_and(|w| w.eq_ignore_ascii_case("all"));
    if all {
        return None;
    }
    if !p.starts_with('"') {
        return (!p.is_empty()).then(|| p.to_string());
    }
    serde_json::from_str::<String>(p)
        .ok()
        .filter(|s| !s.is_empty())
}

/// `*** <Op> File:` / `*** Move to:` lines of a patch dialect, and the path after them.
fn patch_header(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches([' ', '\t']).strip_prefix("***")?;
    let rest = rest
        .strip_prefix([' ', '\t'])?
        .trim_start_matches([' ', '\t']);
    [
        "edit file:",
        "add file:",
        "update file:",
        "delete file:",
        "move to:",
    ]
    .iter()
    .find(|h| {
        rest.get(..h.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(h))
    })
    .map(|h| &rest[h.len()..])
}

/// The files named inside an `edit` call's `input`, by the dialect omp detects: only the headers of that dialect count,
/// so a body that quotes another dialect's header is text. `None`: at least one file cannot be read.
fn edit_input_paths(text: &str) -> Option<Vec<String>> {
    const OPEN: &str = "@@:open";
    let lines = || text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    let opens = |l: &str| l == OPEN || l.strip_prefix(OPEN).is_some_and(|r| r.starts_with(' '));
    let first = lines().find(|l| !l.trim_matches([' ', '\t']).is_empty());
    let mut patch_lines = lines()
        .map(str::trim_start)
        .filter(|l| !l.is_empty() && !l.starts_with("<<"))
        .skip_while(|l| l.starts_with("*** Begin Patch"));
    let found: Vec<Option<String>> = if first.is_some_and(opens) {
        // A header starts at column zero; `\@@:open` is a literal row.
        lines()
            .filter(|l| opens(l))
            .map(|l| header_path(&l[OPEN.len()..]))
            .collect()
    } else if patch_lines
        .next()
        .is_some_and(|l| patch_header(l).is_some() && !l.to_ascii_lowercase().contains("move to:"))
    {
        lines()
            .filter_map(patch_header)
            .map(|p| Some(p.trim().to_string()).filter(|p| !p.is_empty()))
            .collect()
    } else if text.starts_with("# ") {
        // `magic` mode: a `# path` line opens each file, unless it sits in a code fence.
        let mut fenced = false;
        let mut found = Vec::new();
        for line in text.split('\n') {
            if line.starts_with("```") {
                fenced = !fenced;
            } else if !fenced && let Some(p) = line.strip_prefix("# ") {
                found.push(Some(p.trim().to_string()).filter(|p| !p.is_empty()));
            }
        }
        found
    } else {
        // Hashline: `[path#TAG]` sections, and `MV dest` inside one.
        let section = |l: &str| {
            let (path, tag) = l.strip_prefix('[')?.split_once(']')?.0.rsplit_once('#')?;
            (!path.is_empty() && tag.len() == 4 && tag.bytes().all(|c| c.is_ascii_hexdigit()))
                .then(|| Some(path.to_string()))
        };
        let mut found: Vec<Option<String>> = lines().filter_map(section).collect();
        if !found.is_empty() {
            found.extend(lines().filter_map(|l| {
                let dest = l.strip_prefix("MV")?;
                let dest = dest.strip_prefix([' ', '\t'])?.trim_matches([' ', '\t']);
                let dest = dest
                    .strip_prefix('"')
                    .and_then(|d| d.strip_suffix('"'))
                    .unwrap_or(dest);
                (!dest.is_empty()).then(|| Some(dest.to_string()))
            }));
        }
        found
    };
    if found.is_empty() {
        return None;
    }
    found.into_iter().collect()
}

/// The files an `lsp` call changes: `rename` and `rename_file` apply unless told not to, `code_actions` only when told.
pub(super) fn lsp_writes(input: &Map<String, Value>) -> Vec<String> {
    let text = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let apply = input.get("apply");
    let said = |v: bool| {
        apply.is_some_and(|a| {
            a.as_bool() == Some(v) || a.as_str() == Some(if v { "true" } else { "false" })
        })
    };
    let action = text("action").unwrap_or_default();
    let writes = match action {
        "rename" | "rename_file" => !said(false),
        "code_actions" => said(true),
        _ => false,
    };
    if !writes {
        return Vec::new();
    }
    let file = text("file").filter(|f| *f != "*").unwrap_or(".");
    let mut paths = vec![file.to_string()];
    if action == "rename_file"
        && let Some(to) = text("new_name")
    {
        paths.push(to.to_string());
    }
    paths
}

/// The files an `ast_edit` call rewrites (`paths`; omp also splits an entry on `;`).
pub(super) fn ast_edit_writes(input: &Map<String, Value>) -> Vec<String> {
    let entries: Vec<&Value> = match input.get("paths") {
        Some(Value::Array(a)) => a.iter().collect(),
        other => [other, input.get("path")].into_iter().flatten().collect(),
    };
    entries
        .into_iter()
        .filter_map(Value::as_str)
        .flat_map(|p| p.split(';'))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

fn writes(paths: &[String]) -> Option<Call> {
    (!paths.is_empty()).then(|| Call::Write {
        paths: paths.iter().filter_map(|p| omp_path(p)).collect(),
    })
}

fn shell_word(w: &str) -> String {
    if !w.is_empty()
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./~-".contains(c))
    {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', r"'\''"))
    }
}

/// omp `tool_call` event (`toolName`, `input`).
pub fn from_omp(event: &Value) -> Option<Call> {
    let empty = Value::Null;
    let input = event.get("input").unwrap_or(&empty);
    let map = input.as_object().cloned().unwrap_or_default();
    let named = |keys: &[&str]| -> Vec<String> {
        keys.iter()
            .filter_map(|k| str_of(input, k))
            .map(str::to_string)
            .collect()
    };
    let cwd = || str_of(input, "cwd").map(PathBuf::from);
    match event.get("toolName")?.as_str()? {
        "bash" => Some(Call::Bash {
            command: str_of(input, "command")?.to_string(),
            cwd: cwd(),
        }),
        "edit" => {
            let mut paths = named(&["path", "file_path"]);
            if let Some(list) = input.get("paths").and_then(Value::as_array) {
                paths.extend(
                    list.iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            // `patch` mode renames through `edits[].rename`.
            if let Some(edits) = input.get("edits").and_then(Value::as_array) {
                paths.extend(
                    edits
                        .iter()
                        .filter_map(|e| str_of(e, "rename").or_else(|| str_of(e, "path")))
                        .map(str::to_string),
                );
            }
            let text = str_of(input, "input");
            let inside = text.and_then(edit_input_paths);
            // An edit whose files cannot be told is refused: allowing it let agents edit other checkouts.
            if (text.is_some() && inside.is_none()) || (paths.is_empty() && inside.is_none()) {
                return Some(Call::Unreadable {
                    tool: "edit".to_string(),
                });
            }
            paths.extend(inside.into_iter().flatten());
            writes(&paths)
        }
        "write" | "notebook" => writes(&named(&["path", "file_path"])),
        "ast_edit" => writes(&ast_edit_writes(&map)),
        "lsp" => writes(&lsp_writes(&map)),
        "eval" => Some(Call::Eval {
            code: str_of(input, "code")?.to_string(),
            lang: if str_of(input, "language") == Some("py") {
                Lang::Py
            } else {
                Lang::Js
            },
        }),
        "debug" => {
            // Launching a program is running a command; the other actions drive a session that already exists.
            let program =
                str_of(input, "program").filter(|_| str_of(input, "action") == Some("launch"))?;
            let args = input.get("args").and_then(Value::as_array);
            let words: Vec<String> = std::iter::once(program)
                .chain(args.into_iter().flatten().filter_map(Value::as_str))
                .map(shell_word)
                .collect();
            Some(Call::Bash {
                command: words.join(" "),
                cwd: cwd(),
            })
        }
        "github" => {
            // `pr_push` is the one operation that pushes.
            str_of(input, "op").filter(|op| *op == "pr_push")?;
            let force = if input.get("forceWithLease") == Some(&Value::Bool(true)) {
                " --force-with-lease"
            } else {
                ""
            };
            let branch = shell_word(str_of(input, "branch").unwrap_or("HEAD"));
            Some(Call::Bash {
                command: format!("git push{force} origin {branch}"),
                cwd: None,
            })
        }
        _ => None,
    }
}
