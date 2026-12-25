//! The commands a project declares heavy (`heavy: true` on an action of its atlas.yaml), run directly by an agent: the
//! answer is the same command through the machine queue. The repo guard has the same rules
//! (`scripts/lib/agent-guard/heavy.ts`); `testdata/heavy-command-cases.json` holds them together.

use std::path::Path;

use super::changes::segments;

/// A slot's marker (`atlas run --heavy` sets it). Only this process's own environment says there is a slot: a command
/// that sets it is refused, or it would be the way around the queue.
const MARKER: &str = atlas_core::heavy::ENV_JOB;
/// Flags that only change what a run prints: a declared command with these after it is still that command.
const OUTPUT_FLAGS: &[&str] = &["--json", "--quiet", "--verbose", "--no-color"];

/// Why a command line goes through the queue first.
#[derive(Debug, PartialEq)]
pub(crate) struct Queued {
    /// The line to run instead.
    pub command: String,
    /// What the hooks tell the agent.
    pub refusal: String,
}

/// The answer for `command` run in `dir`, or `None` when it may run as it is. `in_job`: the caller already holds a slot
/// (`ATLAS_HEAVY_JOB` of this process), so there is nothing more to queue.
pub(crate) fn queued_form(command: &str, dir: &Path, in_job: bool) -> Option<Queued> {
    if in_job {
        return None;
    }
    let marked = marks(command, 0);
    let line = if marked {
        unmarked(command)
    } else {
        command.trim().to_string()
    };
    let label = heavy_label(&line, dir);
    if !marked && label.is_none() {
        return None;
    }
    let why = if marked {
        format!("the command sets {MARKER}, which only a job that holds a slot has")
    } else {
        "this is a heavy command of the project (heavy: true in atlas.yaml)".to_string()
    };
    let named = label.map_or_else(String::new, |l| format!(" --label {}", quote(&l)));
    let what = if line.is_empty() {
        "<command>".to_string()
    } else {
        argument(&line)
    };
    let queued = format!("atlas run --heavy{named} -- {what}");
    Some(Queued {
        refusal: format!("refused: {why}. Run it through the machine queue:\n  {queued}"),
        command: queued,
    })
}

/// The label of the declared command `command` runs from `dir`, if it runs one.
fn heavy_label(command: &str, dir: &Path) -> Option<String> {
    let simple = |text: &str| -> Vec<Vec<String>> {
        commands(text).into_iter().map(|w| bare(w).0).collect()
    };
    let line = simple(command);
    let mut at = dir.to_path_buf();
    for (i, words) in line.iter().enumerate() {
        let found = declared(&at)
            .into_iter()
            .find_map(|(label, command)| runs_at(&line, i, &simple(&command)).then_some(label));
        if found.is_some() {
            return found;
        }
        if let [cd, to, ..] = words.as_slice()
            && cd == "cd"
        {
            at = at.join(to);
        }
    }
    None
}

/// Does the shell line give any command the slot marker, strings handed to another shell included?
fn marks(command: &str, depth: usize) -> bool {
    commands(command).into_iter().any(|words| {
        let (words, marked) = bare(words);
        if marked {
            return true;
        }
        let script = match words.first().map(|w| w.rsplit('/').next().unwrap_or(w)) {
            Some("eval") => Some(words[1..].join(" ")),
            Some("sh" | "bash" | "zsh" | "dash") => words
                .iter()
                .position(|w| w.starts_with('-') && w.ends_with('c'))
                .and_then(|i| words.get(i + 1).cloned()),
            _ => None,
        };
        depth < 3 && script.is_some_and(|s| marks(&s, depth + 1))
    })
}

/// `command` without its marker assignments, the `export`/`env` in front of them and the separator after them.
fn unmarked(command: &str) -> String {
    let mut out = String::new();
    let mut rest = command;
    while let Some(at) = rest.find(MARKER) {
        let mut before = &rest[..at];
        for word in ["export", "env", "declare -x", "typeset -x"] {
            if let Some(cut) = before.trim_end().strip_suffix(word) {
                before = cut;
                break;
            }
        }
        out.push_str(before);
        rest = &rest[at + MARKER.len()..];
        if let Some(value) = rest.strip_prefix('=') {
            rest = match value.chars().next() {
                Some(q @ ('"' | '\'')) => value[1..].split_once(q).map_or("", |(_, r)| r),
                _ => {
                    value.trim_start_matches(|c: char| !(c.is_whitespace() || ";&|'\"".contains(c)))
                }
            };
        }
        rest = rest.trim_start_matches([' ', '\t']);
        rest = rest
            .strip_prefix("&&")
            .or_else(|| rest.strip_prefix([';', '\n']))
            .unwrap_or(rest)
            .trim_start_matches([' ', '\t']);
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// The heavy actions, as (label, command), of the project `dir` is in. A config that cannot be read declares nothing.
fn declared(dir: &Path) -> Vec<(String, String)> {
    let Some((config, _)) =
        atlas_tui::config::find_root(dir).and_then(|r| atlas_tui::config::load_checked(&r).ok())
    else {
        return Vec::new();
    };
    config
        .actions
        .into_iter()
        .filter(|a| a.heavy)
        .map(|a| (a.label, a.command))
        .collect()
}

/// The words of each simple command of a shell text. A heredoc's body is data, not commands.
fn commands(text: &str) -> Vec<Vec<String>> {
    let mut ends: Vec<String> = Vec::new();
    let mut code = String::with_capacity(text.len());
    for line in text.lines() {
        if let Some(end) = ends.first() {
            if line.trim() == end {
                ends.remove(0);
            }
            continue;
        }
        // `<<<` is a here-string, which has no body.
        for (at, _) in line.match_indices("<<") {
            if line[..at].ends_with('<') || line[at + 2..].starts_with('<') {
                continue;
            }
            let tag: String = line[at + 2..]
                .trim_start_matches(['-', ' ', '\'', '"'])
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if tag.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                ends.push(tag);
            }
        }
        code.push_str(line);
        code.push('\n');
    }
    segments(&code)
        .into_iter()
        .map(|s| s.words)
        .filter(|w| !w.is_empty())
        .collect()
}

/// A simple command without what only runs it, and whether that gave it the slot marker.
fn bare(words: Vec<String>) -> (Vec<String>, bool) {
    let mut i = 0;
    let mut marked = false;
    let skip_flags = |i: &mut usize, with_value: &[&str]| {
        while let Some(f) = words.get(*i).filter(|w| w.starts_with('-')) {
            *i += if with_value.contains(&f.as_str()) {
                2
            } else {
                1
            };
        }
    };
    let assigns_marker = |w: &str| w.split_once('=').is_some_and(|(name, _)| name == MARKER);
    while let Some(w) = words.get(i).map(String::as_str) {
        let assignment = w.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        match w {
            "nohup" | "time" | "command" | "exec" | "then" | "do" | "else" | "!" | "{" => i += 1,
            "env" => {
                i += 1;
                skip_flags(&mut i, &["-u"]);
            }
            "nice" => {
                i += 1;
                skip_flags(&mut i, &["-n"]);
            }
            "timeout" => {
                i += 1;
                skip_flags(&mut i, &["-s", "-k"]);
                i += 1; // the duration
            }
            _ if assignment => {
                marked |= assigns_marker(w);
                i += 1;
            }
            _ => break,
        }
    }
    let rest: Vec<String> = words.iter().skip(i).cloned().collect();
    marked |= rest
        .first()
        .is_some_and(|c| ["export", "declare", "typeset", "readonly"].contains(&c.as_str()))
        && rest.iter().any(|w| w == MARKER || assigns_marker(w));
    (rest, marked)
}

/// `run`'s commands, word for word, one after the other from `at`; only output flags may follow the last one.
fn runs_at(line: &[Vec<String>], at: usize, run: &[Vec<String>]) -> bool {
    let Some((last, before)) = run.split_last() else {
        return false;
    };
    !last.is_empty()
        && line.get(at..at + before.len()) == Some(before)
        && line.get(at + before.len()).is_some_and(|got| {
            got.strip_prefix(last.as_slice())
                .is_some_and(|extra| extra.iter().all(|w| OUTPUT_FLAGS.contains(&w.as_str())))
        })
}

fn plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c)
}

/// One POSIX shell word. Not `heavy::sh_quote`: an agent's shell is a POSIX one on Windows too.
fn quote(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(plain) {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// `command` as `atlas run` takes it: its words as they are, or one quoted shell line when a shell has to read it.
fn argument(command: &str) -> String {
    let words = command.chars().all(|c| plain(c) || c == ' ')
        && !command
            .split(' ')
            .next()
            .is_some_and(|first| first.contains('='));
    if words {
        command.to_string()
    } else {
        quote(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The command the queued form hands to a shell is quoted for a POSIX shell, on every OS an agent's shell is one.
    #[test]
    fn answers_the_shared_cases_like_the_repo_guard() {
        let table: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../testdata/heavy-command-cases.json"
        ))
        .unwrap();
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join("atlas.yaml"),
            table["config"].as_str().unwrap(),
        )
        .unwrap();
        std::fs::create_dir(project.path().join("sub")).unwrap();
        let mut wrong = Vec::new();
        for c in table["cases"].as_array().unwrap() {
            let dir = project.path().join(c["dir"].as_str().unwrap_or(""));
            let got = queued_form(
                c["command"].as_str().unwrap(),
                &dir,
                c["env"]["ATLAS_HEAVY_JOB"].is_string(),
            );
            if got.as_ref().map(|q| q.command.as_str()) != c["queued"].as_str() {
                wrong.push(format!("{}: {got:?}", c["name"]));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }
}
