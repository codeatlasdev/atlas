//! Can a shell command change something (a file, a checkout, a ref, a remote)? [`outside`](super::outside) asks before
//! it runs any repository's guard: a read never runs repo code. The omp loader (`setup/atlas_hook.ts`) has the same
//! rules; both are tested against `testdata/guard-loader-cases.json`.

/// Programs whose arguments are what they create, change or delete.
const CHANGERS: &[&str] = &[
    "rm",
    "rmdir",
    "unlink",
    "mv",
    "cp",
    "ln",
    "install",
    "touch",
    "mkdir",
    "tee",
    "truncate",
    "dd",
    "rsync",
    "shred",
    "trash",
    "trash-put",
    "rimraf",
    "chmod",
    "chown",
    "chgrp",
    "patch",
    "remove-item",
    "ri",
    "del",
    "erase",
    "rd",
    "move-item",
];
/// git subcommands the guard decides or that change a checkout's files (`stash`, `worktree`, `branch`, `tag`, `config`
/// in [`git_changes`]).
const GIT_CHANGERS: &[&str] = &[
    "add",
    "rm",
    "mv",
    "commit",
    "checkout",
    "switch",
    "restore",
    "reset",
    "merge",
    "rebase",
    "pull",
    "cherry-pick",
    "revert",
    "apply",
    "am",
    "clean",
    "push",
    "update-ref",
];
/// Words in front of a command that run it.
const WRAPPERS: &[&str] = &[
    "sudo", "doas", "env", "nohup", "time", "nice", "ionice", "command", "exec", "stdbuf",
    "setsid", "timeout", "then", "do", "else", "!", "{",
];
const MAX_DEPTH: usize = 4;

/// One simple command, and whether a redirection in it writes a file (not `/dev/null`, not `2>&1`).
#[derive(Default)]
pub(super) struct Segment {
    pub(super) words: Vec<String>,
    writes: bool,
}

/// The simple commands of a shell text, quotes respected: separators split, quoted text stays one word.
pub(super) fn segments(text: &str) -> Vec<Segment> {
    struct Lexer {
        out: Vec<Segment>,
        word: String,
        started: bool,
        redirect: bool,
    }
    impl Lexer {
        fn end_word(&mut self) {
            if !self.started {
                return;
            }
            let word = std::mem::take(&mut self.word);
            let seg = self.out.last_mut().expect("never empty");
            if self.redirect {
                seg.writes |= word != "/dev/null";
            } else {
                seg.words.push(word);
            }
            self.started = false;
            self.redirect = false;
        }
    }
    let mut lx = Lexer {
        out: vec![Segment::default()],
        word: String::new(),
        started: false,
        redirect: false,
    };
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' | '"' => {
                lx.started = true;
                while let Some(q) = it.next() {
                    if q == c {
                        break;
                    }
                    if c == '"' && q == '\\' {
                        lx.word.extend(it.next());
                    } else {
                        lx.word.push(q);
                    }
                }
            }
            '\\' if it.peek().is_some() => {
                lx.started = true;
                lx.word.extend(it.next());
            }
            '>' => {
                // `2>file`: the digits are the file descriptor, not a word.
                if !lx.word.is_empty() && lx.word.chars().all(|d| d.is_ascii_digit()) {
                    lx.word.clear();
                    lx.started = false;
                }
                lx.end_word();
                it.next_if_eq(&'>');
                if it.next_if_eq(&'&').is_some() {
                    while it.next_if(|d| d.is_ascii_digit() || *d == '-').is_some() {}
                } else {
                    lx.redirect = true;
                }
            }
            '<' => lx.end_word(),
            ';' | '&' | '|' | '\n' | '(' | ')' | '`' => {
                lx.end_word();
                lx.out.push(Segment::default());
            }
            c if c.is_whitespace() => lx.end_word(),
            c => {
                lx.started = true;
                lx.word.push(c);
            }
        }
    }
    lx.end_word();
    lx.out
}

/// `-[letters]c…`, `-i…`: a short option cluster containing one of `letters`.
fn short_flag(arg: &str, letters: &str) -> bool {
    arg.strip_prefix('-').is_some_and(|f| {
        f.chars()
            .take_while(char::is_ascii_alphabetic)
            .any(|c| letters.contains(c))
    })
}

fn git_changes(args: &[String]) -> bool {
    let mut i = 0;
    while let Some(a) = args.get(i).filter(|a| a.starts_with('-')) {
        let takes_value =
            ["-C", "-c", "--git-dir", "--work-tree", "--namespace"].contains(&a.as_str());
        i += if takes_value { 2 } else { 1 };
    }
    let Some(sub) = args.get(i).map(String::as_str) else {
        return false;
    };
    let rest = &args[i + 1..];
    let first = rest.first().map(String::as_str);
    match sub {
        s if GIT_CHANGERS.contains(&s) => true,
        "stash" => !matches!(first, Some("list" | "show")),
        "worktree" => first != Some("list"),
        "branch" | "tag" => rest
            .iter()
            .any(|a| a == "--delete" || a == "--force" || short_flag(a, "dDfM")),
        "config" => {
            let words: Vec<&str> = rest
                .iter()
                .filter(|a| !a.starts_with('-'))
                .map(String::as_str)
                .collect();
            let read = matches!(words.first(), Some(&("get" | "list")))
                || rest.iter().any(|a| {
                    ["--get", "--get-all", "--get-regexp", "--list", "-l"].contains(&a.as_str())
                });
            !read
                && (words.len() > 1
                    || rest.iter().any(|a| {
                        [
                            "--unset",
                            "--add",
                            "--replace-all",
                            "--remove-section",
                            "--rename-section",
                        ]
                        .iter()
                        .any(|f| a.starts_with(f))
                    }))
        }
        _ => false,
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(k, _)| {
        k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn command_changes(words: &[String], depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let mut i = 0;
    while words.get(i).is_some_and(|w| {
        WRAPPERS.contains(&w.as_str())
            || is_assignment(w)
            // A wrapper's own options and durations (`timeout -k 1 5s`).
            || (i > 0 && (w.starts_with('-') || w.trim_end_matches(['s', 'm', 'h', 'd']).parse::<u32>().is_ok()))
    }) {
        i += 1;
    }
    let Some(first) = words.get(i) else {
        return false;
    };
    let base = first
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let cmd = base.strip_suffix(".exe").unwrap_or(&base);
    let args = &words[i + 1..];
    let has = |test: &dyn Fn(&str) -> bool| args.iter().any(|a| test(a));
    match cmd {
        c if CHANGERS.contains(&c) => true,
        "git" => git_changes(args),
        "find" => args.iter().enumerate().any(|(k, a)| {
            a == "-delete"
                || (matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")
                    && command_changes(&args[k + 1..], depth + 1))
        }),
        "xargs" | "parallel" => args
            .iter()
            .position(|a| !a.starts_with('-') && a != "{}" && a.parse::<u32>().is_err())
            .is_some_and(|k| command_changes(&args[k..], depth + 1)),
        "sed" => has(&|a| short_flag(a, "i") || a.starts_with("--in-place")),
        "perl" | "ruby" => has(&|a| short_flag(a, "ie")),
        "sh" | "bash" | "zsh" | "dash" => args
            .iter()
            .position(|a| short_flag(a, "c"))
            .and_then(|c| args.get(c + 1))
            .is_some_and(|text| changes_at(text, depth + 1)),
        "eval" => changes_at(&args.join(" "), depth + 1),
        _ => {
            let runner =
                ["bun", "bunx", "npm", "npx", "pnpm", "yarn", "node", "tsx"].contains(&cmd);
            if runner
                && has(&|a| a.contains("pr:merge") || a.contains("pr-merge.ts"))
                && !has(&|a| a == "--dry-run")
            {
                return true;
            }
            let inline: &[&str] = match cmd {
                "python" | "python3" => &["-c", "-"],
                "node" | "bun" => &["-e", "-p", "--eval", "--print", "-"],
                "deno" => &["eval", "-"],
                _ => &[],
            };
            has(&|a| inline.contains(&a))
        }
    }
}

fn changes_at(text: &str, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    if segments(text)
        .iter()
        .any(|s| s.writes || command_changes(&s.words, depth))
    {
        return true;
    }
    // A command substitution inside quotes runs too.
    text.split("$(")
        .skip(1)
        .any(|rest| changes_at(rest.split(['(', ')']).next().unwrap_or_default(), depth + 1))
}

/// Can running `command` change something?
pub(super) fn changes(command: &str) -> bool {
    changes_at(command, 0)
}
