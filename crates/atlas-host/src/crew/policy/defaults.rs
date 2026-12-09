//! The rules hostd ships. They are code, not a file: a rolled-back or upgraded hostd carries its own, and no
//! policy file can remove or loosen them (an `allow` never beats a `hold` or a `deny`; see [`super`]).
//!
//! All of them are about tasks the owner did not start by hand (`automatic`, `delegated`, `stranger`). The
//! owner's own tasks in `bypass` keep running what they ran before (open question Q7 of the architecture study:
//! the study's recommendation); an owner who wants a rule for them writes one with `applies_to.origin: owner`
//! (`builtin: ["destructive"]` is there for it).

use std::sync::LazyLock;

use super::command::RUNNERS;
use super::rule::{AppliesTo, Builtin, Effect, Match, Origin, Rule};

fn unattended() -> AppliesTo {
    AppliesTo {
        origin: vec![Origin::Automatic, Origin::Delegated, Origin::Stranger],
        engines: vec![],
    }
}

fn rule(id: &str, label: &str, matcher: Match, effect: Effect, reason: &str) -> Rule {
    Rule {
        id: id.into(),
        label: label.into(),
        matcher,
        effect,
        applies_to: unattended(),
        reason: reason.into(),
        class: None,
    }
}

fn prefix(words: &[&str]) -> Match {
    Match {
        argv_prefix: words.iter().map(|w| w.to_string()).collect(),
        ..Match::default()
    }
}

/// The shipped rules, in the order they are reported.
pub(crate) static DEFAULTS: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let mut rules = vec![
        rule(
            "default.destructive",
            "Destructive commands wait for a person",
            Match {
                builtin: vec![Builtin::Destructive],
                ..Match::default()
            },
            Effect::Hold,
            "this command destroys data (rm -r, a force push, git reset --hard, DROP TABLE ...) and this task \
             was not started by the owner",
        ),
        rule(
            "default.git-push-protected",
            "No push to main, master or release/*, no force push",
            Match {
                builtin: vec![Builtin::ProtectedPush],
                ..Match::default()
            },
            Effect::Deny,
            "pushing to main, master or release/*, or forcing a push, is a release step that people take: push \
             your branch and open a pull request",
        ),
        rule(
            "default.pr-merge",
            "Merging a pull request waits for a person",
            Match {
                builtin: vec![Builtin::PrMerge],
                ..Match::default()
            },
            Effect::Hold,
            "merging a pull request is the owner's decision",
        ),
        rule(
            "default.pr-merge-unreadable",
            "A GraphQL query read from a file waits for a person",
            Match {
                builtin: vec![Builtin::UnreadableGraphql],
                ..Match::default()
            },
            Effect::Hold,
            "this gh api graphql call takes its query from a file or stdin, which policy cannot read, and it \
             may merge a pull request: the owner decides",
        ),
    ];
    // A task a stranger's text started never leases a secret (`crew::secrets`); a task that merely read untrusted content
    // waits for the owner instead (`approval::classify_under`), and an `allow` rule of the owner lifts that wait.
    rules.push(Rule {
        id: "default.secret-stranger".into(),
        label: "A stranger's task never reads a secret".into(),
        matcher: Match {
            tool: vec![crate::crew::secrets::TOOL.to_string()],
            ..Match::default()
        },
        effect: Effect::Deny,
        applies_to: AppliesTo {
            origin: vec![Origin::Stranger],
            engines: vec![],
        },
        reason: "this task was started by text a stranger can write (GitHub, a webhook), so it does not read the \
                 crew's secrets"
            .into(),
        class: None,
    });
    // `<runner> run pr:merge`, and the bare `<runner> pr:merge`, for every package runner `command` reads.
    rules.extend(RUNNERS.iter().map(|runner| {
        rule(
            &format!("default.pr-merge-{runner}"),
            "Merging a pull request waits for a person",
            prefix(&[runner, "run", "pr:merge"]),
            Effect::Hold,
            "merging a pull request is the owner's decision",
        )
    }));
    rules
});
