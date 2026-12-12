//! `Builtin::NestedEngine`: a command that starts a coding agent (R16, #713).
//!
//! An agent started from inside a gated engine's call (`codex exec --dangerously-bypass-approvals-and-sandbox ...`,
//! `opencode run --auto ...`) runs its own calls inside the outer call, where neither hostd's gate nor the tripwire sees
//! them, and inherits the sign-in. This reads one command: the agent by its program name (`codex`, a path to it), or through a
//! package runner that fetches and runs its package (`npx @openai/codex`, `bunx opencode-ai@latest`, `pnpm dlx`, `npm exec`,
//! `yarn dlx`, `bun x`). It is a speed bump, not a guarantee: a copy of the binary under another name, a link, `node
//! path/to/codex.js` or a program that execs it is not seen. What binds an agent that gets past it is the crewmate's egress
//! rules and its own Linux user.

use super::command::Cmd;

/// Package runners and the words that make them fetch a package, with the options that take a value.
const LAUNCHERS: &[(&str, &[&str], &[&str])] = &[
    ("npx", &[], &["-p", "--package", "-c", "--call"]),
    ("bunx", &[], &["-p", "--package"]),
    ("pnpm", &["dlx"], &["--package", "-p"]),
    ("yarn", &["dlx"], &["-p", "--package"]),
    ("npm", &["exec"], &["-p", "--package", "-c", "--call"]),
    ("bun", &["x"], &["-p", "--package"]),
];

/// Whether `cmd` starts one of the agents of `data/agents.json`.
pub(crate) fn matches(cmd: &Cmd) -> bool {
    let agents = atlas_core::agents::all();
    let program = cmd.program();
    if agents.iter().any(|a| a.id == program || a.bin == program) {
        return true;
    }
    let args: Vec<&str> = cmd.argv.iter().skip(1).map(String::as_str).collect();
    let Some((_, words, with_value)) = LAUNCHERS.iter().find(|(p, _, _)| *p == program) else {
        return false;
    };
    let Some(rest) = args.strip_prefix(*words) else {
        return false;
    };
    // The first word that is not an option (or the value of one that takes a word) is the package.
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i];
        if a == "--" {
            i += 1;
            break;
        }
        if with_value.contains(&a) {
            i += 2;
        } else if a.starts_with('-') {
            i += 1;
        } else {
            break;
        }
    }
    let Some(pkg) = rest.get(i) else {
        return false;
    };
    // `@openai/codex@latest`, `opencode-ai@2.0.16`: the name before the version.
    let name = match pkg.strip_prefix('@') {
        Some(scoped) => scoped.find('@').map_or(*pkg, |at| &pkg[..at + 1]),
        None => pkg.split('@').next().unwrap_or(pkg),
    };
    agents
        .iter()
        .any(|a| a.id == name || a.bin == name || a.packages.iter().any(|p| p == name))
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

    #[test]
    fn an_agent_is_started_by_its_name_or_through_a_package_runner() {
        for line in [
            "codex exec x",
            "/usr/local/bin/opencode run go",
            "claude -p hi",
            "omp -p hi",
            "npx @openai/codex exec x",
            "npx -y @openai/codex@latest exec x",
            "npx --yes opencode-ai run go",
            "npx -p @openai/codex codex exec x",
            "bunx opencode-ai@2.0.16 run go",
            "bunx @anthropic-ai/claude-code -p hi",
            "pnpm dlx @openai/codex exec x",
            "yarn dlx @oh-my-pi/pi-coding-agent -p hi",
            "npm exec -- @openai/codex exec x",
            "bun x codex exec x",
        ] {
            assert!(matches(&cmd(line)), "{line}");
        }
        for line in [
            "npx prettier --write .",
            "bunx tsc",
            "pnpm dlx create-vite app",
            "npm exec eslint",
            "npm run codex",
            "echo codex",
            "git status",
            "ls opencode",
        ] {
            assert!(!matches(&cmd(line)), "{line}");
        }
    }
}
