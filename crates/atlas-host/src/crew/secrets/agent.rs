//! What the agent runs: `atlas crew secret get NAME` and `atlas crew secret exec`. Both ask hostd (the crewmate's own
//! hook channel, the endpoint of its environment, like the git credential helper) for a lease, and nothing is written
//! anywhere: the value is in this process for the length of the command.
//!
//! `exec` puts the value in the **child's** environment only, never on a command line (`/proc/<pid>/cmdline` is
//! readable by more than the agent) and forwards the child's exit code. `get` prints the value, and hostd refuses it
//! unless the owner allowed printing that secret: a printed value is in the agent's transcript, and so in its
//! provider's logs.

use std::io::Write;
use std::time::Duration;

use serde_json::json;

use crate::crew::github::app::helper::{Endpoint, ask_route};

/// One lease: what hostd answered.
struct Lease {
    value: String,
    id: String,
    expires_at: u64,
}

fn fetch(
    env: &impl Fn(&str) -> Option<String>,
    name: &str,
    via: &str,
    server: Option<&str>,
) -> Result<Lease, String> {
    let ep = Endpoint::from_env(env)
        .ok_or("not running inside a crewmate task (no hostd endpoint in the environment)")?;
    let mut body = json!({"pane_key": ep.pane_key, "name": name, "via": via});
    if let Some(server) = server {
        body["server"] = json!(server);
    }
    // A held read waits for the owner: as long as an approval does.
    let v = ask_route(&ep, "secret", &body.to_string(), Duration::from_secs(1810))?;
    Ok(Lease {
        value: v["value"]
            .as_str()
            .ok_or("hostd sent no value")?
            .to_string(),
        id: v["lease"]["id"].as_str().unwrap_or_default().to_string(),
        expires_at: v["lease"]["expires_at"].as_u64().unwrap_or(0),
    })
}

/// `atlas crew secret get NAME [--json]`: the value on stdout (a newline after it), or `{name, value, lease}`.
pub fn get(
    name: &str,
    json: bool,
    mut out: impl Write,
    mut err: impl Write,
    env: impl Fn(&str) -> Option<String>,
) -> i32 {
    match fetch(&env, name, "get", None) {
        Ok(l) => {
            let text = if json {
                json!({"name": name, "value": l.value, "lease": {"id": l.id, "expires_at": l.expires_at}})
                    .to_string()
            } else {
                l.value
            };
            if writeln!(out, "{text}").is_err() {
                return 1;
            }
            0
        }
        Err(e) => {
            // i18n-ignore: stderr of the agent's command, read in its log
            let _ = writeln!(err, "atlas crew secret: {e}");
            1
        }
    }
}

/// The command of `atlas crew secret exec` with each leased secret in **its** environment (and in nothing else's): the
/// leases are read first, so a secret hostd refuses ends it before anything runs. `Err` is the exit code, with the
/// reason already on `err`.
pub fn prepare(
    vars: &[(String, String)],
    server: Option<&str>,
    command: &[String],
    mut err: impl Write,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<std::process::Command, i32> {
    let Some((program, args)) = command.split_first() else {
        // i18n-ignore: stderr of the agent's command, read in its log
        let _ = writeln!(err, "atlas crew secret exec: no command after `--`");
        return Err(2);
    };
    // tree-access: becomes the agent's own command as the crewmate; never run by hostd
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    for (var, name) in vars {
        match fetch(env, name, "exec", server) {
            Ok(l) => {
                cmd.env(var, l.value);
            }
            Err(e) => {
                // i18n-ignore: stderr of the agent's command, read in its log
                let _ = writeln!(err, "atlas crew secret: {e}");
                return Err(1);
            }
        }
    }
    Ok(cmd)
}

/// `atlas crew secret exec [--env VAR=NAME]… [NAME]… -- <command>`: the command with each secret in its environment.
/// A bare `NAME` is `NAME=NAME`. Returns the command's exit code (127 and 126 as a shell does); a secret hostd refuses
/// ends it before anything runs, with the reason on stderr.
pub fn exec(
    vars: &[(String, String)],
    server: Option<&str>,
    command: &[String],
    mut err: impl Write,
    env: impl Fn(&str) -> Option<String>,
) -> i32 {
    let mut cmd = match prepare(vars, server, command, &mut err, &env) {
        Ok(c) => c,
        Err(code) => return code,
    };
    let program = command[0].as_str();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        // i18n-ignore: stderr of the agent's command, read in its log
        let _ = writeln!(err, "atlas crew secret exec: {program}: {e}");
        if e.kind() == std::io::ErrorKind::NotFound {
            127
        } else {
            126
        }
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(s) => s.code().unwrap_or(1),
            Err(e) => {
                // i18n-ignore: stderr of the agent's command, read in its log
                let _ = writeln!(err, "atlas crew secret exec: {program}: {e}");
                if e.kind() == std::io::ErrorKind::NotFound {
                    127
                } else {
                    126
                }
            }
        }
    }
}

/// `VAR=NAME` or `NAME` of the command line.
pub fn parse_var(s: &str) -> Option<(String, String)> {
    let (var, name) = s.split_once('=').unwrap_or((s, s));
    let ok = |x: &str| {
        !x.is_empty()
            && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !x.starts_with(|c: char| c.is_ascii_digit())
    };
    (ok(var) && ok(name)).then(|| (var.to_string(), name.to_string()))
}
