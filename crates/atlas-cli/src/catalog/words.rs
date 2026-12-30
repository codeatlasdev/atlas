//! What happens to the words before clap reads them, and to a word it does not know.

use atlas_core::heavy::sh_quote;
use clap::Command;

use super::{GROUPS, WORK, visible};

/// What a group typed alone does: never an error.
pub(crate) const ALONE: &[(&[&str], &str)] = &[
    (&["work"], "status"),
    (&["machine"], "status"),
    (&["machine", "queue"], "status"),
    (&["machine", "cache"], "status"),
    (&["dev", "proxy"], "status"),
    (&["app", "browser"], "snapshot"),
    (&["config"], "check"),
    (&["chat"], "list"),
    (&["term"], "ls"),
    (&["crew"], "--help"),
];

/// Words that were released and moved: they are rewritten before parsing and keep working.
const OLD: &[(&str, &[&str])] = &[
    ("run", &["work", "run"]),
    ("wt", &["work"]),
    ("heavy", &["machine", "queue"]),
    ("cache", &["machine", "cache"]),
    ("proxy", &["dev", "proxy"]),
    ("url", &["dev", "url"]),
    ("share", &["dev", "share"]),
    ("down", &["dev", "stop"]),
    ("desktop", &["app"]),
    ("browser", &["app", "browser"]),
    // `atlas file open|diff`
    ("file", &["app"]),
];

/// `atlas wt create --name x --base main` as `atlas work new x --from main --open`: it always opened in the app.
fn old_create(rest: &[String]) -> Vec<String> {
    let (mut name, mut out) = (None, Vec::new());
    let mut words = rest.iter();
    while let Some(w) = words.next() {
        match w.as_str() {
            "--name" => name = words.next().filter(|n| !n.is_empty()).cloned(),
            "--base" => {
                out.push("--from".to_string());
                out.extend(words.next().cloned());
            }
            w => out.push(w.to_string()),
        }
    }
    out.push("--open".into());
    name.into_iter().chain(out).collect()
}

/// The words after `atlas` as the parser takes them: old spellings become the new ones and a group alone gets what it
/// does. `None`: as typed.
pub fn rewrite(words: &[String]) -> Option<Vec<String>> {
    let help = usize::from(words.first().is_some_and(|w| w == "help"));
    let mut out = words.to_vec();
    let mut changed = false;
    if let Some((old, new)) = words
        .get(help)
        .and_then(|w| OLD.iter().find(|(old, _)| old == w))
    {
        // `--json` was accepted before the subcommand of these.
        let mut rest = words[help + 1..].to_vec();
        let flags = rest.iter().take_while(|w| *w == "--json").count();
        let flags: Vec<String> = rest.drain(..flags).collect();
        if *old == "wt" {
            match rest.first().map(String::as_str) {
                Some("create") => {
                    let args = old_create(&rest[1..]);
                    rest.truncate(1);
                    rest[0] = "new".into();
                    rest.extend(args);
                }
                Some("rm") => rest[0] = "done".into(),
                Some("gc") => rest[0] = "clean".into(),
                _ => {}
            }
        }
        rest.extend(flags);
        out = words[..help]
            .iter()
            .cloned()
            .chain(new.iter().map(ToString::to_string))
            .chain(rest)
            .collect();
        changed = true;
    }
    if help == 0
        && let Some((path, sub)) = ALONE.iter().find(|(path, _)| {
            out.len() >= path.len()
                && out.iter().zip(*path).all(|(a, b)| a == b)
                && out[path.len()..]
                    .iter()
                    .all(|w| w.starts_with('-') && w != "--help" && w != "-h")
        })
    {
        out.insert(path.len(), sub.to_string());
        changed = true;
    }
    changed.then_some(out)
}

/// A command that does not exist (any more) but that somebody types from memory, and the one to run instead.
#[derive(Debug, PartialEq, Eq)]
pub struct Moved {
    pub typed: String,
    pub next: String,
}

/// Words that exist only under `atlas work`.
const UNDER_WORK: &[&str] = &[
    "status", "check", "land", "affected", "new", "path", "save", "done", "restore", "clean",
    "adopt",
];

fn line(words: &[String]) -> String {
    let quoted = words.iter().map(|w| {
        let plain = w
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:".contains(c));
        if plain { w.clone() } else { sh_quote(w) }
    });
    std::iter::once("atlas".to_string())
        .chain(quoted)
        .collect::<Vec<_>>()
        .join(" ")
}

/// `words`: the command line after `atlas`. For words that never were commands where they are typed.
pub fn moved(words: &[String]) -> Option<Moved> {
    let rest: Vec<String> = words.iter().filter(|w| *w != "--json").cloned().collect();
    let (first, more) = rest.split_first()?;
    let new: Vec<String> = match first.as_str() {
        "self-update" => std::iter::once("update".to_string())
            .chain(more.iter().cloned())
            .collect(),
        "worktree" | "worktrees" => {
            let as_wt: Vec<String> = std::iter::once("wt".to_string())
                .chain(more.iter().cloned())
                .collect();
            rewrite(&as_wt)?
                .into_iter()
                .filter(|w| !(more.is_empty() && w == "status") && w != "--open")
                .collect()
        }
        w if UNDER_WORK.contains(&w) => std::iter::once("work".to_string())
            .chain(rest.iter().cloned())
            .collect(),
        _ => return None,
    };
    Some(Moved {
        typed: line(&rest[..1]),
        next: line(&new),
    })
}

/// How many single edits (a swap of two neighbours is one) turn `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let same = usize::from(a[i - 1] != b[j - 1]);
                let mut best = (d[i - 1][j - 1] + same)
                    .min(d[i - 1][j] + 1)
                    .min(d[i][j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(d[i - 2][j - 2] + 1);
                }
                best
            };
        }
    }
    d[a.len()][b.len()]
}

/// Every visible command under `cmd`, in the order of the tables.
fn paths(cmd: &Command, prefix: &[String], out: &mut Vec<Vec<String>>) {
    let mut under: Vec<&Command> = visible(cmd).collect();
    let order: Vec<&str> = GROUPS
        .iter()
        .chain(&WORK)
        .flat_map(|(_, c)| c.iter().copied())
        .collect();
    under.sort_by_key(|c| order.iter().position(|o| *o == c.get_name()));
    for c in under {
        let mut path = prefix.to_vec();
        path.push(c.get_name().to_string());
        out.push(path.clone());
        paths(c, &path, out);
    }
}

/// The command that was meant by a word that is not one, looked for beside it first and then everywhere.
pub fn suggest(words: &[String], root: &Command) -> Option<Moved> {
    let words = rewrite(words).unwrap_or_else(|| words.to_vec());
    let mut node = root;
    let mut seen = Vec::new();
    let unknown = loop {
        let word = words
            .iter()
            .filter(|w| !w.starts_with('-'))
            .nth(seen.len())?;
        match node.find_subcommand(word) {
            Some(next) => {
                node = next;
                seen.push(next.get_name().to_string());
            }
            None => break word,
        }
    };
    let close = (unknown.chars().count() / 3).clamp(1, 2);
    let mut beside = Vec::new();
    paths(node, &seen, &mut beside);
    let mut anywhere = Vec::new();
    paths(root, &[], &mut anywhere);
    let best = |list: Vec<Vec<String>>| {
        list.into_iter()
            .map(|p| (distance(p.last().map_or("", String::as_str), unknown), p))
            .filter(|(d, _)| *d <= close)
            // The first of the closest, the shallowest before the deeper.
            .min_by_key(|(d, p)| (*d, p.len()))
    };
    let (_, meant) = best(beside)
        .filter(|(_, p)| p.len() == seen.len() + 1)
        .or_else(|| best(anywhere))?;
    seen.push(unknown.clone());
    Some(Moved {
        typed: line(&seen),
        next: line(&meant),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    fn tree() -> Command {
        let mut root = crate::Cli::command();
        root.build();
        root
    }

    #[test]
    fn an_old_spelling_is_rewritten_and_a_group_alone_does_something() {
        for (typed, parsed) in [
            (
                "run --heavy -- cargo test",
                "work run --heavy -- cargo test",
            ),
            ("wt --json ls", "work ls --json"),
            (
                "wt create --repo /r --name fix --base main",
                "work new fix --repo /r --from main --open",
            ),
            ("wt rm fix", "work done fix"),
            ("wt gc --apply", "work clean --apply"),
            ("wt", "work status"),
            ("wt --help", "work --help"),
            ("help heavy", "help machine queue"),
            ("heavy status --json", "machine queue status --json"),
            ("cache gc", "machine cache gc"),
            ("proxy trust", "dev proxy trust"),
            ("url api --json", "dev url api --json"),
            ("share api", "dev share api"),
            ("down --json", "dev stop --json"),
            ("desktop --status", "app --status"),
            ("browser click @e1", "app browser click @e1"),
            ("file --json open a.rs", "app open a.rs --json"),
            ("work", "work status"),
            ("work --json", "work status --json"),
            ("machine", "machine status"),
            ("machine queue", "machine queue status"),
            ("dev proxy", "dev proxy status"),
            ("term --json", "term ls --json"),
            ("crew", "crew --help"),
        ] {
            let got = rewrite(&words(typed)).map(|w| w.join(" "));
            assert_eq!(got.as_deref(), Some(parsed), "{typed}");
        }
        for same in [
            "work status",
            "dev --status",
            "dev api",
            "crew status x",
            "app",
        ] {
            assert_eq!(rewrite(&words(same)), None, "{same}");
        }
    }

    #[test]
    fn a_wrong_word_is_answered_with_the_command_that_was_meant() {
        let next = |line: &str| {
            moved(&words(line))
                .or_else(|| suggest(&words(line), &tree()))
                .map(|m| m.next)
        };
        for (typed, run) in [
            ("status --json", "atlas work status"),
            ("affected", "atlas work affected"),
            ("new fix", "atlas work new fix"),
            ("worktree", "atlas work"),
            ("worktree remove", "atlas work remove"),
            ("worktree rm fix", "atlas work done fix"),
            ("self-update --check", "atlas update --check"),
            ("stauts", "atlas work status"),
            ("work stauts", "atlas work status"),
            ("machine stauts", "atlas machine status"),
            ("delpoy", "atlas deploy"),
        ] {
            assert_eq!(next(typed).as_deref(), Some(run), "{typed}");
        }
        for fine in ["work new x", "xyzzy"] {
            assert_eq!(next(fine), None, "{fine}");
        }
    }
}
