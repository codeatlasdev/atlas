//! A shell command line, simple command by simple command: what each one does to files, refs and remotes.

use std::path::Path;

use super::bulk::{
    DELETERS, PERMISSION, REMOVERS, SHELLS, bulk, find, in_place_files, rsync, tool, writer,
    writer_paths,
};
use super::checkouts::delete_verdict;
use super::files::{
    LOOP, State, expand, first_delete, under_temp, unresolved, unresolved_verdict, write_verdict,
};
use super::git::{self, MERGE_REFUSED};
use super::inline::{self, Hooks, inline_code, inline_flag, is_script, lang_of};
use super::shell::{self, Segment};
use super::{Action, Ctx, Lang, Verdict};

const WRAPPERS: &[&str] = &[
    "env",
    "command",
    "exec",
    "nohup",
    "time",
    "builtin",
    "sudo",
    "doas",
    "caffeinate",
];
/// Words that open a command inside a compound statement: `for x in a; do git push; done`.
const KEYWORDS: &[&str] = &[
    "do", "then", "else", "elif", "if", "while", "until", "!", "{",
];

fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    (name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some((name, value))
}

pub(super) fn cmd_name(w: &str) -> &str {
    let base = w
        .rsplit(['/', std::path::MAIN_SEPARATOR])
        .find(|p| !p.is_empty());
    let base = base.unwrap_or_default();
    match base.len().checked_sub(4) {
        Some(at) if base.as_bytes()[at..].eq_ignore_ascii_case(b".exe") => &base[..at],
        _ => base,
    }
}

/// The command proper, without env assignments, `sudo`, `nice`, `timeout`, `atlas run --heavy --`… in front of it.
pub(super) fn unwrap(words: &[String]) -> (&[String], Vec<(&str, &str)>) {
    let mut w = words;
    let mut env = Vec::new();
    let skip = |w: &mut &[String], n: usize| *w = w.get(n..).unwrap_or_default();
    for _ in 0..8 {
        while let Some(first) = w.first() {
            let set = assignment(first);
            if set.is_none() && !KEYWORDS.contains(&first.as_str()) {
                break;
            }
            env.extend(set);
            skip(&mut w, 1);
        }
        let Some(first) = w.first() else { break };
        let c = cmd_name(first);
        if WRAPPERS.contains(&c) {
            skip(&mut w, 1);
            while let Some(f) = w.first().filter(|f| f.starts_with('-')) {
                let valued = (c == "sudo" && ["-u", "-g", "-C", "-p"].contains(&f.as_str()))
                    || (c == "env" && f == "-u");
                skip(&mut w, if valued { 2 } else { 1 });
            }
        } else if c == "nice" {
            skip(&mut w, 1);
            match w.first() {
                Some(f) if f == "-n" => skip(&mut w, 2),
                Some(f) if f.len() > 1 && f.starts_with('-') && f[1..].parse::<u32>().is_ok() => {
                    skip(&mut w, 1);
                }
                _ => {}
            }
        } else if c == "timeout" {
            skip(&mut w, 1);
            while w.first().is_some_and(|f| f.starts_with('-')) {
                skip(&mut w, 1);
            }
            skip(&mut w, 1);
        } else if c == "atlas" && w.get(1).is_some_and(|a| a == "run") {
            let Some(k) = w.iter().position(|a| a == "--") else {
                break;
            };
            skip(&mut w, k + 1);
        } else if c == "bun" && w.get(1).is_some_and(|a| a.ends_with("scripts/heavy.ts")) {
            skip(&mut w, 2);
        } else {
            break;
        }
    }
    (w, env)
}

/// What the command line feeds a command on stdin: its heredoc or here-string, or what `cat`/`echo`/`printf` pipe to it.
fn fed_input(segment: &Segment, before: Option<&Segment>) -> Option<String> {
    if let Some(s) = &segment.stdin {
        return Some(s.clone());
    }
    let before = before.filter(|b| b.piped)?;
    let (words, _) = unwrap(&before.words);
    let (first, args) = words.split_first()?;
    match cmd_name(first) {
        "cat" => args
            .iter()
            .all(|a| a.starts_with('-'))
            .then(|| before.stdin.clone())
            .flatten(),
        "echo" | "printf" => {
            let flag = |a: &str| {
                a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| "neE".contains(c))
            };
            let text: Vec<&str> = args
                .iter()
                .map(String::as_str)
                .filter(|a| !flag(a))
                .collect();
            Some(text.join(" ").replace("\\n", "\n"))
        }
        _ => None,
    }
}

enum Program {
    Shell,
    Code(Lang),
}

/// Does this shell or interpreter read its program from stdin (`bash`, `sh -s`, `python3 -`, `node`, `bun run -`)?
fn stdin_program(cmd: &str, args: &[String]) -> Option<Program> {
    if cmd == "source" || cmd == "." {
        return args
            .first()
            .is_some_and(|a| a == "/dev/stdin")
            .then_some(Program::Shell);
    }
    let program = if SHELLS.contains(&cmd) {
        Program::Shell
    } else if is_script(cmd) {
        Program::Code(lang_of(cmd))
    } else {
        return None;
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if a == "-" || a == "/dev/stdin" {
            return Some(program);
        }
        if !a.starts_with(['-', '+']) {
            if (cmd == "bun" || cmd == "deno") && a == "run" {
                continue;
            }
            return None; // a script file: stdin is its input
        }
        let cluster = |ends: fn(&str) -> bool| {
            a.len() > 1 && a[1..].chars().all(|c| c.is_ascii_alphabetic()) && ends(a)
        };
        match &program {
            Program::Shell => {
                let letters = a.strip_prefix('-').unwrap_or_default();
                let lower = letters.len()
                    - letters
                        .trim_start_matches(|c: char| c.is_ascii_lowercase())
                        .len();
                if letters[..lower].contains('c') {
                    return None;
                }
                if a.starts_with('-')
                    && letters
                        .chars()
                        .take_while(char::is_ascii_alphabetic)
                        .any(|c| c == 's')
                {
                    return Some(program);
                }
                if cluster(|a| a.ends_with(['o', 'O'])) {
                    it.next();
                }
            }
            Program::Code(lang) => {
                if inline_flag(lang, a) || (*lang == Lang::Py && a.starts_with("-m")) {
                    return None;
                }
                if matches!(a, "-W" | "-X" | "-r" | "-I" | "--require" | "--import") {
                    it.next();
                }
            }
        }
    }
    Some(program)
}

/// `-c`, `-lc`: a lower-case short cluster containing `c`.
pub(super) fn shell_c(a: &str) -> bool {
    a.strip_prefix('-')
        .is_some_and(|f| f.contains('c') && f.chars().all(|c| c.is_ascii_lowercase()))
}

/// `xargs`/`parallel` run a command on items that arrive on stdin: the fixed arguments, and what the command before the
/// pipe names.
fn xargs(
    ctx: &Ctx,
    name: &str,
    args: &[String],
    before: Option<&Segment>,
    state: &State,
) -> Verdict {
    let mut i = 0;
    while args.get(i).is_some_and(|a| a.starts_with('-')) {
        let valued = matches!(
            args[i].as_str(),
            "-I" | "-L"
                | "-n"
                | "-P"
                | "-s"
                | "-d"
                | "-E"
                | "-a"
                | "-J"
                | "--replace"
                | "--max-args"
                | "--max-procs"
                | "--delimiter"
                | "--arg-file"
        );
        i += if valued && name == "xargs" { 2 } else { 1 };
    }
    let mut cmd_words = args.get(i..).unwrap_or_default();
    let mut items: Vec<&str> = Vec::new();
    if let Some(sep) = cmd_words.iter().position(|a| a == ":::") {
        items.extend(cmd_words[sep + 1..].iter().map(String::as_str));
        cmd_words = &cmd_words[..sep];
    }
    let (words, _) = unwrap(cmd_words);
    let first = words.first()?;
    let segment = Segment {
        words: cmd_words.to_vec(),
        ..Segment::default()
    };
    if let v @ Some(_) = walk(ctx, &[segment], &mut state.clone()) {
        return v;
    }
    let c = cmd_name(first).to_ascii_lowercase();
    let c = c.as_str();
    if !DELETERS.contains(&c) && !PERMISSION.contains(&c) {
        return None;
    }
    let plain = |w: &&str| !w.starts_with('-') && *w != "{}";
    let fixed: Vec<&str> = words[1..]
        .iter()
        .map(String::as_str)
        .filter(plain)
        .collect();
    // Where the items come from: `:::`, or a pipe from `echo`, `printf` or `find`, whose arguments name them.
    let fed = before.filter(|b| b.piped).map(|b| unwrap(&b.words).0);
    let mut source = items;
    if let Some([first, fed @ ..]) = fed {
        match cmd_name(first) {
            "echo" | "printf" => source = fed.iter().map(String::as_str).filter(plain).collect(),
            "find" => {
                let end = fed.iter().position(|a| a.starts_with(['-', '(', '!']));
                source = fed[..end.unwrap_or(fed.len())]
                    .iter()
                    .map(String::as_str)
                    .collect();
                if end == Some(0) {
                    source.push(".");
                }
            }
            _ => {}
        }
    }
    if REMOVERS.contains(&c) || c == "rmdir" || c == "unlink" {
        // `-I{} rm -rf /tmp/x/{}`: the items land under a fixed temp dir.
        let contained = !fixed.is_empty()
            && fixed
                .iter()
                .all(|p| p.contains("{}") && under_temp(ctx, &p.replacen("{}", "$item", 1)));
        let unknown = if source.is_empty() && !contained {
            Some("items read from stdin")
        } else {
            source
                .iter()
                .copied()
                .find(|p| unresolved(state, p) && !under_temp(ctx, p))
        };
        if let Some(unknown) = unknown
            && let v @ Some(_) = unresolved_verdict(ctx, &format!("{name} {c}"), unknown)
        {
            return v;
        }
    }
    let targets = fixed
        .into_iter()
        .filter(|p| !p.contains("{}"))
        .chain(source);
    first_delete(ctx, targets, &state.cwd, &format!("{name} {c}"))
}

/// Programs [`walk`] has rules for: a string literal in code that starts with one is decided as a command.
fn guarded(words: &[String]) -> bool {
    let (words, _) = unwrap(words);
    words.first().is_some_and(|w| {
        let c = cmd_name(w).to_ascii_lowercase();
        let c = c.as_str();
        writer(c).is_some()
            || DELETERS.contains(&c)
            || PERMISSION.contains(&c)
            || SHELLS.contains(&c)
            || [
                "git", "gh", "bun", "bunx", "npm", "npx", "pnpm", "yarn", "node", "tsx", "eval",
                "cd", "pushd", "dd", "find", "xargs", "parallel", "lsp", "ast_edit", "sed", "perl",
                "python", "python3", "ruby", "deno", "rsync",
            ]
            .contains(&c)
    })
}

struct Code<'a> {
    ctx: &'a Ctx,
    state: &'a State,
}

impl Hooks for Code<'_> {
    fn shell(&self, text: &str) -> Verdict {
        let segments = shell::parse(text);
        if !segments.iter().any(|s| guarded(&s.words)) {
            return None;
        }
        walk(self.ctx, &segments, &mut self.state.clone())
    }

    fn words(&self, words: Vec<String>) -> Verdict {
        if !guarded(&words) {
            return None;
        }
        let segment = Segment {
            words,
            ..Segment::default()
        };
        walk(self.ctx, &[segment], &mut self.state.clone())
    }

    fn write(&self, path: &str) -> Verdict {
        write_verdict(self.ctx, path, &self.state.cwd)
    }

    fn delete(&self, path: &str) -> Verdict {
        self.write(path).or_else(|| {
            delete_verdict(
                self.ctx,
                path,
                &self.state.cwd,
                "code that removes or moves",
            )
        })
    }
}

fn cd(ctx: &Ctx, args: &[String], state: &mut State) -> Verdict {
    let home = ctx.home.to_string_lossy();
    let target = args
        .iter()
        .map(String::as_str)
        .find(|a| *a == "-" || !a.starts_with('-'))
        .unwrap_or(&home);
    if target == "-" || target.contains(['$', '`']) {
        state.lost = Some(target.to_string());
        return None;
    }
    if Path::new(target).is_absolute() || target.starts_with('~') {
        state.lost = None;
    }
    let abs = ctx.physical(target, &state.cwd);
    state.cwd.clone_from(&abs);
    let t = ctx.tree()?;
    if t.primary || abs.starts_with(&t.root) {
        return None;
    }
    let other = t.all.iter().find(|w| abs.starts_with(w))?;
    if !ctx.strict(&abs) {
        return None;
    }
    let kind = if *other == t.main {
        "the main checkout"
    } else {
        "another worktree"
    };
    let (other, root) = (other.display(), t.root.display());
    ctx.deny(
        Action::Write,
        format!(
            "refused: cd into {kind} {other} leaves your worktree {root}, and everything after it would run there. Stay in {root} (git -C {root} …, absolute paths under it)."
        ),
    )
}

fn walk(ctx: &Ctx, segments: &[Segment], state: &mut State) -> Verdict {
    for (k, segment) in segments.iter().enumerate() {
        let before = k.checked_sub(1).map(|b| &segments[b]);
        for target in &segment.writes {
            let v = write_verdict(ctx, &expand(ctx, state, target), &state.cwd);
            if v.is_some() {
                return v;
            }
        }
        let expanded: Vec<String> = segment
            .words
            .iter()
            .map(|w| expand(ctx, state, w))
            .collect();
        let (words, env) = unwrap(&expanded);
        let Some((first, args)) = words.split_first() else {
            // A bare `GIT_DIR=x` lasts for the rest of the script.
            state
                .env
                .extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            continue;
        };
        // The script this command runs sees the variables so far and its own.
        let inner = || {
            let mut inner = state.clone();
            inner
                .env
                .extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            inner
        };
        let cmd = cmd_name(first);
        let lower = cmd.to_ascii_lowercase();
        let lc = lower.as_str();
        let input = fed_input(segment, before);
        let program = input.as_ref().and_then(|_| stdin_program(cmd, args));
        let code_of = |code: &str, lang: &Lang| inline::verdict(code, lang, &Code { ctx, state });
        // `bun run pr:merge` runs `gh pr merge` in a subprocess the command text never shows.
        let merges = matches!(
            cmd,
            "bun" | "bunx" | "npm" | "npx" | "pnpm" | "yarn" | "node" | "tsx"
        ) && args
            .iter()
            .flat_map(|a| a.split_whitespace())
            .any(|w| w == "pr:merge" || w.contains("pr-merge.ts"))
            && !args.iter().any(|a| a == "--dry-run");
        let v = if merges && ctx.strict(&state.cwd) {
            ctx.deny(Action::Merge, MERGE_REFUSED.into())
        } else if let (Some(program), Some(input)) = (&program, &input) {
            match program {
                Program::Shell => walk(ctx, &shell::parse(input), &mut inner()),
                Program::Code(lang) => code_of(input, lang),
            }
        } else {
            match cmd {
                "cd" | "pushd" => cd(ctx, args, state),
                "export" | "local" | "readonly" | "declare" => {
                    for (name, value) in args.iter().filter_map(|a| assignment(a)) {
                        state.env.insert(name.to_string(), value.to_string());
                    }
                    None
                }
                "for" => {
                    let name = args.first().cloned().unwrap_or_default();
                    state.env.insert(name, LOOP.to_string());
                    None
                }
                "read" => {
                    for a in args {
                        if assignment(&format!("{a}=")).is_some() {
                            state.env.insert(a.clone(), LOOP.to_string());
                        }
                    }
                    None
                }
                "lsp" | "ast_edit" => tool(ctx, cmd, args, segment.stdin.as_deref(), state),
                "git" => {
                    let lookup = |name: &str| {
                        env.iter()
                            .rev()
                            .find(|(k, _)| *k == name)
                            .map(|(_, v)| v.to_string())
                            .or_else(|| state.env.get(name).cloned())
                    };
                    git::verdict(ctx, args, state, &lookup)
                }
                "gh" => git::gh_verdict(ctx, args, &state.cwd),
                c if SHELLS.contains(&c) => args
                    .iter()
                    .position(|a| shell_c(a))
                    .and_then(|c| args.get(c + 1))
                    .and_then(|script| walk(ctx, &shell::parse(script), &mut inner())),
                "eval" => walk(ctx, &shell::parse(&args.join(" ")), &mut inner()),
                "dd" => args
                    .iter()
                    .filter_map(|a| a.strip_prefix("of="))
                    .find_map(|a| write_verdict(ctx, a, &state.cwd)),
                "find" => find(ctx, args, state),
                "rsync" => rsync(ctx, args, state),
                "xargs" | "parallel" => xargs(ctx, cmd, args, before, state),
                _ if PERMISSION.contains(&lc) => {
                    let recursive = args.iter().any(|a| {
                        a == "--recursive"
                            || a.strip_prefix('-').is_some_and(|f| {
                                f.chars()
                                    .take_while(char::is_ascii_alphabetic)
                                    .any(|c| c == 'r' || c == 'R')
                            })
                    });
                    recursive
                        .then(|| {
                            let paths = args
                                .iter()
                                .map(String::as_str)
                                .filter(|a| !a.starts_with('-'))
                                .skip(1);
                            first_delete(ctx, paths, &state.cwd, &format!("{cmd} -R on"))
                        })
                        .flatten()
                }
                "sed" | "perl" => {
                    let in_place = args.iter().any(|a| {
                        (cmd == "sed" && a.starts_with("--in-place"))
                            || a.strip_prefix('-').is_some_and(|f| {
                                f.chars()
                                    .take_while(char::is_ascii_alphabetic)
                                    .any(|c| c == 'i')
                            })
                    });
                    inline_code(cmd, args)
                        .and_then(|(code, lang)| code_of(&code, &lang))
                        .or_else(|| {
                            in_place
                                .then(|| {
                                    in_place_files(cmd, args)
                                        .into_iter()
                                        .find_map(|p| write_verdict(ctx, p, &state.cwd))
                                })
                                .flatten()
                        })
                }
                c if is_script(c) => {
                    inline_code(cmd, args).and_then(|(code, lang)| code_of(&code, &lang))
                }
                _ if writer(cmd).is_some() || DELETERS.contains(&lc) => {
                    let paths = writer_paths(cmd, args);
                    bulk(ctx, lc, args, &paths, state)
                        .or_else(|| {
                            writer(cmd).and_then(|_| {
                                paths.iter().find_map(|p| write_verdict(ctx, p, &state.cwd))
                            })
                        })
                        .or_else(|| {
                            if !DELETERS.contains(&lc) {
                                return None;
                            }
                            // `mv a b` removes `a`; with `-t` every path is a source.
                            let moves = lc == "mv" || lc == "move-item";
                            let keep = paths.len() - usize::from(moves && !paths.is_empty());
                            let target = (moves && args.iter().any(|a| a == "-t"))
                                .then(|| paths.last().copied())
                                .flatten();
                            let gone = paths[..keep].iter().copied().chain(target);
                            first_delete(ctx, gone, &state.cwd, cmd)
                        })
                }
                _ => None,
            }
        };
        if v.is_some() {
            return v;
        }
    }
    None
}

pub(super) fn command(ctx: &Ctx, command: &str, cwd: &Path) -> Verdict {
    let mut state = State {
        cwd: cwd.to_path_buf(),
        ..State::default()
    };
    walk(ctx, &shell::parse(command), &mut state)
}

pub(super) fn eval(ctx: &Ctx, lang: &Lang, code: &str) -> Verdict {
    let state = State {
        cwd: ctx.cwd.clone(),
        ..State::default()
    };
    inline::verdict(code, lang, &Code { ctx, state: &state })
}
