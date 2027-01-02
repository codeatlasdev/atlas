use anyhow::Result;
use atlas_core::crash;
use atlas_i18n::chrome;
use clap::{Parser, Subcommand};
use commands::AtlasCommand;
use std::ffi::OsString;

mod catalog;
mod cli_i18n;
mod commands;
mod numfmt;
mod screens;

#[derive(Debug, Parser)]
#[command(
    name = "atlas",
    about = "Atlas — dev environment orchestrator",
    version = env!("CARGO_PKG_VERSION"),
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Who is doing what in this repository, and the life of a change: start, check, land, remove
    Work {
        #[command(subcommand)]
        command: commands::work::WorkCommands,
    },

    /// Start the development environment TUI
    Dev(commands::dev::DevArgs),

    /// Ship a release to a server: atomic swap, health-gated restarts, auto-rollback
    Deploy(atlas_deploy::DeployArgs),

    /// Drive the project chats without the app: list, send, follow, answer, export
    Chat(commands::chat::ChatArgs),

    /// Inspect and drive Atlas Desktop terminals: ls, read, send, kill, wait
    Term(commands::term::TermArgs),

    /// Keep chats and crewmates of a project in folders
    Folder(commands::folder::FolderArgs),

    /// The other agents of this computer, and messages to them
    Agent(commands::agent::AgentArgs),

    /// One conversation of several agents and you
    Channel(commands::channel::ChannelArgs),

    // `bot` is the pre-rename name: kept (hidden) for scripts and docs written before Atlas Crew.
    /// Manage Atlas Crew servers (where crewmates run): install, login, status, logs
    #[command(alias = "bot")]
    Crew(commands::crew::CrewArgs),

    /// Wire atlas into your AI agent (omp, claude-code, codex): MCP server, skills, hooks
    Setup(commands::setup::SetupArgs),

    /// Open Atlas Desktop (installs the matching release on first run), its browser, files and diffs
    App(commands::desktop::DesktopArgs),

    /// What the computer is short of, who is using it, the queue of heavy jobs and the task cache
    Machine {
        #[command(subcommand)]
        command: commands::machine::MachineCommands,
    },

    /// Update atlas to the latest version
    #[command(alias = "up")]
    Update(commands::self_update::UpdateArgs),

    /// Check this machine: `--hygiene` finds orphaned Atlas processes and the disk Atlas owns
    Doctor(commands::doctor::DoctorArgs),

    /// Initialize atlas.yaml for the current project
    Init(commands::init::InitArgs),

    /// Clone a git repository, here or on another computer of yours, and add it
    Clone(commands::clone::CloneArgs),

    /// Validate atlas.yaml, explain or migrate it, print its JSON Schema or set the display language
    Config {
        #[command(subcommand)]
        command: commands::config::ConfigCommands,
    },

    /// Run the MCP server (stdio) so AI agents can read logs/status and control services
    #[command(hide = true)]
    Mcp(commands::mcp::McpArgs),

    /// Agent hook handler (event JSON on stdin, response JSON on stdout); run by the agent, not by hand
    #[command(hide = true)]
    Hook(commands::hook::HookArgs),

    /// Execution daemon behind Atlas Desktop (terminals, exec, fs); started by the app
    #[command(hide = true)]
    Hostd(Box<commands::hostd::HostdArgs>),

    /// The root services behind one Linux user per crewmate (spawn helper, provisioning); run by systemd
    #[command(hide = true, name = "crew-spawn")]
    CrewSpawn(commands::crew_spawn::CrewSpawnArgs),

    /// The fingerprint of a crash report, to look for its issue
    #[command(hide = true, name = "crash-fingerprint")]
    CrashFingerprint(commands::crash_fingerprint::CrashFingerprintArgs),

    /// Install atlas into ~/.atlas/bin and configure PATH
    #[command(hide = true)]
    Install(commands::install::InstallArgs),

    /// Remove atlas from this machine
    #[command(hide = true)]
    Uninstall(commands::uninstall::UninstallArgs),

    /// Manage CodeAtlas AI skills
    #[command(hide = true)]
    Skills {
        #[command(subcommand)]
        command: commands::skills::SkillsCommands,
    },

    /// Print version information
    #[command(hide = true)]
    Version(commands::version::VersionArgs),

    /// Symlink the installed atlas to the local debug build for in-repo testing
    #[command(hide = true)]
    Link(commands::link::LinkArgs),

    /// Restore the release binary after `atlas link`
    #[command(hide = true)]
    Unlink(commands::link::UnlinkArgs),
}

/// Whether the command line starts the hostd daemon. Only the daemon: a `hostd` command that is a client of it
/// (`--crew-pause`, `--reconcile`) keeps saying who runs it.
fn starts_hostd(mut args: impl Iterator<Item = OsString>) -> bool {
    if args.nth(1).is_none_or(|a| a != "hostd") {
        return false;
    }
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--dir" | "--takeover") => drop(args.next()),
            Some("--lab" | "--supervise" | "--supervised") => {}
            _ => return false,
        }
    }
    true
}

fn main() {
    atlas_core::sys::keep_handles();
    // The terminal keeper (#1568) is this binary under a hidden first argument, before anything else of `atlas`
    // starts: it is one small thread for as long as any terminal lives.
    #[cfg(unix)]
    if let Some(code) = atlas_host::keeper::run_if_asked() {
        std::process::exit(code);
    }
    // hostd serves the person. Started from an agent's shell (`atlas hostd`, `--reconcile`, an upgrade), it would hand
    // that agent's markers to every terminal it opens, and the person typing there would count as the agent.
    if starts_hostd(std::env::args_os()) {
        for marker in atlas_core::agents::agent_markers() {
            // SAFETY: first thing in `main`, before the runtime or any other thread exists.
            unsafe { std::env::remove_var(marker) };
        }
    }
    serve();
}

#[tokio::main]
async fn serve() {
    // Install panic hook in release builds so crashes produce a readable report
    // with a ready-to-run gh issue command. Skipped when RUST_BACKTRACE is set.
    crash::install_panic_hook();

    // A crewmate's `gh` is a link to this binary (`atlas_host::crew::gh_shim`): before any parsing, so it never
    // reads like an `atlas` command line.
    if atlas_host::crew::gh_shim::invoked_as(std::env::args_os().next().as_deref()) {
        std::process::exit(atlas_host::crew::gh_shim::run());
    }

    // The same for `docker`: a crewmate with no containers gets a clear error, one with them gets the real `docker`.
    if atlas_host::crew::docker_shim::invoked_as(std::env::args_os().next().as_deref()) {
        std::process::exit(atlas_host::crew::docker_shim::run());
    }

    if let Err(e) = run().await {
        chrome::report(&e);
        std::process::exit(1);
    }
}

/// What the command line asked for, after the path/typo decision.
#[derive(Debug)]
enum Action {
    /// `atlas --help`, or `atlas` alone where there is no terminal.
    Help,
    /// `atlas` alone.
    Home,
    /// `atlas <group> --help`
    GroupHelp(Vec<String>),
    /// `atlas --version`
    Version,
    /// `atlas -- <cmd…>`
    Adhoc(Vec<String>),
    /// `atlas <path>… [--json]`
    OpenPaths(Vec<OsString>, bool),
    /// `atlas --help --json`
    HelpJson,
    /// A command that does not exist and has a successor.
    Moved(catalog::Moved, bool),
    Command(Commands),
}

/// Parse `argv`. `atlas -- <cmd…>` (a leading `--`) is the ad-hoc command. A first word that is
/// not a subcommand opens as a path when it exists, is `.`/`..` or contains a path separator;
/// anything else falls through to clap, whose own "unrecognized subcommand" error (with its
/// "similar subcommand" tip) is the answer for a typo. Subcommands always win over a folder of
/// the same name: only a word clap does not know is ever tested as a path.
fn parse(argv: &[OsString]) -> Result<Action, clap::Error> {
    parse_with(argv, |w| std::path::Path::new(w).exists())
}

/// [`parse`] with the file-system check injected (`exists`), so the precedence is testable.
/// The group whose screen `argv` (already rewritten) asks for: `work --help`, `help machine queue`.
fn help_of(argv: &[OsString]) -> Option<Vec<String>> {
    let words: Vec<&str> = argv.iter().skip(1).filter_map(|a| a.to_str()).collect();
    let path = match words.split_first()? {
        (&"help", path) => path,
        _ => match words.split_last()? {
            (&("--help" | "-h"), path) => path,
            _ => return None,
        },
    };
    const SCREENS: &[&str] = &["work", "dev", "app", "machine"];
    let group = path.first().is_some_and(|w| SCREENS.contains(w));
    let leaf = {
        use clap::CommandFactory;
        let mut cmd = &Cli::command();
        for w in path {
            cmd = cmd.find_subcommand(w)?;
        }
        !cmd.has_subcommands()
    };
    (group && !leaf).then(|| path.iter().map(ToString::to_string).collect())
}

/// The command line as clap parses it, with the help of the migrated commands in the display
/// language (`cli_i18n`). `--help` and usage errors print in that language; nothing else changes.
fn command() -> clap::Command {
    use clap::CommandFactory;
    cli_i18n::localize(Cli::command(), atlas_core::lang::resolve())
}

fn parse_cli(argv: &[OsString]) -> Result<Cli, clap::Error> {
    use clap::FromArgMatches;
    let mut matches = command().try_get_matches_from(argv)?;
    Cli::from_arg_matches_mut(&mut matches)
}

fn parse_with(
    argv: &[OsString],
    exists: impl Fn(&OsString) -> bool,
) -> Result<Action, clap::Error> {
    use clap::CommandFactory;
    let words: Vec<String> = argv
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let asked_json = words.iter().any(|w| w == "--json");
    let rest: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| *w != "--json")
        .collect();
    match rest[..] {
        [] if !asked_json => return Ok(Action::Home),
        ["--help" | "-h" | "help"] if asked_json => return Ok(Action::HelpJson),
        ["--help" | "-h" | "help"] => return Ok(Action::Help),
        ["--version" | "-V"] => return Ok(Action::Version),
        _ => {}
    }
    // A lone word that is a folder opens it, whatever it is called.
    let folder = words.len() == 1 && argv.get(1).is_some_and(&exists);
    if let Some(moved) = catalog::moved(&words)
        && !folder
    {
        return Ok(Action::Moved(moved, asked_json));
    }
    let rewritten: Vec<OsString>;
    let argv = match catalog::rewrite(&words) {
        Some(new) => {
            rewritten = argv
                .first()
                .cloned()
                .into_iter()
                .chain(new.into_iter().map(OsString::from))
                .collect();
            &rewritten[..]
        }
        None => argv,
    };
    match argv.get(1) {
        Some(a) if a == "--" => {
            let cmd: Vec<String> = argv[2..]
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            return Ok(if cmd.is_empty() {
                Action::Help
            } else {
                Action::Adhoc(cmd)
            });
        }
        Some(w)
            if !w.to_string_lossy().starts_with('-')
                && w != "help"
                && Cli::command().find_subcommand(w).is_none()
                && commands::open::is_path_word(w, exists) =>
        {
            // What follows is more paths; a flag they do not have is clap's to refuse.
            let (flags, paths): (Vec<_>, Vec<_>) = argv[1..]
                .iter()
                .cloned()
                .partition(|w| w.to_string_lossy().starts_with('-'));
            if flags.iter().all(|f| f == "--json") {
                return Ok(Action::OpenPaths(paths, !flags.is_empty()));
            }
        }
        _ => {}
    }
    if let Some(path) = help_of(argv) {
        return Ok(Action::GroupHelp(path));
    }
    let parsed = match parse_cli(argv) {
        Ok(cli) => cli,
        Err(e) => {
            return match catalog::suggest(&words, &Cli::command()) {
                Some(moved) if e.kind() == clap::error::ErrorKind::InvalidSubcommand => {
                    Ok(Action::Moved(moved, asked_json))
                }
                _ => Err(e),
            };
        }
    };
    Ok(match parsed.command {
        None => Action::Help,
        Some(c) => Action::Command(c),
    })
}

fn print_help() -> Result<()> {
    let out = atlas_look::Out::stdout();
    print!("{}", screens::help(out, atlas_core::lang::resolve()));
    Ok(())
}

/// The actions that only print: the screens, the tree for agents and the answer to a wrong word.
fn show(screen: Action) -> Result<()> {
    match screen {
        Action::Help => return print_help(),
        Action::Home => {
            let out = atlas_look::Out::stdout();
            if !std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                return print_help();
            }
            let here = std::env::current_dir()?;
            let home = screens::Home::read(&here, commands::self_update::known_update());
            print!("{}", screens::home(out, atlas_core::lang::resolve(), &home));
            commands::self_update::spawn_background_check();
            return Ok(());
        }
        Action::GroupHelp(path) => {
            use clap::CommandFactory;
            let mut root = Cli::command();
            root.build();
            let lang = atlas_core::lang::resolve();
            match screens::group_help(atlas_look::Out::stdout(), lang, &root, &path) {
                Some(text) => print!("{text}"),
                None => command().print_help()?,
            }
            return Ok(());
        }
        Action::Version => {
            print!("{}", screens::version(atlas_look::Out::stdout()));
            return Ok(());
        }
        Action::HelpJson => {
            use clap::CommandFactory;
            println!("{}", catalog::json_tree(Cli::command()));
            return Ok(());
        }
        Action::Moved(moved, json) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "code": "cli.unknown_command",
                        "message": format!("`{}` is not a command", moved.typed),
                        "next": moved.next,
                    })
                );
            } else {
                let lang = atlas_core::lang::resolve();
                eprint!(
                    "{}",
                    screens::moved(atlas_look::Out::stderr(), lang, &moved)
                );
            }
            std::process::exit(2);
        }
        Action::Adhoc(_) | Action::OpenPaths(..) | Action::Command(_) => {}
    }
    Ok(())
}

async fn run() -> Result<()> {
    let command = match parse(&std::env::args_os().collect::<Vec<_>>()) {
        Ok(Action::Command(c)) => c,
        Ok(Action::Adhoc(argv)) => return commands::open::run_adhoc(&argv).await,
        Ok(Action::OpenPaths(words, json)) => return commands::open::open_paths(&words, json),
        Ok(screen) => return show(screen),
        Err(e) => chrome::exit_clap(e, atlas_core::lang::resolve()),
    };
    // Rust ignores SIGPIPE, so `atlas version | head` panics on the closed pipe. Short-lived
    // commands get the Unix default and end quietly; the socket servers (`dev`, `hostd`) keep
    // ignoring it so a client that hangs up is an EPIPE error, never a dead daemon.
    if !matches!(
        command,
        Commands::Dev(_) | Commands::Hostd(_) | Commands::CrewSpawn(_)
    ) && !matches!(
        &command,
        // The gate in front of a crewmate's MCP server forwards to a child that may end first: a write to it is an error it
        // reports as the child's exit code, never a death by SIGPIPE.
        Commands::Crew(a) if matches!(a.command, commands::crew::CrewCommands::McpGate(_))
    ) {
        atlas_core::sys::default_sigpipe();
    }

    let is_update = matches!(command, Commands::Update(_));
    // MCP is a long-lived stdio protocol and hooks are machine-to-machine (stdout is parsed
    // by the agent): no update check, no notices.
    let is_mcp = matches!(
        &command,
        Commands::Crew(a) if matches!(
            a.command,
            commands::crew::CrewCommands::GitCredential(_)
                | commands::crew::CrewCommands::Secret(_)
                | commands::crew::CrewCommands::McpExec(_)
                | commands::crew::CrewCommands::McpGate(_)
        )
    ) || matches!(
        &command,
        Commands::Mcp(_)
            | Commands::Hook(_)
            | Commands::Hostd(_)
            | Commands::CrewSpawn(_)
            | Commands::CrashFingerprint(_)
            | Commands::Term(_)
            | Commands::Chat(_)
            | Commands::Agent(_)
            | Commands::Channel(_)
            | Commands::Folder(_)
            | Commands::Clone(_)
            | Commands::Work { .. }
            | Commands::Machine { .. }
    ) || matches!(&command, Commands::Dev(a) if a.command.as_ref().is_some_and(|c| c.is_quiet()))
        || matches!(&command, Commands::App(a) if a.sub.as_ref().is_some_and(|c| c.is_quiet()));

    if !is_update && !is_mcp {
        commands::self_update::spawn_background_check();
    }

    match command {
        Commands::Work { command } => command.run().await?,
        Commands::Dev(args) => args.run().await?,
        Commands::Deploy(args) => args.run().await?,
        Commands::Chat(args) => args.run().await?,
        Commands::Agent(args) => args.run().await?,
        Commands::Channel(args) => args.run().await?,
        Commands::Folder(args) => args.run().await?,
        Commands::Term(args) => args.run().await?,
        Commands::Crew(args) => args.run().await?,
        Commands::Setup(args) => args.run().await?,
        Commands::App(args) => args.run().await?,
        Commands::Machine { command } => command.run().await?,
        Commands::Update(args) => args.run().await?,
        Commands::Doctor(args) => args.run().await?,
        Commands::Init(args) => args.run().await?,
        Commands::Clone(args) => args.run().await?,
        Commands::Config { command } => command.run()?,
        Commands::Mcp(args) => args.run().await?,
        Commands::Hook(args) => args.run().await?,
        Commands::Hostd(args) => (*args).run().await?,
        Commands::CrewSpawn(args) => args.run().await?,
        Commands::CrashFingerprint(args) => args.run().await?,
        Commands::Install(args) => args.run().await?,
        Commands::Uninstall(args) => args.run().await?,
        Commands::Skills { command } => command.run().await?,
        Commands::Version(args) => args.run().await?,
        Commands::Link(args) => args.run().await?,
        Commands::Unlink(args) => args.run().await?,
    }

    // The TUI is gone and its services are stopped: install an update the user accepted
    // in the "update when you quit" modal. Otherwise fall back to the exit banner.
    if atlas_tui::update_notice::on_exit_requested().is_some() {
        commands::update_prompt::run_on_exit_update().await;
    } else if !is_update && !is_mcp && std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        commands::self_update::print_update_notice();
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<OsString> {
        std::iter::once("atlas")
            .chain(words.iter().copied())
            .map(Into::into)
            .collect()
    }

    // Decision: subcommands always win. A folder named like a subcommand opens as `atlas ./dev`.
    #[test]
    fn a_subcommand_wins_over_a_folder_of_the_same_name() {
        // Every word "exists on disk", so a bare `dev` or `down` WOULD be a path if tested first.
        let everything_exists = |_: &OsString| true;
        assert!(matches!(
            parse_with(&argv(&["dev", "--status"]), everything_exists),
            Ok(Action::Command(Commands::Dev(_)))
        ));
        assert!(matches!(
            parse_with(&argv(&["down"]), everything_exists),
            Ok(Action::Command(Commands::Dev(_)))
        ));
        // The folder is reachable by spelling it as a path.
        assert!(matches!(
            parse_with(&argv(&["./dev"]), everything_exists),
            Ok(Action::OpenPaths(..))
        ));
    }

    // Decision: a non-subcommand word opens as a path only if it is `.`/`..`, has a separator,
    // or exists on disk.
    #[test]
    fn dot_dotdot_separator_and_existing_names_open_as_paths() {
        for w in [".", "..", "some/where", r"C:\some\where"] {
            assert!(
                matches!(parse(&argv(&[w])), Ok(Action::OpenPaths(..))),
                "{w}"
            );
        }
        // A bare name that exists on disk is a path; one that does not is a typo.
        let only_notes = |w: &OsString| w == "notes";
        assert!(matches!(
            parse_with(&argv(&["notes"]), only_notes),
            Ok(Action::OpenPaths(..))
        ));
        assert!(parse_with(&argv(&["nots"]), only_notes).is_err());
    }

    #[test]
    fn several_paths_open_together_and_only_json_goes_with_them() {
        match parse(&argv(&[".", "src/a.rs:3:7", "--json"])) {
            Ok(Action::OpenPaths(paths, true)) => assert_eq!(paths, [".", "src/a.rs:3:7"]),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse(&argv(&["."])),
            Ok(Action::OpenPaths(p, false)) if p == ["."]
        ));
        // Not opened as if the flag had not been there.
        assert!(!matches!(
            parse(&argv(&[".", "--wait"])),
            Ok(Action::OpenPaths(..))
        ));
    }

    // Decision: a word that is neither is answered with the command that was meant, else with clap's own error.
    #[test]
    fn a_typo_names_the_command_that_was_meant() {
        match parse(&argv(&["devv"])) {
            Ok(Action::Moved(m, false)) => assert_eq!(m.next, "atlas dev"),
            other => panic!("{other:?}"),
        }
        let err = parse(&argv(&["xyzzy"])).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn bare_atlas_is_home_and_dash_dash_collects_the_command() {
        assert!(matches!(parse(&argv(&[])), Ok(Action::Home)));
        assert!(matches!(parse(&argv(&["--help"])), Ok(Action::Help)));
        for group in [&["work", "--help"][..], &["help", "heavy"], &["dev", "-h"]] {
            assert!(
                matches!(parse(&argv(group)), Ok(Action::GroupHelp(_))),
                "{group:?}"
            );
        }
        match parse(&argv(&["--", "node", "-e", "x"])).unwrap() {
            Action::Adhoc(v) => assert_eq!(v, ["node", "-e", "x"]),
            other => panic!("{other:?}"),
        }
    }

    // Issue #202: export/import take the server first; secrets and rename are opt-in flags that default off,
    // and the selection repeats. Also under the hidden `atlas bot` alias.
    #[test]
    fn crew_export_and_import_parse_their_flags() {
        use commands::crew::CrewCommands as C;
        match parse(&argv(&["crew", "export", "me@box"])) {
            Ok(Action::Command(Commands::Crew(a))) => match a.command {
                C::Export(e) => {
                    assert_eq!(e.ssh_target, "me@box");
                    assert!(!e.with_secrets && e.output.is_none() && e.crewmates.is_empty());
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        match parse(&argv(&[
            "bot",
            "export",
            "me@box",
            "-o",
            "b.tar.gz",
            "--crewmate",
            "a",
            "--crewmate",
            "b",
            "--group",
            "g1",
            "--with-secrets",
        ])) {
            Ok(Action::Command(Commands::Crew(a))) => match a.command {
                C::Export(e) => {
                    assert_eq!(e.output.as_deref(), Some(std::path::Path::new("b.tar.gz")));
                    assert_eq!(e.crewmates, ["a", "b"]);
                    assert_eq!(e.groups, ["g1"]);
                    assert!(e.with_secrets);
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        match parse(&argv(&["crew", "import", "me@box", "b.tar.gz", "--rename"])) {
            Ok(Action::Command(Commands::Crew(a))) => match a.command {
                C::Import(i) => {
                    assert_eq!(i.ssh_target, "me@box");
                    assert_eq!(i.file, std::path::Path::new("b.tar.gz"));
                    assert!(i.rename);
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        assert!(
            parse(&argv(&["crew", "import", "me@box"])).is_err(),
            "the file is required"
        );
        assert!(parse(&argv(&["crew", "export"])).is_err());
    }

    // #356: a phone pairs with a crew server without a Mac or desktop: `atlas crew pair <ssh-target> [--port N]`
    // (and under the hidden `atlas bot` alias), which runs `atlas hostd --mobile-pair` on the server.
    #[test]
    fn crew_pair_takes_a_target_and_an_optional_ssh_port() {
        use commands::crew::CrewCommands as C;
        for w in ["crew", "bot"] {
            match parse(&argv(&[w, "pair", "me@server"])) {
                Ok(Action::Command(Commands::Crew(a))) => match a.command {
                    C::Pair(p) => {
                        assert_eq!((p.ssh_target.as_str(), p.ssh.port), ("me@server", 22))
                    }
                    other => panic!("{w} pair: {other:?}"),
                },
                other => panic!("{w} pair: {other:?}"),
            }
        }
        match parse(&argv(&["crew", "pair", "me@server", "--port", "2222"])) {
            Ok(Action::Command(Commands::Crew(a))) => match a.command {
                C::Pair(p) => assert_eq!(p.ssh.port, 2222),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        assert!(
            parse(&argv(&["crew", "pair"])).is_err(),
            "the target is required"
        );
        assert!(parse(&argv(&["crew", "pair", "me@server", "--port", "70000"])).is_err());
    }

    // The server side of it: `atlas hostd --mobile-pair` asks the running daemon for an invite, so it never
    // combines with the flags that stop, restart or replace it.
    #[test]
    fn hostd_mobile_pair_flag_is_exclusive() {
        let hostd = |flags: &[&str]| {
            let mut v = vec!["hostd"];
            v.extend_from_slice(flags);
            parse(&argv(&v))
        };
        match hostd(&["--mobile-pair", "--dir", "/d"]) {
            Ok(Action::Command(Commands::Hostd(h))) => assert!(h.mobile_pair),
            other => panic!("{other:?}"),
        }
        for bad in [
            &["--mobile-pair", "--stop"][..],
            &["--mobile-pair", "--status"],
            &["--mobile-pair", "--restart"],
            &["--mobile-pair", "--crew-pause"],
            &["--mobile-pair", "--lab"],
        ] {
            assert!(hostd(bad).is_err(), "{bad:?} should conflict");
        }
    }

    // Crew review P0, PR #106 (no kill switch): `atlas crew pause|resume <ssh-target>` exist, take the same
    // target as `status`, and keep working under the hidden `atlas bot` alias.
    #[test]
    fn crew_pause_and_resume_take_an_ssh_target() {
        use commands::crew::CrewCommands as C;
        for w in ["crew", "bot"] {
            match parse(&argv(&[w, "pause", "me@server"])) {
                Ok(Action::Command(Commands::Crew(a))) => match a.command {
                    C::Pause(t) => assert_eq!(t.ssh_target, "me@server"),
                    other => panic!("{w} pause: {other:?}"),
                },
                other => panic!("{w} pause: {other:?}"),
            }
        }
        match parse(&argv(&["crew", "resume", "me@server"])) {
            Ok(Action::Command(Commands::Crew(a))) => match a.command {
                C::Resume(t) => assert_eq!(t.ssh_target, "me@server"),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        // The target is required, like for `status`.
        assert!(parse(&argv(&["crew", "pause"])).is_err());
        assert!(parse(&argv(&["crew", "resume"])).is_err());
    }

    // The server side of those commands: `atlas hostd --crew-pause|--crew-resume`, one at a time,
    // never together with the flags that stop or restart the daemon.
    #[test]
    fn hostd_crew_pause_and_resume_flags_are_exclusive() {
        let hostd = |flags: &[&str]| {
            let mut v = vec!["hostd"];
            v.extend_from_slice(flags);
            parse(&argv(&v))
        };
        match hostd(&["--crew-pause", "--dir", "/d"]) {
            Ok(Action::Command(Commands::Hostd(h))) => {
                assert!(h.crew_pause && !h.crew_resume)
            }
            other => panic!("{other:?}"),
        }
        match hostd(&["--crew-resume"]) {
            Ok(Action::Command(Commands::Hostd(h))) => {
                assert!(h.crew_resume && !h.crew_pause)
            }
            other => panic!("{other:?}"),
        }
        for bad in [
            &["--crew-pause", "--crew-resume"][..],
            &["--crew-pause", "--stop"],
            &["--crew-resume", "--status"],
            &["--crew-pause", "--restart"],
        ] {
            assert!(hostd(bad).is_err(), "{bad:?} should conflict");
        }
    }

    // Issue #203: `atlas crew update <ssh-target> [--version X] [--rollback]`; the flags that cannot be combined
    // are refused by the parser, before any ssh.
    #[test]
    fn crew_update_takes_a_target_with_version_or_rollback() {
        use commands::crew::CrewCommands as C;
        let update = |a: &[&str]| {
            let mut v = vec!["crew", "update"];
            v.extend_from_slice(a);
            match parse(&argv(&v)) {
                Ok(Action::Command(Commands::Crew(c))) => match c.command {
                    C::Update(u) => Ok(u),
                    other => panic!("{other:?}"),
                },
                Ok(other) => panic!("{other:?}"),
                Err(e) => Err(e),
            }
        };
        let u = update(&["me@server"]).unwrap();
        assert_eq!(
            (u.ssh_target.as_str(), u.version, u.rollback),
            ("me@server", None, false)
        );
        let u = update(&["me@server", "--version", "1.5.2"]).unwrap();
        assert_eq!(u.version.as_deref(), Some("1.5.2"));
        assert!(update(&["me@server", "--rollback"]).unwrap().rollback);
        assert!(update(&[]).is_err());
        assert!(update(&["me@server", "--rollback", "--version", "1.5.2"]).is_err());
        assert!(update(&["me@server", "--rollback", "--binary", "/tmp/a"]).is_err());
    }

    // Decision (Atlas Bot -> Atlas Crew rename): scripts and crewmates set up before it keep working.
    // `atlas bot …` is `atlas crew …`, `atlas mcp --bot <id>` is `--crewmate <id>`, and neither shows
    // in help (docs/crew.md documents them as hidden aliases).
    #[test]
    fn pre_rename_bot_spellings_still_parse_and_stay_out_of_help() {
        let status = |w: &str| match parse(&argv(&[w, "status", "me@server"])) {
            Ok(Action::Command(Commands::Crew(a))) => match a.command {
                commands::crew::CrewCommands::Status(s) => s.ssh_target,
                other => panic!("{other:?}"),
            },
            other => panic!("{w}: {other:?}"),
        };
        assert_eq!(status("crew"), "me@server");
        assert_eq!(status("bot"), "me@server");
        for flag in ["--crewmate", "--bot"] {
            match parse(&argv(&["mcp", flag, "c1"])) {
                Ok(Action::Command(Commands::Mcp(m))) => {
                    assert_eq!(m.crewmate.as_deref(), Some("c1"))
                }
                other => panic!("{flag}: {other:?}"),
            }
        }
        use clap::CommandFactory as _;
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains("crew"), "{help}");
        assert!(
            !help.contains("bot"),
            "the old name leaked into help: {help}"
        );
    }
}
