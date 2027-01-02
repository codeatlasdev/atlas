//! The one table of the command line: which group each command is in, what changes something and which exit codes it
//! adds. The help screens, `atlas help --json` and the answer to a wrong word are written from it;
//! the tests below fail for a command the table, the JSON contract or `docs/cli.md` does not know.

mod tree;
mod words;

pub use tree::json_tree;
pub(crate) use words::ALONE;
pub use words::{Moved, moved, rewrite, suggest};

use clap::Command;

/// The headings of `atlas --help` and what is under each, in order. The words are `help_group_<id>` and
/// `help_cmd_<name>`.
pub const GROUPS: [(&str, &[&str]); 4] = [
    ("work", &["work", "dev", "deploy"]),
    (
        "agents",
        &[
            "agent", "chat", "channel", "folder", "term", "crew", "setup",
        ],
    ),
    ("computer", &["app", "machine", "update", "doctor"]),
    ("project", &["init", "clone", "config"]),
];

/// The life of a change, as `atlas work --help` groups it (`help_section_<id>`).
pub const WORK: [(&str, &[&str]); 5] = [
    ("see", &["status", "affected"]),
    ("start", &["new", "path"]),
    ("while", &["run", "save", "check", "claim", "known"]),
    ("deliver", &["land", "done", "hold", "release"]),
    ("tidy", &["restore", "clean"]),
];

/// Commands that only look. Every command that runs is here or in [`WRITES`].
#[cfg(test)]
const READS: &[&str] = &[
    "crew github",
    "crew places",
    "machine ls",
    "agent",
    "agent ls",
    "agent read",
    "agent roles",
    "app browser screenshot",
    "app browser snapshot",
    "app capture status",
    "app debug a11y",
    "app debug contrast",
    "app debug info",
    "app debug logs",
    "app debug perf",
    "app debug shot",
    "app debug state",
    "app debug wait",
    "channel",
    "channel ls",
    "channel read",
    "chat commands",
    "chat export",
    "chat follow",
    "chat list",
    "chat models",
    "chat sessions",
    "folder list",
    "config check",
    "config explain",
    "config schema",
    "crew agui list",
    "crew audit export",
    "crew audit key",
    "crew audit verify",
    "crew browsers status",
    "crew capabilities",
    "crew containers",
    "crew dry-run",
    "crew invites",
    "crew logs",
    "crew members",
    "crew members list",
    "crew members presence",
    "crew members roles",
    "crew prs ready",
    "crew replays",
    "crew resources",
    "crew secrets list",
    "crew status",
    "crew toolchain status",
    "crew value",
    "crew voice status",
    "deploy history",
    "deploy logs",
    "deploy status",
    "dev proxy status",
    "dev status",
    "dev url",
    "machine cache status",
    "machine incidents",
    "machine queue check",
    "machine queue status",
    "machine queue wait",
    "machine status",
    "machine why",
    "term ls",
    "term read",
    "term wait",
    "work affected",
    "work path",
    "work status",
];

/// Commands that can change something: files, processes, a server, another agent.
const WRITES: &[&str] = &[
    "agent crew",
    "crew create",
    "machine add",
    "machine remove",
    "machine rename",
    "machine sessions",
    "machine share",
    "agent ask",
    "agent start",
    "agent stop",
    "channel add",
    "channel create",
    "channel delete",
    "channel leave",
    "channel send",
    "channel stop",
    "chat tell",
    "folder create",
    "folder delete",
    "folder move",
    "folder pin",
    "folder rename",
    "folder unpin",
    "agent inbox",
    "agent quiet",
    "agent reply",
    "agent send",
    "agent wait",
    "app",
    "app browser click",
    "app browser fill",
    "app browser goto",
    "app capture shot",
    "app capture start",
    "app capture stop",
    "app debug click",
    "app debug eval",
    "app debug gesture-record",
    "app debug gesture-replay",
    "app debug hide",
    "app debug kill-web-process",
    "app debug record",
    "app debug resize",
    "app debug type",
    "app diff",
    "app open",
    "app record",
    "chat answer",
    "chat aside",
    "chat delete",
    "chat open",
    "chat queue",
    "chat send",
    "chat stop",
    "chat switch",
    "chat trust",
    "clone",
    "config lang",
    "config migrate",
    "crew agui",
    "crew agui create",
    "crew agui revoke",
    "crew audit accept",
    "crew browsers install",
    "crew eval",
    "crew export",
    "crew first-mate",
    "crew import",
    "crew install",
    "crew invite",
    "crew login",
    "crew members add",
    "crew members assign",
    "crew members link-telegram",
    "crew members project",
    "crew members remove",
    "crew members set",
    "crew pair",
    "crew pause",
    "crew prs merge",
    "crew prs watch",
    "crew record",
    "crew resources set",
    "crew resume",
    "crew secrets mode",
    "crew secrets restore",
    "crew secrets revoke",
    "crew task notify",
    "crew task unblock",
    "crew toolchain sync",
    "crew uninstall",
    "crew update",
    "crew voice install",
    "deploy",
    "deploy rollback",
    "dev",
    "dev proxy alias",
    "dev proxy start",
    "dev proxy stop",
    "dev proxy trust",
    "dev share",
    "dev stop",
    "doctor",
    "init",
    "machine cache clear",
    "machine cache gc",
    "setup",
    "setup claude-code",
    "setup codex",
    "setup omp",
    "setup opencode",
    "term kill",
    "term resume-with",
    "term return",
    "term run",
    "term send",
    "update",
    "update channel",
    "work check",
    "work clean",
    "work done",
    "work land",
    "work new",
    "work restore",
    "work run",
    "work save",
    "work claim",
    "work hold",
    "work known",
    "work release",
];

/// What every command's exit code means; [`EXITS`] adds to it.
const EXIT_CODES: [(u8, &str); 4] = [
    (0, "done"),
    (1, "refused or failed"),
    (2, "usage"),
    (75, "a wait ran out"),
];

const SETUP_CHECK: &[(u8, &str)] = &[
    (1, "--check: not set up"),
    (2, "--check: set up by a different atlas"),
];

/// Codes a command adds or means differently; `x *` is every command under `x`.
const EXITS: &[(&str, &[(u8, &str)])] = &[
    (
        "chat *",
        &[
            (3, "no such chat, turn or engine"),
            (4, "hostd is not running or too old"),
            (5, "not allowed to an agent"),
            (6, "the folder is not trusted"),
            (7, "the chat cannot take it now"),
            (8, "the message was not sent"),
            (9, "the turn was stopped"),
        ],
    ),
    ("clone", &[(130, "interrupted: what it made is removed")]),
    ("config explain", &[(3, "no such service")]),
    (
        "crew audit verify",
        &[(3, "the pinned head is proven only in part")],
    ),
    ("crew dry-run", &[(3, "the decision changed")]),
    ("dev", &[(3, "--status: atlas dev is not running")]),
    ("dev status", &[(3, "atlas dev is not running")]),
    ("dev proxy trust", &[(2, "a person has to run it")]),
    ("setup claude-code", SETUP_CHECK),
    ("setup codex", SETUP_CHECK),
    ("setup omp", SETUP_CHECK),
    ("setup opencode", SETUP_CHECK),
    ("term kill", &[(3, "not closed: ending it would lose work")]),
    (
        "term run",
        &[(
            124,
            "stopped by --timeout; any other code is the command's own",
        )],
    ),
    ("term wait", &[(2, "the wait ran out")]),
    ("dev url", &[(3, "no such service")]),
];

/// Its exit code is the one of the command it runs.
const PASSES_EXIT_CODE: &[&str] = &["work run"];

/// Whether `cmd` does something by itself, not only hold other commands.
pub fn runs(cmd: &Command) -> bool {
    !cmd.is_subcommand_required_set() || !cmd.has_subcommands()
}

pub fn visible(cmd: &Command) -> impl Iterator<Item = &Command> {
    cmd.get_subcommands()
        .filter(|s| !s.is_hide_set() && s.get_name() != "help")
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn tree() -> Command {
        let mut root = crate::Cli::command();
        root.build();
        root
    }

    /// Every command that runs and that `--help` shows, as `wt new`.
    fn commands() -> Vec<(String, Command)> {
        fn walk(cmd: &Command, path: &str, out: &mut Vec<(String, Command)>) {
            if runs(cmd) {
                out.push((path.to_string(), cmd.clone()));
            }
            for s in visible(cmd) {
                walk(s, &format!("{path} {}", s.get_name()), out);
            }
        }
        let mut out = Vec::new();
        for c in visible(&tree()) {
            walk(c, c.get_name(), &mut out);
        }
        out
    }

    #[test]
    fn every_visible_command_has_a_group_and_every_group_entry_exists() {
        let mut shown: Vec<String> = visible(&tree()).map(|c| c.get_name().to_string()).collect();
        let mut grouped: Vec<String> = GROUPS
            .iter()
            .flat_map(|(_, c)| c.iter().map(ToString::to_string))
            .collect();
        shown.sort();
        grouped.sort();
        assert_eq!(grouped, shown);
    }

    #[test]
    fn every_command_says_whether_it_changes_something_and_the_table_names_no_other() {
        let mut listed: Vec<&str> = READS.iter().chain(WRITES).copied().collect();
        listed.sort_unstable();
        let mut real: Vec<String> = commands().into_iter().map(|(p, _)| p).collect();
        real.sort();
        assert_eq!(listed, real);
        for (path, _) in EXITS {
            let under = path.strip_suffix('*');
            assert!(
                real.iter()
                    .any(|p| under.map_or(p == path, |u| p.starts_with(u))),
                "{path}"
            );
        }
    }

    /// One contract: `--json`, except where there is a window or a screen. The second list is what is still owed;
    /// a new command goes in neither.
    #[test]
    fn a_command_without_json_is_on_a_list() {
        /// Opens a window, a screen or a stdio session, or prints JSON with no flag.
        const WINDOW: &[&str] = &["app", "config schema", "dev"];
        const OWED: &[&str] = &[
            "crew browsers install",
            "crew browsers status",
            "crew export",
            "crew import",
            "crew install",
            "crew login",
            "crew logs",
            "crew pair",
            "crew pause",
            "crew record",
            "crew resume",
            "crew uninstall",
            "crew update",
            "crew value",
            "crew voice install",
            "crew voice status",
            "deploy logs",
            "dev proxy stop",
        ];
        let mut without: Vec<String> = commands()
            .into_iter()
            .filter(|(p, c)| {
                !c.get_arguments().any(|a| a.get_long() == Some("json"))
                    && !["app debug ", "app capture ", "app record"]
                        .iter()
                        .any(|d| p.starts_with(d))
            })
            .map(|(p, _)| p)
            .collect();
        without.sort();
        let mut allowed: Vec<&str> = WINDOW.iter().chain(OWED).copied().collect();
        allowed.sort_unstable();
        assert_eq!(without, allowed);
    }

    #[test]
    fn every_command_has_a_section_in_the_cli_reference() {
        let docs = include_str!("../../../../docs/cli.md");
        for (_, commands) in GROUPS {
            for c in commands {
                let found = docs.lines().filter(|l| l.starts_with("## ")).any(|l| {
                    l.contains(&format!("`atlas {c}`")) || l.contains(&format!("`atlas {c} "))
                });
                assert!(found, "docs/cli.md has no `## `atlas {c}`` section");
            }
        }
    }
}
