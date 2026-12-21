//! The class of a tool call (open question Q12): `read`, `write`, or `external`, an action that reaches outside the
//! work tree and cannot be taken back by resetting it.
//!
//! The built-in list of external actions, read from the commands a call runs (`policy::command`: through wrappers,
//! `sh -c`, `git -C`, package scripts):
//!
//! | action            | what                                                                          | after a crash        |
//! |-------------------|-------------------------------------------------------------------------------|----------------------|
//! | `git_push`        | `git push`                                                                    | repeatable, check    |
//! | `gh_pr_create`    | `gh pr create`                                                                | check: list the PRs  |
//! | `gh_pr_merge`     | `gh pr merge`                                                                 | check: view the PR   |
//! | `gh_pr_comment`   | `gh pr comment`, `gh pr review`, `gh issue comment`                           | check: read comments |
//! | `gh_issue_create` | `gh issue create`                                                             | check: search        |
//! | `gh_release_create` | `gh release create`                                                         | check: view          |
//! | `gh_api_write`    | `gh api` with a method that is not GET (explicit, or implied by a body)       | no known check       |
//! | `http_write`      | `curl`, `wget`, `http`, `https` with a method that is not GET, or with a body | no known check       |
//! | `http_put`        | the same with `PUT` or `DELETE`, which repeat without harm                    | repeatable           |
//! | `delegate`        | the atlas MCP server's `delegate` tool (a task for another crewmate)        | check: my_tasks      |
//! | `ssh`             | `ssh`                                                                         | no known check       |
//! | `deploy`          | a script or program named `deploy...` (`bun run deploy:prod`, `./deploy.sh`)  | no known check       |
//! | `label`           | a call a policy rule labels `class: external` (`policy::rule::Rule::class`)   | no known check       |
//!
//! A call that is not external is a `write` when it can change a file or run a program, and a `read` when it only
//! looks (the read tools, a command line of read-only programs). The split between those two only informs; recovery
//! acts on `external` alone.

use super::Class;
use crate::crew::approval::{self, Call};
use crate::crew::policy::command::{Cmd, Reading, read_call};
use crate::crew::policy::matching::GhApi;

/// What the call is, and for an external call which action of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kind {
    pub class: Class,
    /// The built-in action of an external call; `None` otherwise.
    pub action: Option<&'static str>,
    /// The command that is external (the first of them), for the line a person reads. Never longer than
    /// [`MAX_SUMMARY`] characters, one line.
    pub summary: Option<String>,
}

/// The longest summary kept.
pub(crate) const MAX_SUMMARY: usize = 200;

/// The action of a `delegate` call (`crew::delegation`): it makes a task for another crewmate, which repeating makes twice.
pub(crate) const DELEGATE: &str = "delegate";

/// The action of a call of a tool of an external MCP server that the owner did not mark `read` (`crew::capability`).
pub(crate) const MCP: &str = "mcp";

/// `delegate to <crewmate>: <objective>` for a call of the atlas MCP server's `delegate` tool (the tool's name, whatever
/// prefix its engine gives it, and its `to` and `objective`), else `None`.
fn delegation_summary(call: &Call) -> Option<String> {
    let tool = call.tool.to_ascii_lowercase();
    let named = tool == "delegate"
        || tool
            .strip_suffix("delegate")
            .is_some_and(|rest| rest.ends_with(|c: char| !c.is_ascii_alphanumeric()));
    if !named {
        return None;
    }
    let (to, objective) = (
        call.input["to"].as_str()?,
        call.input["objective"].as_str()?,
    );
    Some(format!("delegate to {to}: {objective}"))
}

/// The action a policy label makes of a call no built-in names.
pub(crate) const LABELLED: &str = "label";

/// Classify `call` with no feed around it (the tests: [`super::feed`] reads the commands itself, to label after them).
#[cfg(test)]
pub(crate) fn classify(call: &Call, label: Option<Class>) -> Kind {
    classify_reading(call, &commands(call), label)
}

/// The commands of a call that runs one: its input has a `command` or `cmd` (a string, or an argv). Any other call
/// (a read tool, an MCP tool, an edit) runs no command, whatever text it carries: a `grep` for `git push` is not one.
pub(crate) fn commands(call: &Call) -> Reading {
    let shell = ["command", "cmd"]
        .iter()
        .any(|k| call.input[*k].is_string() || call.input[*k].is_array());
    if shell {
        read_call(call)
    } else {
        Reading::default()
    }
}

pub(crate) fn classify_reading(call: &Call, reading: &Reading, label: Option<Class>) -> Kind {
    if let Some(summary) = delegation_summary(call) {
        return Kind {
            class: Class::External,
            action: Some(DELEGATE),
            summary: Some(summarize(&summary)),
        };
    }
    let external = reading
        .cmds
        .iter()
        .find_map(|c| external_action(c).map(|a| (a, c)));
    if let Some((action, cmd)) = external {
        return Kind {
            class: Class::External,
            action: Some(action),
            summary: Some(summarize(&cmd.argv.join(" "))),
        };
    }
    let base = base_class(call, reading);
    let class = label.map_or(base, |l| l.max(base));
    if class == Class::External {
        // A rule said so; the summary is what the call ran, or its tool.
        let summary = reading
            .cmds
            .first()
            .map(|c| c.argv.join(" "))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| call.tool.to_string());
        return Kind {
            class,
            action: Some(LABELLED),
            summary: Some(summarize(&summary)),
        };
    }
    Kind {
        class,
        action: None,
        summary: None,
    }
}

/// One line, bounded.
pub(crate) fn summarize(text: &str) -> String {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.trim();
    if one.chars().count() <= MAX_SUMMARY {
        return one.to_string();
    }
    let cut: String = one.chars().take(MAX_SUMMARY).collect();
    format!("{cut}...")
}

/// Tools that only look.
const READ_TOOLS: &[&str] = &[
    "read",
    "grep",
    "glob",
    "ls",
    "find",
    "search",
    "lsp",
    "web_search",
    "websearch",
    "web_fetch",
    "webfetch",
    "notebookread",
    "fetch",
    "ask_user",
    // A secret's lease is a read (`crew::secrets`): what it unlocks is judged call by call.
    "secret.read",
];

/// The tools of hostd's own MCP server that only look: what a crewmate reads of its project, its tasks and its limits, and how it
/// reaches a person. The others (`gate` runs programs, `set_profile` and `set_ui` change what the project is, `capture` and `locate` drive a
/// browser or a desktop, the dev environment's `start` and `stop` run processes) are not on it, so a new tool of the server is a `write` until it is listed here.
const OWN_READ_TOOLS: &[&str] = &[
    "approve",
    "ask_user",
    "my_capabilities",
    "my_limits",
    "task_status",
    "my_tasks",
    "secrets",
    "knowledge_search",
    "gate_status",
    "atlas_status",
    "atlas_logs",
    "atlas_logs_search",
    "atlas_wait_ready",
    "atlas_url",
];

/// The tool of hostd's own MCP server that `tool` names, in the form of any engine (`mcp__atlas__<tool>` for claude and codex,
/// `mcp__atlas_<tool>` for omp), else `None`. Lenient on purpose: `capability::verdict` refuses a name that is not hostd's.
pub(crate) fn own_tool(tool: &str) -> Option<&str> {
    let rest = tool.get(crate::crew::capability::names::PREFIX.len()..)?;
    if !crate::crew::capability::names::is_mcp(tool) {
        return None;
    }
    rest.strip_prefix("atlas__")
        .or_else(|| rest.strip_prefix("atlas_"))
        .filter(|t| !t.is_empty())
}

fn base_class(call: &Call, reading: &Reading) -> Class {
    let tool = call.tool.to_ascii_lowercase();
    if approval::is_edit_tool(&tool) {
        return Class::Write;
    }
    if READ_TOOLS.contains(&tool.as_str())
        || own_tool(&tool).is_some_and(|t| OWN_READ_TOOLS.contains(&t))
    {
        return Class::Read;
    }
    if !reading.cmds.is_empty()
        && reading
            .cmds
            .iter()
            .all(|c| c.redirects.is_empty() && read_only(c))
    {
        return Class::Read;
    }
    Class::Write
}

/// A command that only looks.
fn read_only(c: &Cmd) -> bool {
    let program = c.program();
    let sub = c.argv.get(1).map(String::as_str).unwrap_or_default();
    match program.as_str() {
        "ls" | "cat" | "head" | "tail" | "wc" | "grep" | "rg" | "fd" | "pwd" | "echo" | "which"
        | "stat" | "file" | "du" | "df" | "tree" | "sort" | "uniq" | "diff" | "cut" | "tr"
        | "true" | "env" | "printenv" | "whoami" | "date" | "uname" | "basename" | "dirname"
        | "jq" | "realpath" | "readlink" | "hostname" | "id" | "nl" | "column" => true,
        "find" => !c
            .argv
            .iter()
            .any(|a| matches!(a.as_str(), "-exec" | "-execdir" | "-delete" | "-ok")),
        "git" => matches!(
            sub,
            "status"
                | "diff"
                | "log"
                | "show"
                | "rev-parse"
                | "ls-files"
                | "ls-remote"
                | "blame"
                | "grep"
                | "describe"
                | "shortlog"
                | "rev-list"
                | "merge-base"
                | "cat-file"
                | "for-each-ref"
                | "show-ref"
        ),
        "gh" => {
            let verb = c.argv.get(2).map(String::as_str).unwrap_or_default();
            match sub {
                "pr" | "issue" | "run" | "repo" | "release" => {
                    matches!(verb, "view" | "list" | "status" | "checks" | "diff")
                }
                "workflow" => matches!(verb, "view" | "list"),
                "search" => true,
                // Only reached for an `api` call that is not an external action: a GET, or a GraphQL query that does not
                // mutate (`external_action` names the rest).
                "api" => true,
                _ => false,
            }
        }
        // The same: a request that is not an external action is a GET, which only reads unless it saves what it gets.
        "curl" => !c.argv.iter().skip(1).any(|a| curl_saves(a)),
        _ => false,
    }
}

/// A curl argument that writes a file: the answer's body (`-o`, `-O`), its headers (`-D`), or the cookies (`-c`), alone or among
/// short flags written together. Conservative: a value that happens to hold one of those letters (`-Hx-o`) is read as saving.
fn curl_saves(a: &str) -> bool {
    matches!(
        a,
        "-o" | "-O"
            | "-J"
            | "-c"
            | "-D"
            | "--output"
            | "--output-dir"
            | "--remote-name"
            | "--remote-name-all"
            | "--cookie-jar"
            | "--dump-header"
            // Files curl writes besides the answer, and files that bring options this reading cannot see.
            | "--trace"
            | "--trace-ascii"
            | "--libcurl"
            | "--stderr"
            | "-K"
            | "--config"
            | "--next"
    ) || a.starts_with("--output=")
        || a.starts_with("--cookie-jar=")
        || a.starts_with("--dump-header=")
        // Short flags written together (`-sSLO`, `-fsSo out`): any of them that saves, with the value it may glue on.
        || (a.starts_with('-') && !a.starts_with("--") && a.chars().skip(1).any(|c| "oOJcD".contains(c)))
}

/// The built-in external action a command is, if it is one.
pub(crate) fn external_action(c: &Cmd) -> Option<&'static str> {
    let program = c.program();
    let word = |i: usize| c.argv.get(i).map(String::as_str).unwrap_or_default();
    match program.as_str() {
        "git" => (word(1) == "push").then_some("git_push"),
        "gh" => gh(c),
        "curl" => http_method(&curl_method(c)),
        "wget" => http_method(&wget_method(c)),
        "http" | "https" | "xh" | "xhs" => http_method(&httpie_method(c)),
        "ssh" => (c.argv.len() > 1 && !matches!(word(1), "-V" | "-Q")).then_some("ssh"),
        _ => deploy(c, &program),
    }
}

fn gh(c: &Cmd) -> Option<&'static str> {
    let word = |i: usize| c.argv.get(i).map(String::as_str).unwrap_or_default();
    match (word(1), word(2)) {
        ("pr", "create") => Some("gh_pr_create"),
        ("pr", "merge") => Some("gh_pr_merge"),
        ("pr", "comment" | "review") | ("issue", "comment") => Some("gh_pr_comment"),
        ("issue", "create") => Some("gh_issue_create"),
        ("release", "create") => Some("gh_release_create"),
        // `gh workflow run` and `gh run rerun` dispatch a workflow; repeating fires it twice (item 7).
        ("workflow", "run") | ("run", "rerun") => Some(if word(1) == "workflow" {
            "gh_workflow_dispatch"
        } else {
            "gh_run_rerun"
        }),
        ("api", _) => {
            let args: Vec<&str> = c.argv[2..].iter().map(String::as_str).collect();
            let api = GhApi::read(&args);
            if !api.sends() {
                return None;
            }
            // A read-only inline GraphQL query (no mutation, not from @file/stdin): classify as a write,
            // not external. The matcher cannot read a query from a file, which stays external (item 3).
            if api.graphql
                && !api.input
                && api.query().is_some_and(|q| {
                    !q.starts_with('@')
                        && !q.starts_with('-')
                        && !q.to_ascii_lowercase().contains("mutation")
                })
            {
                return None;
            }
            // PUT and DELETE say the same thing twice.
            Some(match api.method.as_deref() {
                Some("PUT" | "DELETE") => "http_put",
                _ => "gh_api_write",
            })
        }
        _ => None,
    }
}

/// The method an HTTP client is asked to send: `None` for a read.
fn http_method(method: &Option<String>) -> Option<&'static str> {
    match method.as_deref() {
        None | Some("GET" | "HEAD" | "OPTIONS") => None,
        Some("PUT" | "DELETE") => Some("http_put"),
        Some(_) => Some("http_write"),
    }
}

/// curl: `-X`, `--request` (also `-XPOST`, `--request=POST`), else POST when a body is given.
fn curl_method(c: &Cmd) -> Option<String> {
    let mut method = None;
    let mut body = false;
    let mut args = c.argv.iter().skip(1).map(String::as_str);
    let mut get_flag = false;
    while let Some(a) = args.next() {
        if a == "-X" || a == "--request" {
            method = args.next().map(str::to_ascii_uppercase);
        } else if let Some(m) = a.strip_prefix("--request=") {
            method = Some(m.to_ascii_uppercase());
        } else if let Some(m) = a
            .strip_prefix("-X")
            .filter(|m| !m.is_empty() && !a.starts_with("--"))
        {
            method = Some(m.to_ascii_uppercase());
        } else if a == "-G" || a == "--get" {
            // -G / --get moves POST body params into the URL: the request is a GET.
            get_flag = true;
        } else if matches!(
            a,
            "-d" | "--data"
                | "--data-raw"
                | "--data-binary"
                | "--data-urlencode"
                | "--data-ascii"
                | "--json"
                | "-F"
                | "--form"
                | "--form-string"
                | "-T"
                | "--upload-file"
        ) || [
            "--data=",
            "--data-raw=",
            "--data-binary=",
            "--json=",
            "--form=",
            "--upload-file=",
        ]
        .iter()
        .any(|p| a.starts_with(p))
            || (a.starts_with("-d") && a.len() > 2 && !a.starts_with("--"))
        {
            body = true;
        } else if matches!(a, "-I" | "--head") {
            method.get_or_insert_with(|| "HEAD".to_string());
        }
    }
    if get_flag {
        return Some("GET".to_string());
    }
    method.or_else(|| body.then(|| "POST".to_string()))
}

/// wget: `--method=X`, else POST when `--post-data`, `--post-file`, `--body-data` or `--body-file` is given.
fn wget_method(c: &Cmd) -> Option<String> {
    let mut method = None;
    let mut body = false;
    let mut args = c.argv.iter().skip(1).map(String::as_str);
    while let Some(a) = args.next() {
        if a == "--method" {
            method = args.next().map(str::to_ascii_uppercase);
        } else if let Some(m) = a.strip_prefix("--method=") {
            method = Some(m.to_ascii_uppercase());
        } else if ["--post-data", "--post-file", "--body-data", "--body-file"]
            .iter()
            .any(|p| a == *p || a.starts_with(&format!("{p}=")))
        {
            body = true;
        }
    }
    method.or_else(|| body.then(|| "POST".to_string()))
}

/// httpie (`http`, `https`) and xh: a method word before the URL, else POST when a request item carries data.
fn httpie_method(c: &Cmd) -> Option<String> {
    let mut method = None;
    let mut data = false;
    let mut seen_url = false;
    for a in c.argv.iter().skip(1).map(String::as_str) {
        if a.starts_with('-') {
            continue;
        }
        if !seen_url {
            if method.is_none()
                && matches!(
                    a,
                    "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS"
                )
            {
                method = Some(a.to_string());
                continue;
            }
            seen_url = true;
            continue;
        }
        // `key=value`, `key:=json`, `key@file`: data. `Header:value` and `key==value` are not.
        if (a.contains('=') && !a.contains("==")) || a.contains(":=") || a.contains('@') {
            data = true;
        }
    }
    method.or_else(|| data.then(|| "POST".to_string()))
}

/// The package runner programs whose scripts can run a deploy. Extends A1's RUNNERS with the execution wrappers
/// that the policy::command list does not cover (`npx`, `bunx`, `pnpm dlx`, `yarn dlx`).
const EXEC_RUNNERS: [&str; 6] = ["bun", "npm", "pnpm", "yarn", "npx", "bunx"];

/// A deploy: a program named `deploy...`, `make deploy`, or a package script named `deploy`, `deploy:x`, `deploy-x`.
fn deploy(c: &Cmd, program: &str) -> Option<&'static str> {
    let deployish = |w: &str| {
        let w = w.rsplit('/').next().unwrap_or(w).to_ascii_lowercase();
        let stem = w.split('.').next().unwrap_or(&w);
        stem == "deploy"
            || ["deploy:", "deploy-", "deploy_"]
                .iter()
                .any(|p| stem.starts_with(p))
    };
    if deployish(program) {
        return Some("deploy");
    }
    let word = |i: usize| c.argv.get(i).map(String::as_str).unwrap_or_default();
    let target = if EXEC_RUNNERS.contains(&program) {
        // npx / bunx take the package directly; pnpm dlx and yarn dlx insert "dlx" before the script name.
        // Also check word(2) as a subcommand deploy: `npx wrangler deploy` has deploy at position 2.
        let w1 = if word(1) == "run" {
            word(2)
        } else if word(1) == "dlx" {
            // `pnpm dlx <pkg> [subcommand]`: the script is word(3) or word(2) is the pkg
            if deployish(word(3)) { word(3) } else { word(2) }
        } else {
            word(1)
        };
        if deployish(w1) { w1 } else { word(2) }
    } else if program == "make" || program == "just" {
        word(1)
    } else {
        return None;
    };
    deployish(target).then_some("deploy")
}
