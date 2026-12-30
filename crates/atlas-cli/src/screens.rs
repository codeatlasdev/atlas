//! The screens a person reads: `atlas`, `atlas --help`, a group's help, the version and the answer to a wrong word.

use std::path::Path;

use atlas_i18n::t_in;
use atlas_look::{Mark, Out};
use clap::{ArgAction, Command};

use crate::catalog::{GROUPS, Moved, WORK, visible};

/// Cells of the column of command names.
const NAMES: usize = 12;

fn say(lang: &str, key: &str) -> String {
    // i18n-keys: help_*
    atlas_i18n::lookup(lang, key, None).unwrap_or_else(|| key.to_string())
}

/// The one line about the command `path` (`work status`), empty when the catalog has none.
pub fn about(lang: &str, path: &[&str]) -> String {
    let key = format!("help_cmd_{}", path.join("_").replace('-', "_"));
    atlas_i18n::lookup(lang, &key, None).unwrap_or_default()
}

fn row(out: Out, name: &str, text: &str) -> String {
    let pad = " ".repeat(NAMES.saturating_sub(name.len()).max(1));
    out.fit(&format!("  {}{pad}{text}", out.accent(name)))
}

fn footer(out: Out, lang: &str, group: &str) -> String {
    let one = format!("atlas {} --help", out.accent(group));
    format!(
        "{}  {one}      {}  atlas help --json",
        out.dim(&say(lang, "help_about_one")),
        out.dim(&say(lang, "help_for_agents")),
    )
}

/// `atlas --help`.
pub fn help(out: Out, lang: &str) -> String {
    let folder = format!("<{}>", say(lang, "help_folder"));
    let head = [
        format!(
            "{} {}",
            out.strong("Atlas"),
            out.dim(env!("CARGO_PKG_VERSION"))
        ),
        say(lang, "help_about"),
        String::new(),
        format!(
            "atlas {}   {}",
            out.accent(&folder),
            out.dim(&say(lang, "help_open_path"))
        ),
    ];
    let mut text = out.logo(&head).trim_end().to_string();
    text.push('\n');
    for (group, commands) in GROUPS {
        text.push('\n');
        text.push_str(&out.strong(&say(lang, &format!("help_group_{group}"))));
        for c in commands {
            text.push('\n');
            text.push_str(&row(out, c, &about(lang, &[c])));
        }
        text.push('\n');
    }
    text.push('\n');
    text.push_str(&out.fit(&footer(out, lang, "work")));
    text.push('\n');
    text
}

/// The flags of `cmd` that `--help` shows, as `--name <VALUE>` and what they do.
fn options(out: Out, cmd: &Command) -> Vec<String> {
    let rows: Vec<[String; 2]> = cmd
        .get_arguments()
        .filter(|a| !a.is_hide_set() && !a.is_positional())
        .filter(|a| !matches!(a.get_action(), ArgAction::Help | ArgAction::Version))
        .filter_map(|a| {
            let mut name = format!("--{}", a.get_long()?);
            if a.get_action().takes_values() {
                let value = a.get_value_names().and_then(|n| n.first());
                let value = value.map_or_else(|| a.get_id().to_string(), ToString::to_string);
                name = format!("{name} <{}>", value.to_uppercase());
            }
            let help = a.get_help().map(ToString::to_string).unwrap_or_default();
            Some([
                out.accent(&name),
                help.lines().next().unwrap_or_default().to_string(),
            ])
        })
        .collect();
    out.columns(2, &rows)
}

/// `atlas <group> --help` for the groups of the map. `root` is the built tree; `None`: not one of them.
pub fn group_help(out: Out, lang: &str, root: &Command, path: &[String]) -> Option<String> {
    let first = path.first()?.as_str();
    if !["work", "dev", "app", "machine"].contains(&first) {
        return None;
    }
    let mut cmd = root;
    for word in path {
        cmd = cmd.find_subcommand(word)?;
    }
    visible(cmd).next()?;
    let words: Vec<&str> = path.iter().map(String::as_str).collect();
    let mut lines = vec![
        format!(
            "{}   {}",
            out.strong(&format!("atlas {}", words.join(" "))),
            about(lang, &words)
        ),
        String::new(),
    ];
    let line = |name: &str| {
        let mut of = words.clone();
        of.push(name);
        row(out, name, &about(lang, &of))
    };
    if words == ["work"] {
        for (section, commands) in WORK {
            lines.push(out.strong(&say(lang, &format!("help_section_{section}"))));
            lines.extend(commands.iter().map(|c| line(c)));
            lines.push(String::new());
        }
    } else {
        lines.extend(visible(cmd).map(|c| line(c.get_name())));
        lines.push(String::new());
    }
    let positionals: Vec<String> = cmd
        .get_positionals()
        .filter(|a| !a.is_hide_set())
        .filter_map(|a| a.get_value_names().and_then(|n| n.first()))
        .map(|n| format!("[{n}…]"))
        .collect();
    if !positionals.is_empty() {
        let usage = format!("atlas {} {}", words.join(" "), positionals.join(" "));
        lines.push(format!("  {}", out.accent(&usage)));
        lines.push(String::new());
    }
    let flags = options(out, cmd);
    if !flags.is_empty() {
        lines.push(out.strong(&say(lang, "help_options")));
        lines.extend(flags);
        lines.push(String::new());
    }
    let each = format!("atlas {} <command> --help", words.join(" "));
    lines.push(format!(
        "{}  {}",
        out.dim(&say(lang, "help_about_one")),
        each
    ));
    Some(lines.join("\n") + "\n")
}

/// The answer to a wrong word, with the command that was meant.
pub fn moved(out: Out, lang: &str, moved: &Moved) -> String {
    let typed = moved.typed.strip_prefix("atlas ").unwrap_or(&moved.typed);
    let said = t_in!(lang, "help_moved", command = typed);
    let meant: Vec<&str> = moved
        .next
        .split(' ')
        .skip(1)
        .take_while(|w| !w.starts_with(['-', '\'']))
        .collect();
    format!(
        "{}\n{}\n",
        out.line(Mark::Failed, &said),
        out.next(&moved.next, &about(lang, &meant))
    )
}

/// What `atlas` alone knows without asking anyone: only files of this machine.
#[derive(Debug, Default)]
pub struct Home {
    pub name: String,
    pub branch: Option<String>,
    pub running: usize,
    pub update: Option<String>,
}

impl Home {
    /// Of the folder `dir`; `update` is what the last background check found.
    pub fn read(dir: &Path, update: Option<String>) -> Self {
        let root = atlas_config::find_root(dir).unwrap_or_else(|| dir.to_path_buf());
        // One git call: the repository's `.git` (a worktree shares it) and the branch.
        let git = std::process::Command::new("git")
            .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .args(["--symbolic-full-name", "HEAD"])
            .current_dir(dir)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let mut lines = git.lines();
        let repository = lines.next().and_then(|d| Path::new(d).parent());
        let branch = lines
            .next()
            .and_then(|r| r.strip_prefix("refs/heads/"))
            .map(str::to_string);
        let running = atlas_tui::status::live_snapshot(&root)
            .map(|s| s.services.iter().filter(|s| s.state == "running").count())
            .unwrap_or_default();
        Self {
            name: repository
                .unwrap_or(&root)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            branch,
            running,
            update,
        }
    }
}

pub fn home(out: Out, lang: &str, home: &Home) -> String {
    let mut head = vec![match &home.branch {
        Some(b) => format!(
            "{}  {} {b}",
            out.strong(&home.name),
            out.dim(&say(lang, "help_on"))
        ),
        None => out.strong(&home.name),
    }];
    let mut facts: Vec<[String; 2]> = Vec::new();
    if home.running > 0 {
        let text = t_in!(lang, "help_running", count = home.running);
        facts.push([
            format!("{} {text}", out.mark(Mark::Live)),
            out.dim("atlas dev"),
        ]);
    }
    if let Some(v) = &home.update {
        let text = t_in!(lang, "help_out", version = v.as_str());
        facts.push([
            format!("{} {text}", out.accent("↑")),
            out.dim("atlas update"),
        ]);
    }
    head.extend(out.columns(0, &facts));
    let ways: Vec<[String; 2]> = [
        ("atlas .", "help_open_folder"),
        ("atlas --help", "help_all"),
    ]
    .map(|(c, key)| [out.accent(c), out.dim(&say(lang, key))])
    .into();
    let top = out.logo(&head);
    format!(
        "{}\n\n{}\n",
        top.trim_end(),
        out.columns(0, &ways).join("\n")
    )
}

/// `atlas --version`: the logo only for a person; a script reads `atlas <version>`.
pub fn version(out: Out) -> String {
    let version = env!("CARGO_PKG_VERSION");
    if out.depth == atlas_look::Depth::None {
        return format!("atlas {version}\n");
    }
    let head = [format!("{} {}", out.strong("Atlas"), out.dim(version))];
    out.logo(&head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn built() -> Command {
        let mut root = crate::Cli::command();
        root.build();
        root
    }

    #[test]
    fn the_help_is_one_screen_in_both_languages() {
        for lang in ["en", "pt-BR"] {
            let help = help(Out::plain(), lang);
            assert!(help.lines().count() <= 40, "{lang}:\n{help}");
            assert!(help.lines().all(|l| atlas_look::cells(l) <= 100), "{help}");
            assert!(!help.contains("help_"), "a message is missing: {help}");
            assert!(!help.contains('…'), "a line was cut: {help}");
        }
        assert_ne!(help(Out::plain(), "en"), help(Out::plain(), "pt-BR"));
    }

    /// Every command a group's screen lists says what it does, whole.
    #[test]
    fn each_group_screen_says_what_every_command_does() {
        let root = built();
        for path in [
            "work",
            "dev",
            "dev proxy",
            "app",
            "app browser",
            "machine",
            "machine queue",
            "machine cache",
        ] {
            let path: Vec<String> = path.split(' ').map(str::to_string).collect();
            let mut cmd = &root;
            for word in &path {
                cmd = cmd.find_subcommand(word).unwrap();
            }
            for lang in ["en", "pt-BR"] {
                let shown = group_help(Out::plain(), lang, &root, &path).unwrap();
                assert!(!shown.contains("help_"), "{shown}");
                for c in visible(cmd) {
                    let mut of: Vec<&str> = path.iter().map(String::as_str).collect();
                    of.push(c.get_name());
                    let text = about(lang, &of);
                    assert!(!text.is_empty(), "{of:?} has no line in {lang}");
                    assert!(shown.contains(&text), "{of:?}:\n{shown}");
                }
            }
        }
        // The life of a change, every command once.
        let listed: usize = WORK.iter().map(|(_, c)| c.len()).sum();
        let work = root.find_subcommand("work").unwrap();
        assert_eq!(listed, visible(work).count());
    }

    /// A worktree's folder is named after its branch: the person knows the repository by its name.
    #[test]
    fn home_names_the_repository_from_any_of_its_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("shop");
        let wt = tmp.path().join("feat-x");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=a",
                    "-c",
                    "user.email=a@b",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success();
            assert!(ok, "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/x",
            wt.to_str().unwrap(),
        ]);
        let home = Home::read(&wt, None);
        assert_eq!(
            (home.name.as_str(), home.branch.as_deref()),
            ("shop", Some("feat/x"))
        );
    }

    #[test]
    fn home_shows_only_what_there_is() {
        let quiet = home(
            Out::plain(),
            "en",
            &Home {
                name: "shop".into(),
                ..Default::default()
            },
        );
        assert!(
            !quiet.contains("running") && !quiet.contains("atlas update"),
            "{quiet}"
        );
        let busy = home(
            Out::plain(),
            "en",
            &Home {
                name: "shop".into(),
                branch: Some("feat/x".into()),
                running: 3,
                update: Some("9.0.0".into()),
            },
        );
        for must in [
            "shop",
            "feat/x",
            "3 services running",
            "9.0.0 is out",
            "atlas update",
        ] {
            assert!(busy.contains(must), "{must}:\n{busy}");
        }
    }
}
