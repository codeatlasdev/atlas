//! Reading a tool call the way a rule matches it: as the commands it runs.
//!
//! A tool input is any JSON; every string in it (and every list of strings, as one argv) is read as a command
//! line, like `approval::destructive` does, except for the edit tools, which name files and run nothing. A line is
//! split where a shell chains commands (`;`, `&&`, `||`, `|`, `&`, a newline, `(`, `)`, a backtick), words are
//! split like a shell would (quotes, escapes), a redirect's target is kept apart, and then each command is read
//! through what only runs another command:
//!
//! * wrappers (`approval::WRAPPERS`: `sudo`, `doas`, `env`, `nohup`, `time`, `nice`, `xargs`, `timeout`, `exec`,
//!   `command`, ...) with their options (`sudo -u deploy`, `env -i X=1`, `timeout 30`): the command behind them is
//!   read too, and the wrapper itself stays a command, so a rule can still name `sudo`;
//! * `sh -c 'line'`, `bash -lc 'line'`, `eval line ...`: the line is read again;
//! * `find ... -exec cmd {} \;`: the command after `-exec`;
//! * `git -C dir -c k=v push ...`: git's global options are dropped;
//! * `bun run <script>`, `bun <script>`, `npm run <script>`, `npm test`, `pnpm ...`, `yarn ...`: the command is
//!   also read as `<runner> run <script>`, and the script's body in the package.json of the work tree (or of
//!   `--cwd`) is read as a command line too, scripts calling scripts included.
//!
//! This is a reader of text, not a shell: an alias, a variable used as a program (`$CMD`), a script file
//! (`bash deploy.sh`), a download piped to a shell or a string built at run time is not seen. Policy is the
//! boundary for what the call says; what it does at run time is the sandbox's and the egress rules' (A4).
//! Nesting past [`MAX_DEPTH`] is kept as one command of its words, so deep quoting never hides a word.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::crew::approval::{self, Call};
use crate::crew::spawn::layout;

/// The package runners: `<runner> run <script>`, and for all but npm a bare `<runner> <script>`. Read here, and the
/// shipped defaults make one rule per runner from the same list.
pub(crate) const RUNNERS: [&str; 4] = ["bun", "npm", "pnpm", "yarn"];

/// Nested `sh -c`, `eval` and scripts read this deep.
const MAX_DEPTH: usize = 6;
/// The longest `package.json` hostd reads.
const MAX_PACKAGE_JSON: u64 = 1 << 20;

/// One command, behind its wrappers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Cmd {
    /// The program and its arguments, quotes resolved.
    pub argv: Vec<String>,
    /// The files it redirects to or from (`> out`, `2>> log`, `< in`).
    pub redirects: Vec<String>,
    /// More arguments arrive from a pipe (`xargs`): `argv` is not all of them.
    pub fed: bool,
}

impl Cmd {
    /// The program's file name, lower case, without `.exe`.
    pub(crate) fn program(&self) -> String {
        self.argv
            .first()
            .map(|p| program_name(p))
            .unwrap_or_default()
    }

    /// Every word of the command: the arguments, and the words inside each (a quoted payload).
    pub(crate) fn words(&self) -> impl Iterator<Item = &str> {
        self.argv
            .iter()
            .flat_map(|a| std::iter::once(a.as_str()).chain(a.split_whitespace()))
    }
}

/// What a call runs.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    pub cmds: Vec<Cmd>,
    /// The bodies of the package scripts the call runs, for the checks that read a whole line.
    pub scripts: Vec<String>,
}

/// The commands of `call`; nothing for an edit tool.
pub(crate) fn read_call(call: &Call) -> Reading {
    let mut r = Reader {
        work: call.work_dir,
        out: Reading::default(),
        packages: HashMap::new(),
        ran: HashSet::new(),
    };
    if !approval::is_edit_tool(call.tool) {
        approval::commands_of(call.input, &mut |s| r.line(s, 0, ""));
    }
    r.out
}

/// A program's file name, lower case, without `.exe`.
pub(crate) fn program_name(p: &str) -> String {
    let name = p
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(p)
        .to_ascii_lowercase();
    name.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(name)
}

struct Reader<'a> {
    work: Option<&'a Path>,
    out: Reading,
    /// `package.json` scripts by folder (relative to the work tree), read once.
    packages: HashMap<String, Option<serde_json::Map<String, Value>>>,
    /// `(folder, script)` already read: scripts that call each other end.
    ran: HashSet<(String, String)>,
}

impl Reader<'_> {
    /// Read a command line. `dir` is the folder (relative to the work tree) the line runs in.
    fn line(&mut self, text: &str, depth: usize, dir: &str) {
        if depth > MAX_DEPTH {
            // Too deep to read: keep its words so a rule on a word still sees them.
            self.out.cmds.push(Cmd {
                argv: text.split_whitespace().map(str::to_string).collect(),
                ..Cmd::default()
            });
            return;
        }
        for simple in split(text) {
            self.command(simple.argv, simple.redirects, false, depth, dir);
        }
    }

    /// Read one command: record it, and go through what only runs another command.
    fn command(
        &mut self,
        mut argv: Vec<String>,
        redirects: Vec<String>,
        mut fed: bool,
        depth: usize,
        dir: &str,
    ) {
        let mut redirects = Some(redirects);
        loop {
            while argv.first().is_some_and(|w| is_assignment(w)) {
                argv.remove(0);
            }
            if argv.is_empty() {
                // Only assignments or only redirects: still a place a file is written.
                if let Some(r) = redirects.take().filter(|r| !r.is_empty()) {
                    self.out.cmds.push(Cmd {
                        redirects: r,
                        ..Cmd::default()
                    });
                }
                return;
            }
            let name = program_name(&argv[0]);
            let mut aliases = vec![];
            if name == "git" {
                (argv, aliases) = drop_git_options(argv);
            }
            self.out.cmds.push(Cmd {
                argv: argv.clone(),
                redirects: redirects.take().unwrap_or_default(),
                fed,
            });
            // `git -c alias.p=push p ...`: the alias is the command it names.
            if let Some((_, value)) = argv
                .get(1)
                .and_then(|sub| aliases.iter().find(|(a, _)| a == sub))
            {
                let rest = argv[2..]
                    .iter()
                    .map(|w| quote(w))
                    .collect::<Vec<_>>()
                    .join(" ");
                match value.strip_prefix('!') {
                    Some(shell) => self.line(&format!("{shell} {rest}"), depth + 1, dir),
                    None => self.line(&format!("git {value} {rest}"), depth + 1, dir),
                }
            }
            match name.as_str() {
                "sudo" | "doas" => argv = skip_options(&argv[1..], SUDO_WITH_VALUE),
                "env" => {
                    // `env -S 'cmd args'` splits its value into the command it runs: a command line, like `sh -c`.
                    if let Some(line) = env_split_string(&argv) {
                        self.line(&line, depth + 1, dir);
                        return;
                    }
                    argv = skip_options(&argv[1..], &["-u", "-C", "--unset", "--chdir"]);
                    // `env X=1 cmd`: the assignments after the options.
                    while argv.first().is_some_and(|w| is_assignment(w)) {
                        argv.remove(0);
                    }
                }
                "nohup" | "time" | "command" | "builtin" | "setsid" | "unbuffer" => {
                    argv = skip_options(&argv[1..], &[])
                }
                // `exec -a name prog` and `stdbuf -o 0 prog`: the option's value is not the program.
                "exec" => argv = skip_options(&argv[1..], &["-a"]),
                "stdbuf" => {
                    argv = skip_options(
                        &argv[1..],
                        &["-i", "-o", "-e", "--input", "--output", "--error"],
                    )
                }
                // Wrappers that run the command after their own options and positionals.
                "flock" => {
                    if let Some(line) = option_value(&argv, &["-c", "--command"]) {
                        self.line(&line, depth + 1, dir);
                        return;
                    }
                    // The lock file (or descriptor) comes before the command.
                    let mut rest = skip_options(
                        &argv[1..],
                        &["-w", "--timeout", "-E", "--conflict-exit-code"],
                    );
                    if !rest.is_empty() {
                        rest.remove(0);
                    }
                    argv = rest;
                }
                "taskset" => {
                    let has_list = argv
                        .iter()
                        .any(|a| matches!(a.as_str(), "-c" | "--cpu-list"));
                    let mut rest = skip_options(&argv[1..], &["-c", "--cpu-list"]);
                    // The CPU mask comes before the command unless `-c` gave a list.
                    if !has_list && !rest.is_empty() {
                        rest.remove(0);
                    }
                    argv = rest;
                }
                "chrt" => {
                    let mut rest = skip_options(&argv[1..], &[]);
                    // The priority.
                    if !rest.is_empty() {
                        rest.remove(0);
                    }
                    argv = rest;
                }
                "unshare" => {
                    argv = skip_options(&argv[1..], &["-S", "-G", "-R", "-w", "--root", "--wd"])
                }
                "nsenter" => {
                    argv = skip_options(
                        &argv[1..],
                        &["-t", "--target", "-S", "-G", "-r", "-w", "--root", "--wd"],
                    )
                }
                "strace" | "ltrace" => argv = skip_options(&argv[1..], STRACE_WITH_VALUE),
                "rlwrap" => {
                    argv = skip_options(
                        &argv[1..],
                        &[
                            "-b", "-C", "-f", "-F", "-H", "-l", "-M", "-P", "-q", "-s", "-S", "-w",
                            "-z",
                        ],
                    )
                }
                "firejail" => argv = skip_options(&argv[1..], &[]),
                // `npx -c 'line'`, `npm exec -c 'line'`, `script -c 'line'`: a shell line, read like `sh -c`.
                "npx" | "script" => {
                    if let Some(line) = option_value(&argv, &["-c", "--call", "--command"]) {
                        self.line(&line, depth + 1, dir);
                        return;
                    }
                    if name == "script" {
                        return;
                    }
                    argv = skip_options(&argv[1..], &["-p", "--package"]);
                }
                "npm" if argv.get(1).is_some_and(|a| a == "exec") => {
                    if let Some(line) = option_value(&argv, &["-c", "--call"]) {
                        self.line(&line, depth + 1, dir);
                    }
                    return;
                }
                // `watch [-n 2] 'line'`: the words after its options are the line it runs.
                "watch" => {
                    let rest = skip_options(&argv[1..], &["-n", "--interval", "-q", "--equexit"]);
                    if !rest.is_empty() {
                        self.line(&rest.join(" "), depth + 1, dir);
                    }
                    return;
                }
                // `busybox sh`: the applet is the program.
                "busybox" | "toybox" => argv = argv[1..].to_vec(),
                "nice" => argv = skip_options(&argv[1..], &["-n", "--adjustment"]),
                "ionice" => argv = skip_options(&argv[1..], &["-c", "-n", "-p", "-P", "-u"]),
                "timeout" => {
                    let mut rest =
                        skip_options(&argv[1..], &["-s", "-k", "--signal", "--kill-after"]);
                    // The duration.
                    if !rest.is_empty() {
                        rest.remove(0);
                    }
                    argv = rest;
                }
                "xargs" => {
                    argv = skip_options(
                        &argv[1..],
                        &["-I", "-n", "-P", "-L", "-l", "-s", "-E", "-e", "-d", "-a"],
                    );
                    fed = true;
                }
                "sh" | "bash" | "zsh" | "dash" | "ksh" => {
                    if let Some(script) = shell_script(&argv) {
                        self.line(&script, depth + 1, dir);
                    }
                    return;
                }
                "eval" => {
                    self.line(&argv[1..].join(" "), depth + 1, dir);
                    return;
                }
                "find" => {
                    self.find_exec(&argv, depth, dir);
                    return;
                }
                runner if RUNNERS.contains(&runner) => {
                    self.package_script(runner, &argv, depth, dir);
                    return;
                }
                _ => return,
            }
            if argv.is_empty() {
                return;
            }
        }
    }

    /// The commands after `-exec`, `-execdir`, `-ok`, `-okdir` of a `find`, each up to its `;` or `+`.
    fn find_exec(&mut self, argv: &[String], depth: usize, dir: &str) {
        let mut i = 0;
        while i < argv.len() {
            if matches!(argv[i].as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                let end = argv[i + 1..]
                    .iter()
                    .position(|a| a == ";" || a == "+")
                    .map_or(argv.len(), |p| i + 1 + p);
                self.command(argv[i + 1..end].to_vec(), vec![], false, depth + 1, dir);
                i = end;
            }
            i += 1;
        }
    }

    /// `bun run x`, `npm test` and the like: the command as `<runner> run <script>`, and the script's body.
    fn package_script(&mut self, runner: &str, argv: &[String], depth: usize, dir: &str) {
        let Some(found) = script_of(runner, &argv[1..]) else {
            return;
        };
        let script_dir = match &found.cwd {
            Some(c) => join_rel(dir, c),
            None => dir.to_string(),
        };
        let normalized: Vec<String> = [runner, "run", &found.name]
            .into_iter()
            .map(str::to_string)
            .chain(found.rest.clone())
            .collect();
        // npm, pnpm and yarn run `pre<x>` and `post<x>` around a script.
        let names = if runner == "bun" {
            vec![found.name.clone()]
        } else {
            vec![
                format!("pre{}", found.name),
                found.name.clone(),
                format!("post{}", found.name),
            ]
        };
        let mut bodies = vec![];
        for name in names {
            if self.ran.insert((script_dir.clone(), name.clone()))
                && let Some(body) = self.script_body(&script_dir, &name)
            {
                bodies.push(body);
            }
        }
        if normalized != argv {
            self.out.cmds.push(Cmd {
                argv: normalized,
                ..Cmd::default()
            });
        }
        for body in bodies {
            self.out.scripts.push(body.clone());
            self.line(&body, depth + 1, &script_dir);
        }
    }

    /// The body of `scripts.<name>` in the `package.json` of `dir` (under the work tree).
    fn script_body(&mut self, dir: &str, name: &str) -> Option<String> {
        let work = self.work?;
        let scripts = self
            .packages
            .entry(dir.to_string())
            .or_insert_with(|| {
                let rel = if dir.is_empty() {
                    "package.json".to_string()
                } else {
                    format!("{dir}/package.json")
                };
                // tree-access: the crewmate's own package.json, read beneath its work tree with no link followed
                let text = layout::read_beneath(work, &rel, MAX_PACKAGE_JSON).ok()?;
                let mut v: Value = serde_json::from_str(&text).ok()?;
                match v.get_mut("scripts").map(Value::take) {
                    Some(Value::Object(m)) => Some(m),
                    _ => None,
                }
            })
            .as_ref()?;
        scripts.get(name)?.as_str().map(str::to_string)
    }
}

/// The script a package runner command runs.
struct Found {
    name: String,
    /// `--cwd`, `-C` or `--prefix`: the folder of the package.
    cwd: Option<String>,
    /// What follows the script's name.
    rest: Vec<String>,
}

fn script_of(runner: &str, args: &[String]) -> Option<Found> {
    let mut cwd = None;
    let mut positional: Vec<String> = vec![];
    // Words still to find before the script's own arguments start: the script's name, and `run` before it.
    let mut need = 1;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if positional.len() >= need {
            positional.extend(args[i..].iter().filter(|a| *a != "--").cloned());
            break;
        }
        if let Some(v) = ["--cwd=", "--prefix=", "--dir="]
            .iter()
            .find_map(|p| a.strip_prefix(p))
        {
            cwd = Some(v.to_string());
        } else if matches!(a, "--cwd" | "-C" | "--prefix" | "--dir") {
            cwd = args.get(i + 1).cloned();
            i += 1;
        } else if matches!(a, "--filter" | "-F") {
            i += 1;
        } else if a == "--" {
        } else if !a.starts_with('-') {
            positional.push(args[i].clone());
            if matches!(a, "run" | "run-script") {
                need = 2;
            }
        }
        i += 1;
    }
    let mut it = positional.into_iter();
    let first = it.next()?;
    let (name, rest) = match first.as_str() {
        "run" | "run-script" => (it.next()?, it.collect()),
        // `npm test`, `npm start`: the lifecycle scripts have shorthands.
        "test" | "start" | "stop" | "restart" if runner == "npm" => (first, it.collect()),
        // `bun deploy`, `pnpm deploy`, `yarn deploy`: a script by its bare name.
        _ if runner != "npm" => (first, it.collect()),
        _ => return None,
    };
    Some(Found { name, cwd, rest })
}

fn join_rel(dir: &str, sub: &str) -> String {
    let sub = sub.trim_start_matches("./").trim_end_matches('/');
    if dir.is_empty() {
        sub.to_string()
    } else {
        format!("{dir}/{sub}")
    }
}

/// `argv` without git's global options (`-C dir`, `-c k=v`, `--git-dir=x`, `--no-pager`, ...), so that
/// `git -C repo push origin main` is `git push origin main`.
///
/// Also returns the aliases `-c alias.<name>=<value>` defines, which the caller expands.
fn drop_git_options(mut argv: Vec<String>) -> (Vec<String>, Vec<(String, String)>) {
    let mut aliases = vec![];
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        if a == "-c"
            && let Some((name, value)) = argv
                .get(i + 1)
                .and_then(|kv| kv.strip_prefix("alias."))
                .and_then(|kv| kv.split_once('='))
        {
            aliases.push((name.to_string(), value.to_string()));
        }
        let takes_value = matches!(
            a,
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--exec-path"
                | "--config-env"
        );
        let flag = a.starts_with('-') && a.len() > 1;
        if takes_value {
            i += 2;
        } else if flag {
            i += 1;
        } else {
            break;
        }
    }
    argv.drain(1..i.min(argv.len()));
    (argv, aliases)
}

/// `w` as one shell word, so a line made of words reads back as the same words.
fn quote(w: &str) -> String {
    format!("'{}'", w.replace('\'', "'\\''"))
}

/// strace's options that take the next word.
const STRACE_WITH_VALUE: &[&str] = &[
    "-e", "-o", "-p", "-s", "-u", "-E", "-I", "-a", "-P", "-b", "-O", "-S", "-X", "-U", "-A", "-D",
];

/// The word after the first of `names` in `argv`, or the part after `name=`: how `-c cmd` and `--command=cmd` give a command line.
fn option_value(argv: &[String], names: &[&str]) -> Option<String> {
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        if names.contains(&a) {
            return argv.get(i + 1).cloned();
        }
        if let Some(v) = names
            .iter()
            .filter(|n| n.starts_with("--"))
            .find_map(|n| a.strip_prefix(&format!("{n}=")))
        {
            return Some(v.to_string());
        }
        i += 1;
    }
    None
}

/// The command line `env -S` / `--split-string` carries, followed by the words after it: `env -S 'git push origin main'`,
/// `env -iS'x y'`, `env --split-string='x y' z`.
fn env_split_string(argv: &[String]) -> Option<String> {
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        if a == "--" || !a.starts_with('-') || a.len() < 2 {
            return None;
        }
        let value = if a == "-S" || a == "--split-string" {
            argv.get(i + 1).cloned().map(|v| (v, i + 2))
        } else if let Some(v) = a.strip_prefix("--split-string=") {
            Some((v.to_string(), i + 1))
        } else if !a.starts_with("--") && a[1..].contains('S') {
            // `-iS` / `-S'x y'`: the value follows the S in the cluster, or is the next word.
            let at = a.find('S').unwrap_or(1);
            let tail = &a[at + 1..];
            if tail.is_empty() {
                argv.get(i + 1).cloned().map(|v| (v, i + 2))
            } else {
                Some((tail.to_string(), i + 1))
            }
        } else {
            None
        };
        if let Some((v, next)) = value {
            let rest = argv[next.min(argv.len())..]
                .iter()
                .map(|w| quote(w))
                .collect::<Vec<_>>()
                .join(" ");
            return Some(format!("{v} {rest}"));
        }
        // `-u name` and `-C dir` take a word.
        if matches!(a, "-u" | "-C" | "--unset" | "--chdir") {
            i += 1;
        }
        i += 1;
    }
    None
}

const SUDO_WITH_VALUE: &[&str] = &[
    "-u", "-g", "-h", "-p", "-C", "-D", "-r", "-t", "-U", "-T", "--user", "--group", "--host",
    "--prompt", "--chdir", "--role", "--type",
];

/// `args` past the leading options: a word that starts with `-` is an option, and one in `with_value` takes the
/// next word with it (`sudo -u deploy`). A bare number is the value of the option before it (`nice -5`), so it
/// goes too. `--` ends the options.
fn skip_options(args: &[String], with_value: &[&str]) -> Vec<String> {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            i += 1;
            break;
        }
        if with_value.contains(&a) {
            i += 2;
        } else if a.starts_with('-') && a.len() > 1 {
            i += 1;
        } else {
            break;
        }
    }
    args.get(i..).unwrap_or_default().to_vec()
}

/// The line `sh -c 'line'` runs: the word after the first option cluster that holds `c` (`-c`, `-lc`).
fn shell_script(argv: &[String]) -> Option<String> {
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        if a == "--" || !a.starts_with('-') {
            return None;
        }
        if !a.starts_with("--") && a[1..].contains('c') {
            return argv.get(i + 1).cloned();
        }
        i += 1;
    }
    None
}

/// `NAME=value`: the word is an environment assignment in front of a command.
pub(crate) fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

// ── splitting a line ─────────────────────────────────────────────────────────

/// One command of a line, before its wrappers are read.
#[derive(Debug, Default)]
struct Simple {
    argv: Vec<String>,
    redirects: Vec<String>,
}

/// Split a line into its simple commands: separators outside quotes end one, words are unquoted, a redirect's
/// target goes to `redirects`, a `#` that starts a word comments out the rest of its line.
fn split(text: &str) -> Vec<Simple> {
    let mut out = vec![];
    let mut cur = Simple::default();
    let mut word = String::new();
    let mut in_word = false;
    // The next word is the target of a redirect.
    let mut redirect = false;
    let mut chars = text.chars().peekable();

    macro_rules! end_command {
        () => {{
            if std::mem::replace(&mut in_word, false) {
                let w = std::mem::take(&mut word);
                if std::mem::replace(&mut redirect, false) {
                    // `>&2`: a file descriptor, not a file.
                    if !w.chars().all(|c| c.is_ascii_digit()) {
                        cur.redirects.push(w);
                    }
                } else {
                    cur.argv.push(w);
                }
            } else {
                let _ = std::mem::replace(&mut redirect, false);
            }
            if !cur.argv.is_empty() || !cur.redirects.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        }};
    }

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    word.push(q);
                }
            }
            '"' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some(&n) if matches!(n, '"' | '\\' | '$' | '`') => {
                                word.push(n);
                                chars.next();
                            }
                            Some('\n') => {
                                chars.next();
                            }
                            _ => word.push('\\'),
                        },
                        q => word.push(q),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(n) => {
                    in_word = true;
                    word.push(n);
                }
            },
            '#' if !in_word => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
                end_command!();
            }
            ' ' | '\t' | '\r' => {
                if in_word {
                    let w = std::mem::take(&mut word);
                    in_word = false;
                    if redirect {
                        if !w.chars().all(|c| c.is_ascii_digit()) {
                            cur.redirects.push(w);
                        }
                    } else {
                        cur.argv.push(w);
                    }
                }
            }
            '\n' | ';' | '&' | '|' | '(' | ')' | '`' | '{' | '}' => {
                // `&>` and `>&` are redirects; `&&`, `||`, `|&`, `;;` are separators.
                if c == '&' && chars.peek() == Some(&'>') {
                    if in_word {
                        let w = std::mem::take(&mut word);
                        in_word = false;
                        if redirect {
                            if !w.chars().all(|c| c.is_ascii_digit()) {
                                cur.redirects.push(w);
                            }
                        } else {
                            cur.argv.push(w);
                        }
                    };
                    chars.next();
                    if chars.peek() == Some(&'>') {
                        chars.next();
                    }
                    redirect = true;
                } else {
                    end_command!();
                }
            }
            '>' | '<' => {
                // A number right before it is the descriptor (`2>file`), not an argument.
                if in_word && word.chars().all(|d| d.is_ascii_digit()) {
                    word.clear();
                    in_word = false;
                } else {
                    if in_word {
                        let w = std::mem::take(&mut word);
                        in_word = false;
                        if redirect {
                            if !w.chars().all(|c| c.is_ascii_digit()) {
                                cur.redirects.push(w);
                            }
                        } else {
                            cur.argv.push(w);
                        }
                    };
                }
                while matches!(chars.peek(), Some('>' | '<' | '&' | '|')) {
                    chars.next();
                }
                redirect = true;
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_command!();
    out
}

// ── hosts ────────────────────────────────────────────────────────────────────

/// The hosts a command reaches, lower case: URLs, `user@host:path`, and the host argument of `ssh`.
pub(crate) fn hosts_of(cmd: &Cmd) -> Vec<String> {
    let program = cmd.program();
    // `host:path` is a host for the programs that take one, and anywhere with a user in front (`git@host:path`).
    let takes_host = matches!(
        program.as_str(),
        "scp" | "rsync" | "git" | "sftp" | "curl" | "wget" | "nc" | "ncat" | "telnet"
    );
    let mut out = vec![];
    for w in cmd.words() {
        if let Some(h) = url_host(w).or_else(|| {
            if takes_host || w.contains('@') {
                scp_host(w)
            } else {
                None
            }
        }) {
            out.push(h);
        }
    }
    if matches!(program.as_str(), "ssh" | "mosh" | "autossh" | "sftp")
        && let Some(h) = ssh_host(&cmd.argv[1..])
    {
        out.push(h);
    }
    out.sort();
    out.dedup();
    out
}

/// The host of the first `scheme://[user[:password]@]host[:port]/...` in `w`.
fn url_host(w: &str) -> Option<String> {
    let rest = &w[w.find("://")? + 3..];
    let auth = rest.split(['/', '?', '#']).next()?;
    let host = auth.rsplit('@').next()?;
    let host = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The host of `[user@]host:path` (what scp, rsync and git over ssh take), and of `host:port`.
fn scp_host(w: &str) -> Option<String> {
    if w.contains("://") || w.starts_with(['/', '.', '-', '~']) || w.contains('=') {
        return None;
    }
    let (left, _) = w.split_once(':')?;
    let host = left.rsplit('@').next()?;
    // A single letter is a Windows drive.
    let ok = host.len() > 1
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    ok.then(|| host.to_ascii_lowercase())
}

/// The host `ssh` is asked for: the first word that is not an option or an option's value.
fn ssh_host(args: &[String]) -> Option<String> {
    const WITH_VALUE: &[&str] = &[
        "-b", "-c", "-D", "-E", "-e", "-F", "-I", "-i", "-J", "-L", "-l", "-m", "-O", "-o", "-p",
        "-Q", "-R", "-S", "-W", "-w",
    ];
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if WITH_VALUE.contains(&a) {
            i += 2;
        } else if a.starts_with('-') {
            i += 1;
        } else {
            let host = a.rsplit('@').next()?;
            return (!host.is_empty()).then(|| host.to_ascii_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cmds(line: &str) -> Vec<Vec<String>> {
        let input = json!({ "command": line });
        let call = Call {
            tool: "Bash",
            input: &input,
            work_dir: None,
            no_auto: false,
        };
        read_call(&call).cmds.into_iter().map(|c| c.argv).collect()
    }

    fn has(line: &str, argv: &[&str]) -> bool {
        cmds(line).iter().any(|c| c == argv)
    }

    #[test]
    fn a_wrapper_with_its_options_is_read_through() {
        for line in [
            "git push origin main",
            "sudo git push origin main",
            "sudo -u deploy -H git push origin main",
            "env GIT_SSH=x git push origin main",
            "env -i -u HOME X=1 git push origin main",
            "nohup git push origin main",
            "time -p git push origin main",
            "timeout -s KILL 30 git push origin main",
            "nice -n 5 git push origin main",
            "xargs -n1 git push origin main",
            "sh -c 'git push origin main'",
            "bash -lc \"cd x && git push origin main\"",
            "eval git push origin main",
            "find . -name x -exec git push origin main \\;",
            "git -C repo -c user.name=x push origin main",
            "/usr/bin/git push origin main",
            "FOO=1 git push origin main",
            "echo go && (git push origin main)",
            "echo $(git push origin main)",
            "sudo sh -c \"env X=1 xargs git push origin main\"",
            "exec -a x git push origin main",
            "stdbuf -o 0 git push origin main",
            "stdbuf -oL -eL git push origin main",
            "busybox git push origin main",
            "env -S 'git push origin main'",
            "env -S'git push origin main'",
            "env -iS 'git push origin main'",
            "env --split-string='git push origin main'",
            "env -i -u HOME -S 'git push origin main'",
            "env -S 'git push origin' main",
            "flock /tmp/l git push origin main",
            "flock -w 5 /tmp/l git push origin main",
            "flock -c 'git push origin main' /tmp/l",
            "taskset -c 0 git push origin main",
            "taskset 0x1 git push origin main",
            "chrt -f 10 git push origin main",
            "unshare -n git push origin main",
            "unshare -S 0 git push origin main",
            "nsenter -t 1 -n git push origin main",
            "strace -f -o /tmp/x git push origin main",
            "rlwrap git push origin main",
            "firejail --net=none git push origin main",
            "npx -c 'git push origin main'",
            "npm exec -c 'git push origin main'",
            "npm exec --call='git push origin main'",
            "script -q -c 'git push origin main' /dev/null",
            "watch -n 5 'git push origin main'",
            "watch git push origin main",
        ] {
            assert!(
                has(line, &["git", "push", "origin", "main"])
                    || has(line, &["/usr/bin/git", "push", "origin", "main"]),
                "{line}: {:?}",
                cmds(line)
            );
        }
    }

    #[test]
    fn a_word_only_named_is_not_a_command() {
        for line in [
            "echo git push origin main",
            "grep -rn 'git push origin main' src",
            "echo 'git push origin main' # git push origin main",
            "git push origin feat/x",
        ] {
            assert!(
                !has(line, &["git", "push", "origin", "main"]),
                "{line}: {:?}",
                cmds(line)
            );
        }
    }

    #[test]
    fn redirect_targets_are_kept_apart_and_a_descriptor_is_not_a_file() {
        let input = json!({"command": "echo x 2>&1 >> infra/prod.env; cat < in.txt"});
        let call = Call {
            tool: "Bash",
            input: &input,
            work_dir: None,
            no_auto: false,
        };
        let r = read_call(&call);
        assert_eq!(r.cmds[0].argv, ["echo", "x"]);
        assert_eq!(r.cmds[0].redirects, ["infra/prod.env"]);
        assert_eq!(r.cmds[1].redirects, ["in.txt"]);
    }

    #[test]
    fn hosts_come_from_urls_scp_paths_and_the_ssh_argument() {
        let h = |line: &str| {
            cmds(line); // parses
            let input = json!({"command": line});
            let call = Call {
                tool: "Bash",
                input: &input,
                work_dir: None,
                no_auto: false,
            };
            let mut all: Vec<String> = read_call(&call).cmds.iter().flat_map(hosts_of).collect();
            all.sort();
            all.dedup();
            all
        };
        assert_eq!(
            h("ssh -p 22 -i key deploy@Prod-3.example.com 'systemctl restart api'"),
            ["prod-3.example.com"]
        );
        assert_eq!(
            h("curl -H 'a: b' https://user:pw@api.example.com:8443/x?y=1"),
            ["api.example.com"]
        );
        assert_eq!(h("git clone git@github.com:owner/repo.git"), ["github.com"]);
        assert_eq!(
            h("rsync -a build/ deploy@host.example.com:/srv/app"),
            ["host.example.com"]
        );
        assert!(h("cat C:/x/y.txt build/out.txt").is_empty());
    }

    #[test]
    fn package_scripts_resolve_to_their_bodies_through_runners_and_each_other() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts": {"deploy": "bun run build && ssh prod-3 'systemctl restart api'", "build": "echo ok", "pre-ship": "x", "ship": "npm run deploy", "predeploy": "git push --force"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join("apps/web")).unwrap();
        std::fs::write(
            tmp.path().join("apps/web/package.json"),
            r#"{"scripts": {"dev": "sh -c 'rm -rf dist'"}}"#,
        )
        .unwrap();
        let read = |line: &str| {
            let input = json!({"command": line});
            let call = Call {
                tool: "Bash",
                input: &input,
                work_dir: Some(tmp.path()),
                no_auto: false,
            };
            read_call(&call)
        };
        for line in [
            "bun run deploy",
            "bun deploy",
            "npm run deploy",
            "pnpm run -s deploy",
            "yarn deploy",
            "bun run ship",
            "sudo sh -c 'bun run ship'",
        ] {
            let r = read(line);
            let deploys = r
                .cmds
                .iter()
                .any(|c| c.argv.first().map(String::as_str) == Some("ssh"));
            // npm, pnpm and yarn run predeploy; bun does not.
            assert!(deploys, "{line}: {:?}", r.cmds);
        }
        assert!(
            read("bun run deploy")
                .cmds
                .iter()
                .any(|c| c.argv == ["bun", "run", "deploy"])
        );
        assert!(
            read("bun deploy")
                .cmds
                .iter()
                .any(|c| c.argv == ["bun", "run", "deploy"])
        );
        assert!(
            read("npm run deploy")
                .cmds
                .iter()
                .any(|c| c.argv == ["git", "push", "--force"])
        );
        assert!(
            !read("bun run deploy")
                .cmds
                .iter()
                .any(|c| c.argv == ["git", "push", "--force"])
        );
        assert!(
            read("bun run --cwd apps/web dev")
                .cmds
                .iter()
                .any(|c| c.argv == ["rm", "-rf", "dist"])
        );
        // A script that is not there, and a `package.json` that is not JSON, add nothing.
        assert_eq!(read("bun run nothing").cmds.len(), 1);
        // Scripts that call each other end.
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts": {"a": "bun run b", "b": "bun run a"}}"#,
        )
        .unwrap();
        assert!(!read("bun run a").cmds.is_empty());
        std::fs::write(tmp.path().join("package.json"), "{").unwrap();
        assert_eq!(read("bun run a").cmds.len(), 1);
    }

    #[test]
    fn deep_nesting_is_kept_as_words() {
        let mut line = "ssh prod-3".to_string();
        for _ in 0..10 {
            line = format!("sh -c '{}'", line.replace('\'', "'\\''"));
        }
        assert!(
            cmds(&line)
                .iter()
                .any(|c| c.iter().any(|w| w.contains("prod-3")))
        );
    }
}
