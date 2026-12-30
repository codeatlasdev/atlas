//! The words `atlas` prints around a message for a person: `error:`, `warning:`, `caused by:` and the `tip:` of a usage
//! error, in the display language (`cli_chrome`). The message after them is the command's own text.
//!
//! Human output only: a program never parses these lines (`--json`, MCP, `--progress json` and the `hint:` / `error:`
//! lines the desktop reads from `crew install` stay English; `atlas-cli/tests/machine_output.rs`). Shared by every
//! binary (`atlas`, `atlas-deploy`).

use crate::{t, t_in};
use atlas_look::{Mark, Out};
use clap::error::{ContextKind, ContextValue, ErrorKind};
use std::io::IsTerminal;

/// How stderr is drawn when a person reads it: a terminal, or colour asked for. `None` for a pipe, where the words
/// stay `error:` / `caused by:`: a program reads those (the desktop, over ssh).
pub fn drawn() -> Option<Out> {
    let out = Out::stderr();
    (out.depth != atlas_look::Depth::None || std::io::stderr().is_terminal()).then_some(out)
}

/// What starts an error line: the failure mark for a person, `error:` over a pipe.
pub fn error() -> String {
    drawn().map_or_else(
        || t!("cli_chrome_error"),
        |out| format!("  {}", out.mark(Mark::Failed)),
    )
}

/// What starts a warning line.
pub fn warning() -> String {
    drawn().map_or_else(
        || t!("cli_chrome_warning"),
        |out| format!("  {}", out.mark(Mark::Needs)),
    )
}

/// `caused by:` in the display language: the prefix of each underlying cause under an error.
pub fn caused_by() -> String {
    t!("cli_chrome_caused_by")
}

/// A failure that has a command to run next. Its words are the message; a person also gets `→ command`.
#[derive(Debug)]
pub struct Next {
    pub message: String,
    pub command: String,
}

impl std::fmt::Display for Next {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Next {}

/// An error that says what is wrong and which command solves it.
pub fn next_error(message: impl Into<String>, command: impl Into<String>) -> anyhow::Error {
    Next {
        message: message.into(),
        command: command.into(),
    }
    .into()
}

/// The words of one error of a chain: the catalog's for a failed update check (`atlas-core` writes its English, for logs
/// and `--json`), the error's own text for anything else.
pub fn cause_text(e: &(dyn std::error::Error + 'static)) -> String {
    match e.downcast_ref::<atlas_core::github::GithubError>() {
        Some(github) => crate::github_error(github),
        None => e.to_string(),
    }
}

/// [`cause_text`] of the outermost error of `e`, the line after `error:`.
pub fn error_text(e: &anyhow::Error) -> String {
    e.chain().next().map_or_else(|| e.to_string(), cause_text)
}

/// Print a command's failure: what is wrong, its causes dim under it and the command that solves it. Over a pipe,
/// `error:` and one `caused by:` line per cause.
pub fn report(e: &anyhow::Error) {
    let Some(out) = drawn() else {
        eprintln!("{} {}", error(), error_text(e));
        for cause in e.chain().skip(1) {
            eprintln!("  {} {}", caused_by(), cause_text(cause));
        }
        return;
    };
    for line in drawn_report(out, e) {
        eprintln!("{line}");
    }
}

fn drawn_report(out: Out, e: &anyhow::Error) -> Vec<String> {
    let under = |text: &str| text.replace('\n', "\n    ");
    let mut lines = vec![out.said(Mark::Failed, &under(&error_text(e)))];
    lines.extend(
        e.chain()
            .skip(1)
            .map(|cause| format!("    {}", out.dim(&under(&cause_text(cause))))),
    );
    if let Some(next) = e.downcast_ref::<Next>() {
        lines.push(out.next(&next.command, ""));
    }
    lines
}

/// How a finished child ended, worded for a sentence ("the app exited with {…}"): its exit code, or on Unix the
/// signal that ended it. `ExitStatus`'s own `Display` is English; this one is in the display language.
pub fn exit_text(status: std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return t!("cli_chrome_exit_signal", signal = signal);
        }
    }
    t!("cli_chrome_exit_code", code = status.code().unwrap_or(-1))
}

/// The text clap renders for a usage error, with its `error:` and `tip:` words in `tag`. clap prints them in English
/// and has no hook for them; the first of each is the prefix of the first line and of the suggestion.
fn localize(rendered: &str, tag: &str) -> String {
    let swap = |text: &str, english: &str, key: &str| match text.find(english) {
        Some(at) => format!("{}{}{}", &text[..at], key, &text[at + english.len()..]),
        None => text.to_owned(),
    };
    let text = swap(rendered, "error:", &t_in!(tag, "cli_chrome_error"));
    swap(&text, "tip:", &t_in!(tag, "cli_chrome_tip"))
}

fn first_of(e: &clap::Error, kind: ContextKind) -> Option<String> {
    match e.get(kind)? {
        ContextValue::Strings(all) => all.first().cloned(),
        other => Some(other.to_string()),
    }
}

/// A usage error for a person: one sentence, then the closest command (`argv` with the wrong word replaced) or how
/// the command is typed.
fn usage_error(out: Out, tag: &str, e: &clap::Error, argv: &[String]) -> Vec<String> {
    let all = |kind| e.get(kind).map(ToString::to_string).unwrap_or_default();
    let arg = all(ContextKind::InvalidArg);
    let value = all(ContextKind::InvalidValue);
    let word = all(ContextKind::InvalidSubcommand);
    let sentence = match e.kind() {
        ErrorKind::InvalidSubcommand => {
            t_in!(tag, "cli_chrome_unknown_command", word = word.as_str())
        }
        ErrorKind::UnknownArgument => {
            t_in!(tag, "cli_chrome_unknown_argument", arg = arg.as_str())
        }
        ErrorKind::MissingRequiredArgument => {
            t_in!(tag, "cli_chrome_missing_argument", what = arg.as_str())
        }
        ErrorKind::InvalidValue if value.is_empty() => {
            t_in!(tag, "cli_chrome_missing_value", arg = arg.as_str())
        }
        ErrorKind::InvalidValue => t_in!(
            tag,
            "cli_chrome_invalid_value",
            value = value.as_str(),
            arg = arg.as_str()
        ),
        ErrorKind::ValueValidation => {
            let why = std::error::Error::source(e).map(ToString::to_string);
            t_in!(
                tag,
                "cli_chrome_bad_value",
                value = value.as_str(),
                arg = arg.as_str(),
                why = why.unwrap_or_default().as_str()
            )
        }
        ErrorKind::MissingSubcommand => {
            t_in!(
                tag,
                "cli_chrome_missing_subcommand",
                command = word.as_str()
            )
        }
        ErrorKind::ArgumentConflict => t_in!(
            tag,
            "cli_chrome_conflict",
            arg = arg.as_str(),
            other = all(ContextKind::PriorArg).as_str()
        ),
        _ => e
            .render()
            .to_string()
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("error: ")
            .to_owned(),
    };
    let mut lines = vec![out.said(Mark::Failed, &sentence)];
    let values = all(ContextKind::ValidValue);
    if !values.is_empty() {
        let list = t_in!(tag, "cli_chrome_values", list = values.as_str());
        lines.push(format!("    {}", out.dim(&list)));
    }
    let meant = first_of(e, ContextKind::SuggestedSubcommand)
        .map(|to| (word.clone(), to))
        .or_else(|| first_of(e, ContextKind::SuggestedArg).map(|to| (arg.clone(), to)));
    if let Some((wrong, right)) = meant
        && let Some(at) = argv.iter().skip(1).position(|a| *a == wrong)
    {
        let mut typed = argv.to_vec();
        typed[at + 1] = right;
        typed[0] = "atlas".into();
        lines.push(out.next(&typed.join(" "), ""));
    } else if let Some(usage) = e.get(ContextKind::Usage) {
        let usage = usage.to_string();
        let first = usage.lines().next().unwrap_or_default();
        let shape = first.split_once(": ").map_or(first, |(_, shape)| shape);
        let shape = t_in!(tag, "cli_chrome_use", usage = shape.trim());
        lines.push(format!("    {}", out.dim(&shape)));
    }
    lines
}

/// Print a clap error and exit like `clap::Error::exit` (code 2 for a usage error; help and version go to stdout, code
/// 0). A person gets [`usage_error`]; over a pipe the text is clap's, with its prefixes in the display language.
pub fn exit_clap(e: clap::Error, tag: &str) -> ! {
    if !e.use_stderr() || e.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand {
        e.exit()
    }
    if let Some(out) = drawn() {
        let argv: Vec<String> = std::env::args_os()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for line in usage_error(out, tag, &e, &argv) {
            eprintln!("{line}");
        }
    } else if tag == atlas_core::lang::DEFAULT {
        e.exit()
    } else {
        eprint!("{}", localize(&e.render().to_string(), tag));
    }
    std::process::exit(e.exit_code())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usage_error_gets_the_prefixes_of_the_language_and_keeps_the_rest() {
        let clap_text = "error: unrecognized subcommand 'confg'\n\n  tip: a similar subcommand exists: 'config'\n\nUsage: atlas <COMMAND>\n";
        assert_eq!(
            localize(clap_text, "pt-BR"),
            "erro: unrecognized subcommand 'confg'\n\n  dica: a similar subcommand exists: 'config'\n\nUsage: atlas <COMMAND>\n"
        );
        assert_eq!(localize(clap_text, "en"), clap_text);
    }

    #[test]
    fn a_failure_shows_the_sentence_its_cause_and_the_command_to_run() {
        let e = next_error("Atlas isn't installed", "atlas app").context("Couldn't open it");
        assert_eq!(
            drawn_report(Out::plain(), &e),
            [
                "  ✗ Couldn't open it",
                "    Atlas isn't installed",
                "    → atlas app"
            ]
        );
    }

    #[test]
    fn a_mistyped_command_is_answered_with_the_one_that_was_meant_in_each_language() {
        let e = clap::Command::new("atlas")
            .subcommand(clap::Command::new("config"))
            .try_get_matches_from(["atlas", "confg"])
            .unwrap_err();
        let argv = ["/bin/atlas".to_string(), "confg".to_string()];
        let en = usage_error(Out::plain(), "en", &e, &argv);
        assert_eq!(
            en,
            ["  ✗ `confg` is not an atlas command", "    → atlas config"]
        );
        let pt = usage_error(Out::plain(), "pt-BR", &e, &argv);
        assert_eq!(pt[1], en[1]);
        assert_ne!(pt[0], en[0]);
    }

    #[test]
    fn only_the_first_error_word_is_swapped() {
        assert_eq!(
            localize("error: bad 'error:' value", "pt-BR"),
            "erro: bad 'error:' value"
        );
    }

    #[test]
    fn the_prefixes_come_from_the_catalog_in_each_language() {
        assert_eq!(t_in!("en", "cli_chrome_warning"), "warning:");
        assert_eq!(t_in!("pt-BR", "cli_chrome_warning"), "aviso:");
        assert_eq!(t_in!("pt-BR", "cli_chrome_caused_by"), "causado por:");
    }

    /// A real child that exits with a code and one that a signal ends: the words come from the catalog, never from
    /// `ExitStatus`'s English `Display`. Unknown shapes cannot reach the sentence raw.
    #[cfg(unix)]
    #[test]
    fn a_finished_child_is_worded_by_its_code_or_its_signal() {
        let code = std::process::Command::new("sh")
            .args(["-c", "exit 3"])
            .status()
            .unwrap();
        assert_eq!(
            exit_text(code),
            t_in!("en", "cli_chrome_exit_code", code = 3)
        );
        assert!(!exit_text(code).contains("exit status"), "{code}");
        let killed = std::process::Command::new("sh")
            .args(["-c", "kill -9 $$"])
            .status()
            .unwrap();
        assert_eq!(
            exit_text(killed),
            t_in!("en", "cli_chrome_exit_signal", signal = 9)
        );
        let pt = t_in!("pt-BR", "cli_chrome_exit_signal", signal = 9);
        assert!(pt.contains('9') && pt != exit_text(killed), "{pt}");
    }

    /// `atlas-core` words a failed update check in English (`curl not found …`); what a person reads is the catalog's,
    /// wherever the failure sits in the chain, and any other error keeps its own text.
    #[test]
    fn a_failed_update_check_is_worded_by_the_catalog_in_every_place_of_the_chain() {
        use atlas_core::github::GithubError;
        let missing = GithubError::Missing;
        let en = crate::github_error_in("en", &missing);
        assert_ne!(en, missing.to_string());

        let bare = anyhow::Error::from(GithubError::Missing);
        assert_eq!(error_text(&bare), en);

        let wrapped =
            anyhow::Error::from(GithubError::Missing).context("Couldn't check for updates");
        assert_eq!(error_text(&wrapped), "Couldn't check for updates");
        let causes: Vec<String> = wrapped.chain().skip(1).map(cause_text).collect();
        assert_eq!(causes, [en]);

        assert_eq!(error_text(&anyhow::anyhow!("plain")), "plain");
    }
}
