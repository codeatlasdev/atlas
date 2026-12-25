//! The commands a project declares heavy (`heavy: true` on an action of its atlas.yaml), run directly by an agent: the
//! answer is the same command through the machine queue. The repo guard has the same rules
//! (`scripts/lib/agent-guard/heavy.ts`); `testdata/heavy-command-cases.json` holds them together.

use std::path::Path;

use super::changes::segments;

/// The command through the queue for `command` run in `dir`, or `None` when nothing in it is declared heavy.
/// `in_job`: the caller already holds a slot (`ATLAS_HEAVY_JOB`), so there is nothing more to queue.
pub(crate) fn queued_form(command: &str, dir: &Path, in_job: bool) -> Option<String> {
    if in_job {
        return None;
    }
    let line = commands(command)
        .into_iter()
        .map(bare)
        .collect::<Option<Vec<_>>>()?;
    let mut at = dir.to_path_buf();
    for (i, words) in line.iter().enumerate() {
        if let Some(label) = declared(&at).into_iter().find_map(|(label, command)| {
            let run = commands(&command)
                .into_iter()
                .map(bare)
                .collect::<Option<Vec<_>>>()?;
            runs_at(&line, i, &run).then_some(label)
        }) {
            return Some(format!(
                "atlas run --heavy --label {} -- {}",
                quote(&label),
                argument(command.trim())
            ));
        }
        if let [cd, to, ..] = words.as_slice()
            && cd == "cd"
        {
            at = at.join(to);
        }
    }
    None
}

/// What a refusal says, `queued` being [`queued_form`]'s answer.
pub(super) fn refusal(queued: &str) -> String {
    format!(
        "refused: this is a heavy command of the project (heavy: true in atlas.yaml). Run it through the machine queue:\n  {queued}"
    )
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

/// A simple command without what only runs it; `None` when it already names its slot.
fn bare(words: Vec<String>) -> Option<Vec<String>> {
    let mut i = 0;
    let skip_flags = |i: &mut usize, with_value: &[&str]| {
        while let Some(f) = words.get(*i).filter(|w| w.starts_with('-')) {
            *i += if with_value.contains(&f.as_str()) {
                2
            } else {
                1
            };
        }
    };
    while let Some(w) = words.get(i).map(String::as_str) {
        if w.starts_with("ATLAS_HEAVY_JOB=") {
            return None;
        }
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
            _ if assignment => i += 1,
            _ => break,
        }
    }
    Some(words.into_iter().skip(i).collect())
}

/// `run`'s commands appear one after the other from `at`, the last one possibly with more arguments.
fn runs_at(line: &[Vec<String>], at: usize, run: &[Vec<String>]) -> bool {
    let Some((last, before)) = run.split_last() else {
        return false;
    };
    !last.is_empty()
        && line.get(at..at + before.len()) == Some(before)
        && line
            .get(at + before.len())
            .is_some_and(|got| got.starts_with(last))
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
            if got.as_deref() != c["queued"].as_str() {
                wrong.push(format!("{}: {got:?}", c["name"]));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }
}
