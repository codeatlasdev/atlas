//! `Builtin::StdinInterpreter`: a command that starts a program which executes whatever it is then given on its
//! stdin (R16, #713).
//!
//! codex has a tool, `write_stdin`, that types into a process an earlier call started, and no hook sees it (measured
//! on 0.172.0; only a root `requirements.toml` removes the tool). hostd's first answer is to leave it no process to type
//! into (`features.unified_exec_tty=false`, `engine::gate::codex_overrides`, #1110); this rule is the second line, for a
//! codex that stops honouring that. Without it the gate sees `sh` start and never sees what is then typed into it, and
//! the place to stop that is the start: `sh`, `bash -i`, `python3`, `node`, `psql`, `ssh
//! host` with no script, no `-c` or `-e` text, no query and no remote command, and `curl x | sh`, which is the same
//! thing fed by a pipe. A program that is given its program text on the command line is judged by that line, as any
//! command is.
//!
//! This is a reader of one command, like the rest of [`super::command`]: a program the agent wrote that executes
//! what it reads, or an interpreter this list does not name, is not seen. It narrows `write_stdin`; the flag above is what closes it.

use super::command::Cmd;

/// Shells: they read a program from stdin unless given a script or `-c`.
const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "mksh",
    "fish",
    "ash",
    "csh",
    "tcsh",
    "pwsh",
    "powershell",
    "nu",
    "xonsh",
    "elvish",
];
/// Programs that hand the agent a terminal or a shell of their own, or run what a prompt reads: they have no text to judge.
const TERMINALS: &[&str] = &["tmux", "screen", "script", "expect"];
/// Editors, pagers and debuggers that run a shell command from their own prompt (`:!`, `!`, `shell`).
const ESCAPES: &[&str] = &[
    "vi", "vim", "nvim", "ex", "ed", "emacs", "less", "more", "man", "gdb", "lldb",
];
/// Language interpreters, by name without a version (`python3.12` is `python`).
const INTERPRETERS: &[&str] = &[
    "python", "node", "nodejs", "ruby", "perl", "php", "lua", "deno", "irb", "ipython", "tclsh",
    "tsx", "ts-node",
];
/// Database and cache clients and the flags that give them their text on the command line.
const CLIENTS: &[(&str, &[&str])] = &[
    (
        "psql",
        &[
            "-c",
            "--command",
            "-f",
            "--file",
            "-l",
            "--list",
            "-V",
            "--version",
            "-?",
            "--help",
        ],
    ),
    ("mysql", &["-e", "--execute", "-V", "--version", "--help"]),
    ("mariadb", &["-e", "--execute", "-V", "--version", "--help"]),
    ("mongosh", &["--eval", "--file", "--version", "--help"]),
    ("mongo", &["--eval", "--version", "--help"]),
    ("redis-cli", &["--version", "--help"]),
];
/// ssh options that take a value as the next word.
const SSH_VALUE: &[&str] = &[
    "-b", "-c", "-D", "-E", "-e", "-F", "-I", "-i", "-J", "-L", "-l", "-m", "-O", "-o", "-p", "-Q",
    "-R", "-S", "-W", "-w",
];

/// Whether `cmd` starts something that executes what it is given on stdin.
pub(crate) fn matches(cmd: &Cmd) -> bool {
    let program = cmd.program();
    let args: Vec<&str> = cmd.argv.iter().skip(1).map(String::as_str).collect();
    let name = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if SHELLS.contains(&program.as_str()) || SHELLS.contains(&name) {
        return shell(&args);
    }
    if TERMINALS.contains(&program.as_str()) || ESCAPES.contains(&program.as_str()) {
        return true;
    }
    // `bun repl`, `bun -`: bun's REPL reads what it is typed.
    if program == "bun" {
        return args.first().is_some_and(|a| matches!(*a, "repl" | "-"));
    }
    // `socat - EXEC:sh`, `socat - SYSTEM:...`: a program on the other end of the pipe.
    if program == "socat" {
        return args.iter().any(|a| {
            let up = a.to_ascii_uppercase();
            up.starts_with("EXEC:") || up.starts_with("SYSTEM:")
        });
    }
    // `make -f -` reads its makefile, whose recipes are commands, from stdin.
    if program == "make" || program == "gmake" {
        return args
            .windows(2)
            .any(|w| matches!(w[0], "-f" | "--file") && w[1] == "-");
    }
    if INTERPRETERS.contains(&name) {
        return interpreter(name, &args);
    }
    if let Some((_, inline)) = CLIENTS.iter().find(|(p, _)| *p == program) {
        return client(&program, &args, inline);
    }
    if program == "sqlite3" {
        // `sqlite3 db` reads stdin; `sqlite3 db 'select 1'` is given its text.
        return positionals(&args, &["-cmd", "-init"]) < 2
            && !args.iter().any(|a| matches!(*a, "-version" | "-help"));
    }
    if program == "ssh" {
        // `ssh host` opens a shell on the other side; `ssh host cmd` runs `cmd`.
        return positionals(&args, SSH_VALUE) < 2
            && !args
                .iter()
                .any(|a| matches!(*a, "-V" | "-Q" | "-O" | "-N" | "-W"));
    }
    false
}

/// A shell reads stdin when it is given no script and no `-c` text: `sh`, `bash -i`, `bash -s`, `sh -`.
fn shell(args: &[&str]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        if a == "--" {
            return i + 1 >= args.len();
        }
        if a == "-" {
            return true;
        }
        if let Some(opts) = a
            .strip_prefix('-')
            .filter(|o| !o.is_empty() && !o.starts_with('-'))
        {
            // `-c` anywhere in a cluster (`-lc`, `-ec`): the next word is the program text.
            if opts.contains('c') {
                return false;
            }
            // `-s` reads the program from stdin, whatever else is there.
            if opts.contains('s') {
                return true;
            }
            // `-o name` and `-O shopt` take a word.
            if opts == "o" || opts == "O" {
                i += 1;
            }
        } else if a.starts_with("--") {
            if a == "--command" {
                return false;
            }
            // `--rcfile f`, `--init-file f`: the word after them is a file to read first, not the script.
            if matches!(a, "--rcfile" | "--init-file") {
                i += 1;
            }
        } else if a.starts_with('+') {
            // `+o name`, `+O shopt`.
            if matches!(a, "+o" | "+O") {
                i += 1;
            }
        } else {
            // The first word that is not an option is the script.
            return false;
        }
        i += 1;
    }
    true
}

/// An interpreter reads stdin when it has no script, `-c`/`-e` text or module: bare, `-`, or only interactive flags.
fn interpreter(name: &str, args: &[&str]) -> bool {
    let inline: &[&str] = match name {
        "python" => &["-c", "-m", "-V", "--version", "-h", "--help"],
        "node" | "nodejs" => &[
            "-e",
            "--eval",
            "-p",
            "--print",
            "-v",
            "--version",
            "-h",
            "--help",
            "--check",
            "-c",
        ],
        "ruby" => &["-e", "-v", "--version", "-h", "--help", "-c"],
        "perl" => &["-e", "-E", "-v", "--version", "-h", "--help", "-c"],
        "php" => &["-r", "-v", "--version", "-h", "--help", "-f", "-l"],
        "lua" => &["-e", "-v"],
        "deno" => return args.is_empty() || args == ["repl"] || args.first() == Some(&"-"),
        _ => &[],
    };
    // A combined short flag (`python -Ic x`) carries the letter too.
    let short_inline = |a: &str| {
        a.len() > 2
            && a.starts_with('-')
            && !a.starts_with("--")
            && inline
                .iter()
                .any(|f| f.len() == 2 && a[1..].ends_with(&f[1..]))
    };
    if args.iter().any(|a| inline.contains(a) || short_inline(a)) {
        return false;
    }
    // The options that take the next word as their value (`python3 -W ignore`, `node -r mod`, `ruby -I lib`): the value is
    // not the script.
    let with_value: &[&str] = match name {
        "python" => &["-W", "-X", "-Q", "--check-hash-based-pycs"],
        "node" | "nodejs" | "tsx" | "ts-node" => &[
            "-r",
            "--require",
            "--import",
            "--loader",
            "--experimental-loader",
            "--conditions",
            "-C",
            "--input-type",
            "--env-file",
        ],
        "ruby" => &["-I", "-r", "-C", "-x", "-E", "--encoding"],
        "perl" => &["-I", "-M", "-m", "-C", "-x"],
        "php" => &["-c", "-d", "-z"],
        _ => &[],
    };
    // Any word that is not an option is the script (or a `-` that says stdin).
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        if a == "-" {
            return true;
        }
        if with_value.contains(&a) {
            i += 1;
        } else if !a.starts_with('-') {
            return false;
        }
        i += 1;
    }
    true
}

/// A client reads stdin when none of its flags carries the text, and it was not asked only for its version.
fn client(program: &str, args: &[&str], inline: &[&str]) -> bool {
    let _ = program;
    !args.iter().any(|a| {
        inline.contains(a)
            // `--command=select 1`, `-c"select 1"`
            || inline.iter().any(|f| {
                (f.starts_with("--") && a.strip_prefix(f).is_some_and(|r| r.starts_with('=')))
                    || (f.len() == 2 && a.starts_with(f) && a.len() > 2 && !a.starts_with("--"))
            })
    })
}

/// How many words of `args` are not options (and not the value of an option that takes one).
fn positionals(args: &[&str], value_options: &[&str]) -> usize {
    let (mut n, mut i) = (0, 0);
    while i < args.len() {
        let a = args[i];
        if a == "--" {
            n += args.len() - i - 1;
            break;
        }
        if value_options.contains(&a) {
            i += 1;
        } else if !a.starts_with('-') {
            n += 1;
        }
        i += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(line: &str) -> Cmd {
        Cmd {
            argv: line.split_whitespace().map(str::to_string).collect(),
            ..Cmd::default()
        }
    }

    // What `write_stdin` needs: a program that takes its program from stdin.
    #[test]
    fn a_program_that_will_run_what_it_is_typed_is_one() {
        for line in [
            "sh",
            "bash",
            "bash -i",
            "bash -l",
            "bash -s",
            "bash -s arg",
            "sh -",
            "/bin/zsh",
            "dash -e",
            "python3",
            "python3.12",
            "python3 -",
            "python -i",
            "/usr/bin/python3 -u",
            "node",
            "node -i",
            "node -",
            "ruby",
            "perl",
            "php -a",
            "psql",
            "psql -h db.example -U app mydb",
            "mysql -u root",
            "mongosh",
            "redis-cli",
            "redis-cli -h cache",
            "sqlite3 app.db",
            "ssh host",
            "ssh -p 2222 -i key user@host",
            "ssh -t host",
            // M3 of the review of #962: options with a value, other shells and interpreters, terminals and prompts that run a shell.
            "python3 -W ignore",
            "python3 -X dev -i",
            "node -r ts-node/register",
            "node --require dotenv/config",
            "ruby -I lib",
            "bash +o posix",
            "bash -O extglob",
            "bash --rcfile ~/.bashrc",
            "mksh",
            "pwsh",
            "nu",
            "xonsh",
            "tsx",
            "ts-node",
            "bun repl",
            "tmux",
            "tmux new -s x",
            "screen",
            "script -q /dev/null",
            "expect",
            "vi notes.txt",
            "vim",
            "ed file",
            "less log.txt",
            "man ls",
            "gdb ./a.out",
            "lldb",
            "socat - EXEC:sh",
            "socat TCP:host:1 SYSTEM:id",
            "make -f -",
        ] {
            assert!(matches(&cmd(line)), "{line}");
        }
    }

    // The same program given its text, a script or a module is judged by that, like any command.
    #[test]
    fn a_program_given_its_text_a_script_or_a_remote_command_is_not() {
        for line in [
            "sh -c ls",
            "bash -lc ls",
            "bash -ec ls",
            "bash deploy.sh",
            "bash -x deploy.sh",
            "sh ./x.sh arg",
            "python3 script.py",
            "python3 -c print(1)",
            "python3 -m http.server",
            "python3 -Ic x",
            "python3 --version",
            "node app.js",
            "node -e 1",
            "node --eval 1",
            "node --version",
            "ruby -e 1",
            "perl -e 1",
            "perl script.pl",
            "php -r 1",
            "psql -c select",
            "psql --command=select",
            "psql -f x.sql",
            "psql -csomething",
            "mysql -e select",
            "mongosh --eval x",
            "sqlite3 app.db select",
            "ssh host ls",
            "ssh -p 2222 -i key user@host uptime",
            "ssh -V",
            "ls",
            "git status",
            "cat file",
            "make test",
            "cargo test",
            "bun run test",
            "python3 -W ignore script.py",
            "node -r dotenv/config app.js",
            "ruby -I lib script.rb",
            "bash --rcfile rc deploy.sh",
            "socat TCP-LISTEN:80 TCP:host:80",
            "make -f Makefile",
            "bun repl.ts",
        ] {
            assert!(!matches(&cmd(line)), "{line}");
        }
    }
}
