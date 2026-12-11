//! `atlas crew mcp-exec [--env NAME=VALUE]... -- <command> [args]...` (#704, review F4): how an external MCP server is
//! started for a crewmate. The engine starts the wrapper, the wrapper starts the server, and **the server's environment
//! is rebuilt from nothing**: `PATH`, `HOME`, `LANG`, `TERM` (and the usual locale and temp-dir variables) from the
//! engine's own environment, plus the `--env` pairs of the owner's definition. The engine's environment holds the hook
//! token (`ATLAS_HOOK_TOKEN`) and every crewmate secret; a third-party server must see neither.
//!
//! This is a limit, not a sandbox: the server still runs as the crewmate's own user, so it can read what that user can
//! (the engine's `/proc/<pid>/environ`, the omp extension file that holds the token). Registering a server is a decision
//! to trust its code as the crewmate; isolating it from the token is the job of the engine-process binding of the
//! token (#972) or a user of its own.

use std::process::Command;

/// A variable name and its value.
pub type EnvPair = (String, String);

/// What the server keeps of the engine's environment.
pub const KEEP: [&str; 9] = [
    "PATH", "HOME", "LANG", "LC_ALL", "LC_CTYPE", "TERM", "TMPDIR", "TZ", "USER",
];

/// The command that runs `argv` with the environment `inherited` filtered to [`KEEP`] and `env` added on top.
pub fn command(
    argv: &[String],
    env: &[(String, String)],
    inherited: impl IntoIterator<Item = (String, String)>,
) -> Result<Command, String> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| "mcp-exec: no command to run".to_string())?;
    // tree-access: starts the owner's registered server as the crewmate's own user, by the owner's definition
    let mut cmd = Command::new(program);
    cmd.args(args).env_clear();
    for (k, v) in inherited {
        if KEEP.contains(&k.as_str()) {
            cmd.env(k, v);
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    Ok(cmd)
}

/// Parse `--env NAME=VALUE` pairs off the front of `args`; the rest is the command.
pub fn parse(args: &[String]) -> Result<(Vec<EnvPair>, Vec<String>), String> {
    let mut env = vec![];
    let mut i = 0;
    while i < args.len() && args[i] == "--env" {
        let pair = args
            .get(i + 1)
            .ok_or_else(|| "mcp-exec: --env needs NAME=VALUE".to_string())?;
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| format!("mcp-exec: {pair:?} is not NAME=VALUE"))?;
        env.push((k.to_string(), v.to_string()));
        i += 2;
    }
    Ok((env, args[i..].to_vec()))
}

/// Run it: replaces this process on Unix (the engine talks to the server directly, signals and all), waits and forwards
/// the exit code elsewhere.
pub fn run(args: &[String]) -> Result<i32, String> {
    let (env, argv) = parse(args)?;
    let mut cmd = command(&argv, &env, std::env::vars())?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        Err(format!("mcp-exec: cannot start {}: {e}", argv[0]))
    }
    #[cfg(not(unix))]
    {
        use atlas_core::sys::CommandExt as _;
        let status = cmd
            .no_window()
            .status()
            .map_err(|e| format!("mcp-exec: cannot start {}: {e}", argv[0]))?;
        Ok(status.code().unwrap_or(1))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn env_pairs_come_before_the_command_and_the_command_keeps_its_own_flags() {
        let (env, argv) = parse(&s(&[
            "--env", "A=1", "--env", "B=x=y", "npx", "--env", "-y",
        ]))
        .unwrap();
        assert_eq!(env, [("A".into(), "1".into()), ("B".into(), "x=y".into())]);
        assert_eq!(argv, s(&["npx", "--env", "-y"]));
        assert!(parse(&s(&["--env"])).is_err());
        assert!(parse(&s(&["--env", "novalue", "x"])).is_err());
        assert!(command(&[], &[], []).is_err());
    }

    // A server that dumps its environment sees neither the hook token nor a secret, and does see what it was given.
    #[test]
    fn a_server_sees_neither_the_hook_token_nor_a_secret() {
        let inherited = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/home/cm"),
            ("LANG", "C"),
            ("ATLAS_HOOK_TOKEN", "tok-123"),
            ("ATLAS_HOOK_PORT", "9"),
            ("ATLAS_CREWMATE_ID", "c1"),
            ("LINEAR_API_KEY", "lin-secret"),
            ("GITHUB_TOKEN", "gh-secret"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let argv = s(&["/usr/bin/env"]);
        let out = command(&argv, &[("TEAM".into(), "ATL".into())], inherited)
            .unwrap()
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let names: Vec<&str> = text.lines().filter_map(|l| l.split('=').next()).collect();
        for banned in [
            "ATLAS_HOOK_TOKEN",
            "ATLAS_HOOK_PORT",
            "ATLAS_CREWMATE_ID",
            "LINEAR_API_KEY",
            "GITHUB_TOKEN",
        ] {
            assert!(
                !names.contains(&banned),
                "{banned} reached the server: {text}"
            );
        }
        assert!(
            !text.contains("tok-123")
                && !text.contains("lin-secret")
                && !text.contains("gh-secret")
        );
        assert!(
            text.contains("TEAM=ATL") && text.contains("HOME=/home/cm") && text.contains("LANG=C"),
            "{text}"
        );
    }

    // The definition's own env wins over the engine's for a name both carry (the owner said it).
    #[test]
    fn the_definitions_env_wins_over_the_engines() {
        let inherited = vec![("TZ".to_string(), "UTC".to_string())];
        let out = command(
            &s(&["/usr/bin/env"]),
            &[("TZ".into(), "Brazil/East".into())],
            inherited,
        )
        .unwrap()
        .output()
        .unwrap();
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .contains("TZ=Brazil/East")
        );
    }
}
