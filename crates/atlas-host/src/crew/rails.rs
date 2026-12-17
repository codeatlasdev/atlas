//! The `protected_path` rail of a command: does the call **write** a protected path (#1296)?
//!
//! The rail used to hold a call when any word of it named a protected path (`.git`, `.env*`, `.claude`, `.omp`, key files,
//! shell rc files), so `grep -r docs .omp AGENTS.md` and an `echo "... runs without .env ..." >> memory.md` waited for a
//! person like `echo x >> .git/config` did. What the rail is for is a write, so a call is held when
//!
//! * a command redirects into a protected path (`> .env`, `>> .git/config`); or
//! * a command that is not known to only read names one (`cp x .env`, `sed -i s/a/b/ .bashrc`, `tee .claude/settings.json`,
//!   an interpreter with the path in its inline code), or
//! * a tool that is not an edit tool and not a read tool names one in its input (`{"path": ".git/config"}` of an MCP file tool).
//!
//! A read does not hold: `cat`, `grep`, `ls`, `head`, `git diff` and the rest of [`READS`] only read what they name, and
//! `echo`/`printf` print the text they are given (what they redirect to is still checked). The words of a heredoc body that
//! feeds one of them are text, not commands. A program this list does not know keeps the old reading: a protected word among
//! its arguments holds it, the safe side.

use std::path::Path;

use serde_json::Value;

use super::approval::{self, Call, protected, words};
use super::policy::command::{Cmd, read_call};

/// Programs that only read the files they are given.
const READS: [&str; 41] = [
    "cat",
    "head",
    "tail",
    "less",
    "more",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "ls",
    "ll",
    "dir",
    "stat",
    "file",
    "wc",
    "diff",
    "cmp",
    "tree",
    "du",
    "df",
    "sha256sum",
    "sha1sum",
    "sha512sum",
    "md5sum",
    "shasum",
    "b2sum",
    "cksum",
    "nl",
    "od",
    "hexdump",
    "xxd",
    "strings",
    "bat",
    "jq",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "which",
    "cd",
];

/// Programs whose arguments are text they print (a redirect of theirs is a write, and is checked on its own).
const TEXT: [&str; 4] = ["echo", "printf", "true", "false"];

/// `git` subcommands that only read.
const GIT_READS: [&str; 17] = [
    "status",
    "diff",
    "log",
    "show",
    "ls-files",
    "ls-tree",
    "rev-parse",
    "rev-list",
    "blame",
    "grep",
    "shortlog",
    "describe",
    "cat-file",
    "diff-tree",
    "name-rev",
    "show-ref",
    "reflog",
];

/// Tools that read the file their input names.
const READ_TOOLS: [&str; 16] = [
    "read",
    "read_file",
    "view",
    "view_file",
    "open",
    "glob",
    "grep",
    "ls",
    "list",
    "list_directory",
    "search",
    "search_files",
    "find",
    "cat",
    "stat",
    "get_file_info",
];

/// Programs after which a heredoc body is code the program runs, not text it stores or prints.
const INTERPRETERS: [&str; 14] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "python",
    "python3",
    "node",
    "perl",
    "ruby",
    "php",
    "deno",
    "bun",
    "osascript",
];

/// Whether a call that is not an edit tool writes, or may write, a protected path.
pub(crate) fn writes_protected(call: &Call) -> bool {
    let work = call.work_dir;
    // A tool that reads what its input names (`Read`, `Grep`, `Glob`) writes nothing.
    if is_read_tool(call.tool) {
        return false;
    }
    if approval::paths_of(call.input)
        .iter()
        .any(|p| protected(p, work))
    {
        return true;
    }
    let cleaned = without_heredoc_bodies(call.input);
    let call = Call {
        input: cleaned.as_ref().unwrap_or(call.input),
        ..*call
    };
    let reading = read_call(&call);
    reading
        .cmds
        .iter()
        .any(|c| cmd_writes_protected(c, &reading.cmds, work))
}

fn is_read_tool(tool: &str) -> bool {
    let name = tool
        .rsplit("__")
        .next()
        .unwrap_or(tool)
        .to_ascii_lowercase();
    READ_TOOLS.contains(&name.as_str())
}

fn cmd_writes_protected(cmd: &Cmd, all: &[Cmd], work: Option<&Path>) -> bool {
    if cmd.redirects.iter().any(|r| protected(r, work)) {
        return true;
    }
    if cmd.argv.is_empty() || wraps(cmd, all) || only_reads(cmd) {
        return false;
    }
    cmd.argv
        .iter()
        .any(|a| words(a).any(|w| protected(w, work)))
}

/// Whether the reader already read the command `cmd` only wraps (`sudo cat .env`, `sh -c 'cat .env'`, `xargs rm x`): that
/// command is in `all` on its own and is judged there.
fn wraps(cmd: &Cmd, all: &[Cmd]) -> bool {
    let program = cmd.program();
    match program.as_str() {
        "sh" | "bash" | "zsh" | "dash" | "ksh" => {
            cmd.argv.iter().skip(1).any(|a| {
                a == "-c" || (a.starts_with('-') && !a.starts_with("--") && a.contains('c'))
            })
        }
        "eval" => true,
        p if approval::WRAPPERS.contains(&p) => all
            .iter()
            .any(|d| d.argv.len() < cmd.argv.len() && cmd.argv.ends_with(&d.argv)),
        _ => false,
    }
}

/// Whether `cmd` only reads what its arguments name (or prints them).
fn only_reads(cmd: &Cmd) -> bool {
    let program = cmd.program();
    let args = &cmd.argv[1..];
    let flag = |f: &str| args.iter().any(|a| a == f);
    match program.as_str() {
        p if TEXT.contains(&p) => true,
        p if READS.contains(&p) => true,
        // `sed -i` edits in place; `find -delete`/`-fprint` write.
        "sed" => !args.iter().any(|a| {
            a == "--in-place"
                || a.starts_with("--in-place=")
                || (a.starts_with('-') && !a.starts_with("--") && a.contains('i'))
        }),
        "find" => {
            !(flag("-delete") || args.iter().any(|a| a.starts_with("-fprint") || a == "-fls"))
        }
        "git" => args
            .first()
            .is_some_and(|sub| GIT_READS.contains(&sub.as_str())),
        _ => false,
    }
}

/// `input` with the body of each heredoc that feeds a text-taking command taken out, or `None` when it has none: the body
/// is what `cat >> memory.md <<EOF` stores, and its words are not commands. A heredoc into an interpreter keeps its body,
/// which is the code it runs.
fn without_heredoc_bodies(input: &Value) -> Option<Value> {
    let mut any = false;
    strings(input, &mut |s| any = any || s.contains("<<"));
    any.then(|| map_strings(input))
}

fn strings(v: &Value, f: &mut dyn FnMut(&str)) {
    approval::strings_of(v, f);
}

fn map_strings(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(drop_heredocs(s)),
        Value::Array(a) => Value::Array(a.iter().map(map_strings).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), map_strings(x))).collect())
        }
        other => other.clone(),
    }
}

/// `text` without the lines a text-taking heredoc swallows (from the line after `<<WORD` to the line that is `WORD`).
fn drop_heredocs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut ending: Option<String> = None;
    for line in text.split_inclusive('\n') {
        if let Some(word) = &ending {
            if line.trim_end_matches('\n').trim() == word {
                ending = None;
            }
            continue;
        }
        out.push_str(line);
        ending = heredoc_word(line);
    }
    out
}

/// The delimiter of a heredoc started on `line` that feeds a text-taking command (`None`: no heredoc, or one into an
/// interpreter).
fn heredoc_word(line: &str) -> Option<String> {
    let (before, after) = line.split_once("<<")?;
    // `<<<` is a here-string: one word, no body.
    if after.starts_with('<') {
        return None;
    }
    let program = before
        .split(['|', ';', '&'])
        .next_back()
        .and_then(|c| c.split_whitespace().next())?;
    let program = program.rsplit('/').next().unwrap_or(program);
    if INTERPRETERS.contains(&program)
        || program == "sudo"
        || program == "env"
        || program == "xargs"
    {
        return None;
    }
    let after = after.trim_start_matches('-').trim_start();
    let word: String = after
        .trim_start_matches(['\'', '"'])
        .chars()
        .take_while(|c| {
            !c.is_whitespace() && !matches!(c, '\'' | '"' | ';' | '|' | '&' | '>' | '<')
        })
        .collect();
    (!word.is_empty()).then_some(word)
}

// ── what a prompt in text others can write must never read ───────────────────

/// Files that carry a credential: `.env*`, key files, the sign-in files of ssh, cloud CLIs, package registries and the
/// agents themselves. The rest of the protected paths (`.git` internals, the agents' config folders, shell rc files) are
/// protected against being *changed*; reading them leaks no secret.
fn secret_bearing(p: &str, work: Option<&Path>) -> bool {
    if !protected(p, work) {
        return false;
    }
    let rel = work
        .and_then(|w| Path::new(p).strip_prefix(w).ok())
        .map_or_else(|| p.to_string(), |r| r.to_string_lossy().into_owned());
    let parts: Vec<String> = rel
        .split(['/', '\\'])
        .map(|c| c.trim_start_matches(['!', '@', '^']).to_ascii_lowercase())
        .collect();
    let last = parts.last().map_or("", String::as_str);
    parts.iter().any(|c| {
        c.starts_with(".env")
            || matches!(
                c.as_str(),
                ".ssh"
                    | ".gnupg"
                    | ".aws"
                    | ".netrc"
                    | ".npmrc"
                    | ".pgpass"
                    | ".claude.json"
                    | "id_rsa"
                    | "id_dsa"
                    | "id_ecdsa"
                    | "id_ed25519"
            )
            || c.rsplit_once('.').is_some_and(|(stem, ext)| {
                !stem.is_empty() && ["pem", "key", "p12", "pfx", "jks", "keystore"].contains(&ext)
            })
    }) || ["auth", "credential", "token", "secret"]
        .iter()
        .any(|w| last.contains(w))
}

/// Whether any path a call names, or any word of it, is a secret-bearing protected path, read or write alike. A task that
/// read text somebody else may have written (`Task::untrusted`) keeps these held even where Full bypass lifted the rails: a
/// prompt in an issue must not be able to make the agent read `.env` and post it.
pub(crate) fn touches_secret(call: &Call) -> bool {
    let work = call.work_dir;
    let mut hit = approval::paths_of(call.input)
        .iter()
        .any(|p| secret_bearing(p, work));
    approval::strings_of(call.input, &mut |s| {
        hit = hit || words(s).any(|w| secret_bearing(w, work));
    });
    hit
}
