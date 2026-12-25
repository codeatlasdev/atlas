//! `atlas crew mcp-exec [--env NAME=VALUE]... [--keep NAME]... -- <command> [args]...` (#704, review F4): how an external MCP server is
//! started for a crewmate. The engine starts the wrapper, the wrapper starts the server, and **the server's environment
//! is rebuilt from nothing**: `PATH`, `HOME`, `LANG`, `TERM` (and the usual locale and temp-dir variables) from the
//! engine's own environment, plus the `--env` pairs of the owner's definition. The engine's environment holds the hook
//! token (`ATLAS_HOOK_TOKEN`) and every crewmate secret; a third-party server must see neither.
//!
//! A server that needs a secret (#991) is started as `atlas crew secret exec --env NAME=NAME -- atlas crew mcp-exec
//! --keep NAME -- <command>`: `secret exec` leases the value (audited with the task, refused when revoked) into **this**
//! process's environment, and `--keep NAME` lets exactly that name through the rebuild to the server. The value is in no
//! config file and not in the engine's environment.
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

/// What `mcp-exec` was asked to run.
#[derive(Debug, PartialEq, Eq)]
pub struct Spec {
    /// `--env NAME=VALUE`: the definition's own variables.
    pub env: Vec<EnvPair>,
    /// `--keep NAME`: variables of the inherited environment that also reach the server (a leased secret).
    pub keep: Vec<String>,
    /// The command and its arguments.
    pub argv: Vec<String>,
}

/// The command that runs `argv` with the environment `inherited` filtered to [`KEEP`] and the `keep` names, and `env`
/// added on top.
pub fn command(
    spec: &Spec,
    inherited: impl IntoIterator<Item = (String, String)>,
) -> Result<Command, String> {
    let Spec { env, keep, argv } = spec;
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| "mcp-exec: no command to run".to_string())?;
    // tree-access: starts the owner's registered server as the crewmate's own user, by the owner's definition. No window of its own: it runs in the agent's console
    // ast-grep-ignore: child-without-no-window
    let mut cmd = Command::new(program);
    cmd.args(args).env_clear();
    for (k, v) in inherited {
        if KEEP.contains(&k.as_str()) || keep.contains(&k) {
            cmd.env(k, v);
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    Ok(cmd)
}

/// Whether a variable of the engine's environment may be let through to a server by name: never hostd's own, and
/// never what the spawn helper refuses a child.
pub(crate) fn keepable(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with("ATLAS_")
        && !super::spawn::validate::env_forbidden(name)
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Parse `--env NAME=VALUE` pairs and `--keep NAME` names off the front of `args`; the rest is the command.
pub fn parse(args: &[String]) -> Result<Spec, String> {
    let (mut env, mut keep) = (vec![], vec![]);
    let mut i = 0;
    while i < args.len() && (args[i] == "--env" || args[i] == "--keep") {
        let flag = args[i].as_str();
        let value = args
            .get(i + 1)
            .ok_or_else(|| format!("mcp-exec: {flag} needs a value"))?;
        if flag == "--keep" {
            if !keepable(value) {
                return Err(format!("mcp-exec: {value:?} cannot be passed to a server"));
            }
            keep.push(value.clone());
        } else {
            let (k, v) = value
                .split_once('=')
                .ok_or_else(|| format!("mcp-exec: {value:?} is not NAME=VALUE"))?;
            env.push((k.to_string(), v.to_string()));
        }
        i += 2;
    }
    Ok(Spec {
        env,
        keep,
        argv: args[i..].to_vec(),
    })
}

/// Run it: replaces this process on Unix (the engine talks to the server directly, signals and all), waits and forwards
/// the exit code elsewhere.
pub fn run(args: &[String]) -> Result<i32, String> {
    let spec = parse(args)?;
    let mut cmd = command(&spec, std::env::vars())?;
    let argv = &spec.argv;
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
        let spec = parse(&s(&[
            "--env", "A=1", "--keep", "K", "--env", "B=x=y", "npx", "--env", "-y",
        ]))
        .unwrap();
        assert_eq!(
            spec.env,
            [("A".into(), "1".into()), ("B".into(), "x=y".into())]
        );
        assert_eq!(spec.keep, ["K"]);
        assert_eq!(spec.argv, s(&["npx", "--env", "-y"]));
        assert!(parse(&s(&["--env"])).is_err());
        assert!(parse(&s(&["--keep"])).is_err());
        assert!(parse(&s(&["--env", "novalue", "x"])).is_err());
        let none = Spec {
            env: vec![],
            keep: vec![],
            argv: vec![],
        };
        assert!(command(&none, []).is_err());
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
        let spec = Spec {
            env: vec![("TEAM".into(), "ATL".into())],
            keep: vec![],
            argv: s(&["/usr/bin/env"]),
        };
        let out = command(&spec, inherited).unwrap().output().unwrap();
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
        let spec = Spec {
            env: vec![("TZ".into(), "Brazil/East".into())],
            keep: vec![],
            argv: s(&["/usr/bin/env"]),
        };
        let out = command(&spec, inherited).unwrap().output().unwrap();
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .contains("TZ=Brazil/East")
        );
    }

    // #991: a leased secret reaches the server by the name `--keep` gives it, and nothing else of the engine's
    // environment does; hostd's own variables and the ones a child may never set cannot be named.
    #[test]
    fn a_kept_name_reaches_the_server_and_only_that_one() {
        let inherited = [
            ("PATH", "/usr/bin:/bin"),
            ("LINEAR_API_KEY", "lin-secret"),
            ("GITHUB_TOKEN", "gh-secret"),
            ("ATLAS_HOOK_TOKEN", "tok-123"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let spec = parse(&s(&["--keep", "LINEAR_API_KEY", "/usr/bin/env"])).unwrap();
        let out = command(&spec, inherited).unwrap().output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("LINEAR_API_KEY=lin-secret"), "{text}");
        for leaked in ["GITHUB_TOKEN", "gh-secret", "ATLAS_", "tok-123"] {
            assert!(
                !text.contains(leaked),
                "{leaked} reached the server: {text}"
            );
        }
        for bad in ["ATLAS_HOOK_TOKEN", "PATH", "LD_PRELOAD", "A=B", "", "a-b"] {
            assert!(parse(&s(&["--keep", bad, "x"])).is_err(), "{bad:?}");
        }
    }
}
