use super::*;

fn tree() -> Tree<'static> {
    Tree {
        path: "/w",
        locked: true,
        processes: Some(0),
        dirty: Some(0),
        unpushed: Some(0),
        ..Tree::default()
    }
}

fn facts() -> Facts<'static> {
    Facts {
        branch: Some("b"),
        tree: Some(tree()),
        base: "origin/main",
        behind: Some(0),
        conflicts: &[],
        on_base: Some(OnBase::No),
        pr: None,
        ci: None,
        blind: false,
    }
}

fn ci(state: CiState) -> Ci {
    Ci {
        state,
        head: "h".into(),
        pending: vec![],
        done: 1,
        total: 1,
        job: Some("Rust".into()),
        run_id: Some(9),
    }
}

/// Every row of the table; the same rows on real repositories are in `status::tests`.
#[test]
fn every_row_of_the_table_has_one_next_command() {
    let pr = Some((3, false, false));
    let (green, lost, cancelled, red, running, none) = (
        ci(CiState::Green),
        ci(CiState::Lost),
        ci(CiState::Cancelled),
        ci(CiState::Red),
        ci(CiState::Running),
        ci(CiState::None),
    );
    let files = ["a".to_string()];
    let with = |edit: &dyn Fn(&mut Tree)| {
        let mut t = tree();
        edit(&mut t);
        Some(t)
    };
    let cases: Vec<(&str, Facts, Option<&str>, bool)> = vec![
        (
            "unreadable",
            Facts {
                tree: with(&|t| t.dirty = None),
                ..facts()
            },
            Some("git -C /w status"),
            true,
        ),
        (
            "uncommitted comes before removing",
            Facts {
                tree: with(&|t| t.dirty = Some(2)),
                on_base: Some(OnBase::Yes),
                ..facts()
            },
            Some("atlas wt save b"),
            false,
        ),
        (
            "uncommitted and nobody there",
            Facts {
                tree: with(&|t| (t.dirty, t.locked) = (Some(1), false)),
                ..facts()
            },
            Some("atlas wt save b"),
            true,
        ),
        (
            "primary",
            Facts {
                tree: with(&|t| t.main = true),
                ..facts()
            },
            None,
            false,
        ),
        (
            "landed work of someone else",
            Facts {
                on_base: Some(OnBase::Yes),
                ..facts()
            },
            None,
            false,
        ),
        (
            "landed, mine",
            Facts {
                tree: with(&|t| t.mine = true),
                on_base: Some(OnBase::Yes),
                ..facts()
            },
            Some("atlas wt done b"),
            false,
        ),
        (
            "mine, just started",
            Facts {
                tree: with(&|t| t.mine = true),
                on_base: Some(OnBase::New),
                ..facts()
            },
            None,
            false,
        ),
        (
            "new and nobody holds it",
            Facts {
                tree: with(&|t| t.locked = false),
                on_base: Some(OnBase::New),
                ..facts()
            },
            Some("atlas wt done b"),
            false,
        ),
        (
            "detached",
            Facts {
                branch: None,
                ..facts()
            },
            Some("git -C /w log --oneline origin/main..HEAD"),
            false,
        ),
        (
            "conflicts",
            Facts {
                conflicts: &files,
                ..facts()
            },
            Some("git -C /w merge origin/main"),
            true,
        ),
        (
            "a conflicting pull request with no worktree",
            Facts {
                tree: None,
                pr: Some((3, false, true)),
                ..facts()
            },
            Some("atlas wt new b"),
            true,
        ),
        (
            "unpushed work nobody holds",
            Facts {
                tree: with(&|t| (t.unpushed, t.locked) = (Some(1), false)),
                ..facts()
            },
            Some("git -C /w push -u origin b"),
            true,
        ),
        (
            "blind",
            Facts {
                blind: true,
                ..facts()
            },
            Some("gh auth status"),
            false,
        ),
        (
            "red",
            Facts {
                pr,
                ci: Some(&red),
                ..facts()
            },
            Some("gh pr checks 3"),
            true,
        ),
        (
            "red without a pull request",
            Facts {
                ci: Some(&red),
                ..facts()
            },
            Some("gh run view 9 --log-failed"),
            true,
        ),
        (
            "lost runner",
            Facts {
                pr,
                ci: Some(&lost),
                ..facts()
            },
            Some("gh run rerun 9 --failed"),
            false,
        ),
        (
            "cancelled",
            Facts {
                pr,
                ci: Some(&cancelled),
                ..facts()
            },
            Some("gh run rerun 9 --failed"),
            false,
        ),
        (
            "running",
            Facts {
                pr,
                ci: Some(&running),
                ..facts()
            },
            Some("gh pr checks 3"),
            false,
        ),
        (
            "no checks yet",
            Facts {
                pr,
                ci: Some(&none),
                ..facts()
            },
            Some("gh pr checks 3"),
            false,
        ),
        (
            "green draft",
            Facts {
                pr: Some((3, true, false)),
                ci: Some(&green),
                ..facts()
            },
            Some("gh pr ready 3"),
            true,
        ),
        (
            "green but behind",
            Facts {
                pr,
                ci: Some(&green),
                behind: Some(2),
                ..facts()
            },
            Some("atlas land 3"),
            false,
        ),
        (
            "ready",
            Facts {
                pr,
                ci: Some(&green),
                ..facts()
            },
            Some("atlas land 3 --dry-run"),
            true,
        ),
        ("CI unread", facts(), Some("gh run list --branch b"), false),
        (
            "green without a pull request",
            Facts {
                ci: Some(&green),
                ..facts()
            },
            Some("gh pr create --draft --fill --head b"),
            false,
        ),
        (
            "pushed, no CI",
            Facts {
                ci: Some(&none),
                ..facts()
            },
            Some("atlas check"),
            false,
        ),
    ];
    for (name, facts, next, needs_person) in cases {
        let got = decide(&facts);
        assert_eq!(
            (got.next.as_deref(), got.needs_person),
            (next, needs_person),
            "{name}"
        );
    }
}

/// A branch name with shell syntax must paste as one argument.
#[test]
fn a_pasted_command_cannot_run_what_a_branch_name_says() {
    let f = Facts {
        branch: Some("x;rm -rf '~'"),
        tree: None,
        conflicts: &[],
        pr: Some((1, false, true)),
        ..facts()
    };
    assert_eq!(
        decide(&f).next.unwrap(),
        r#"atlas wt new 'x;rm -rf '\''~'\'''"#
    );
}
