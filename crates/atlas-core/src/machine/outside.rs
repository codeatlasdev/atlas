//! Test suites and builds that run without a slot of the heavy queue, each with the queued way to run it. Pure: the
//! process table and the file reads are parameters.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::why::Sample;

/// One suite or build nobody queued, with all it started.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outside {
    pub pid: u32,
    /// `test` or `build`.
    pub kind: &'static str,
    pub tool: String,
    pub command: String,
    /// The folder name of the project it runs in, `null` when unknown.
    pub project: Option<String>,
    /// Unix seconds.
    pub since: u64,
    pub seconds: u64,
    pub processes: usize,
    /// Percent of one core.
    pub cpu: f64,
    pub mem: u64,
    /// The same command through the queue.
    pub queued: String,
    /// The action to add to the project's atlas.yaml.
    pub atlas_yaml: String,
}

/// Language servers run builds of their own: nobody can queue those.
const SERVERS: [&str; 2] = ["rust-analyzer", "gopls"];
/// Keys offered to a new action, in order (`q` quits the TUI).
const KEYS: &str = "tbuvwxyzacdefghijklmnoprs";

fn base(word: &str) -> &str {
    word.rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .trim_end_matches(".exe")
}

/// The suite or build `command` is: its name, its kind and the command as a person would type it.
fn recognize(command: &str) -> Option<(String, &'static str, String)> {
    let mut words: Vec<&str> = command.split_whitespace().collect();
    let first = base(words.first()?);
    let mut runner = "";
    // `node …/node_modules/.bin/vitest run` is vitest.
    if matches!(first, "node" | "bun") && words.get(1).is_some_and(|w| w.contains(['/', '\\'])) {
        runner = if first == "bun" { "bunx " } else { "npx " };
        words.remove(0);
    }
    let program = base(words.first()?);
    let program = program
        .trim_end_matches(".mjs")
        .trim_end_matches(".cjs")
        .trim_end_matches(".js");
    let args = &words[1..];
    let sub = args
        .iter()
        .find(|a| !a.starts_with(['-', '+']))
        .copied()
        .unwrap_or_default();
    let has = |w: &str| args.contains(&w);
    // A language server speaks on stdio and runs for as long as its editor: nothing to queue.
    if has("--lsp") || has("--stdio") {
        return None;
    }
    let (tool, kind) = match program {
        "cargo" => match sub {
            "test" | "t" | "bench" | "nextest" => (format!("cargo {sub}"), "test"),
            "build" | "b" | "check" | "c" | "clippy" => (format!("cargo {sub}"), "build"),
            _ => return None,
        },
        "cargo-nextest" => ("cargo nextest".into(), "test"),
        "bun" if sub == "test" => ("bun test".into(), "test"),
        "vitest" | "jest" | "pytest" => (program.into(), "test"),
        "playwright" if sub == "test" => (program.into(), "test"),
        "tsc" | "svelte-check" if !has("--version") => (program.into(), "build"),
        "vite" | "astro" if sub == "build" => (format!("{program} build"), "build"),
        "go" if sub == "test" => ("go test".into(), "test"),
        "go" if sub == "build" => ("go build".into(), "build"),
        "flutter" if sub == "test" || sub == "build" => (
            format!("flutter {sub}"),
            if sub == "test" { "test" } else { "build" },
        ),
        "gradle" | "gradlew"
            if args
                .iter()
                .any(|a| a.contains("test") || a.contains("build") || a.contains("assemble")) =>
        {
            (program.into(), "build")
        }
        "xcodebuild"
            if !args
                .iter()
                .any(|a| ["-version", "-showBuildSettings", "-list", "-help"].contains(a)) =>
        {
            (program.into(), if has("test") { "test" } else { "build" })
        }
        _ => return None,
    };
    let typed = std::iter::once(program)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    Some((tool, kind, format!("{runner}{typed}")))
}

/// A key no `key:` of the file takes.
fn free_key(yaml: &str) -> char {
    let taken: HashSet<char> = yaml
        .split("key:")
        .skip(1)
        .filter_map(|rest| rest.trim_start_matches([' ', '"', '\'']).chars().next())
        .collect();
    KEYS.chars().find(|k| !taken.contains(k)).unwrap_or('t')
}

/// Every suite and build of `samples` that no job holding a slot (`holders`: their pids) started, the topmost process
/// of each. `cwd` reads a process's folder, `root` the project that holds it, `read` a file.
pub fn outside(
    samples: &[Sample],
    holders: &[u32],
    cwd: &dyn Fn(u32) -> Option<PathBuf>,
    root: &dyn Fn(&Path) -> PathBuf,
    read: &dyn Fn(&Path) -> Option<String>,
    now: u64,
) -> Vec<Outside> {
    let at: HashMap<u32, usize> = samples
        .iter()
        .enumerate()
        .map(|(i, s)| (s.pid, i))
        .collect();
    let chains: Vec<Vec<usize>> = (0..samples.len())
        .map(|i| super::why::ancestors(samples, &at, i))
        .collect();
    let found: HashMap<usize, (String, &'static str, String)> = (0..samples.len())
        .filter_map(|i| Some((i, recognize(&samples[i].command)?)))
        .filter(|(i, _)| {
            !chains[*i].iter().any(|&j| {
                holders.contains(&samples[j].pid)
                    || SERVERS.iter().any(|s| {
                        base(samples[j].command.split(' ').next().unwrap_or_default()) == *s
                    })
            })
        })
        .collect();
    let mut rows: Vec<Outside> = found
        .iter()
        // Under another one that is listed, it is part of it.
        .filter(|(i, _)| !chains[**i][1..].iter().any(|j| found.contains_key(j)))
        .map(|(&i, (tool, kind, typed))| {
            let s = &samples[i];
            let inside: Vec<&Sample> = (0..samples.len())
                .filter(|&k| chains[k].contains(&i))
                .map(|k| &samples[k])
                .collect();
            let folder = cwd(s.pid);
            let project = folder.as_deref().map(root);
            let below = folder
                .as_deref()
                .zip(project.as_deref())
                .and_then(|(f, p)| f.strip_prefix(p).ok())
                .filter(|rel| !rel.as_os_str().is_empty())
                .map(|rel| format!("cd {} && ", rel.display()))
                .unwrap_or_default();
            let yaml = project
                .as_deref()
                .and_then(|p| read(&p.join("atlas.yaml")))
                .unwrap_or_default();
            // A JSON string is a YAML string.
            let quoted = |text: &str| serde_json::Value::from(text).to_string();
            Outside {
                pid: s.pid,
                kind,
                tool: tool.clone(),
                command: s.command.clone(),
                project: project
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned()),
                since: s.start,
                seconds: now.saturating_sub(s.start),
                processes: inside.len(),
                cpu: inside.iter().map(|p| p.cpu).sum(),
                mem: inside.iter().map(|p| p.mem).sum(),
                queued: format!("atlas run --heavy -- {typed}"),
                atlas_yaml: format!(
                    "- {{ key: {}, label: {}, command: {}, heavy: true }}",
                    free_key(&yaml),
                    quoted(tool),
                    quoted(&format!("{below}{typed}"))
                ),
            }
        })
        .collect();
    rows.sort_by_key(|r| r.pid);
    rows
}

#[cfg(test)]
#[path = "outside_tests.rs"]
mod tests;
