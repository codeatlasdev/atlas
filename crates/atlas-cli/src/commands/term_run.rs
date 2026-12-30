//! `atlas term run -- <command>`: the command is started by hostd, not by this terminal. macOS cuts a program whose login
//! ended off from the system for good (`atlas_core::sys::login_ended`), while hostd goes on in the login that is open: a
//! terminal or an agent left behind still opens windows, signs and uses SSH through it.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use anyhow::{Result, anyhow, bail};
use atlas_i18n::t;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use clap::Args;
use serde_json::{Value, json};

/// Set for what hostd runs: hostd learns within a minute that its own login ended, and a command that starts itself
/// again through it must not go round until then.
const THROUGH_HOSTD: &str = "ATLAS_TERM_RUN";

/// What `timeout` answers for a command it stopped.
const TIMED_OUT: i32 = 124;

#[derive(Debug, Clone, Args)]
pub struct Run {
    /// Hand the command what this one reads on stdin
    #[arg(long)]
    stdin: bool,
    /// Stop the command after this many seconds (exit code 124)
    #[arg(long, value_name = "SECONDS", default_value_t = 600)]
    timeout: u64,
    /// The command and its arguments, after `--`
    #[arg(last = true, required = true)]
    argv: Vec<String>,
}

/// This same command, run by hostd: for one that opens a window, asked for in a login that is over.
pub(super) async fn myself() -> Result<()> {
    let exe = std::env::current_exe()?;
    let words = std::iter::once(exe.into_os_string()).chain(std::env::args_os().skip(1));
    let run = Run {
        stdin: false,
        timeout: 600,
        argv: words.map(|w| w.to_string_lossy().into_owned()).collect(),
    };
    run.run(false).await
}

impl Run {
    /// Runs the command in this folder with this environment, then leaves with its exit code.
    pub(super) async fn run(&self, json_out: bool) -> Result<()> {
        let input = if self.stdin {
            let mut data = Vec::new();
            std::io::stdin().read_to_end(&mut data)?;
            Some(B64.encode(data))
        } else {
            None
        };
        let c = super::hostd::term_host().await?;
        let round = std::env::var_os(THROUGH_HOSTD).is_some() && atlas_core::sys::login_ended();
        if round || c.call("info", json!({})).await?["login_ended"] == true {
            bail!("{}", t!("cmd_hostd_run_login_over"));
        }
        let ran = c
            .call(
                "exec",
                json!({
                    "cwd": std::env::current_dir()?,
                    "argv": self.argv,
                    "env": env(),
                    "stdin": input,
                    "timeout_ms": self.timeout.saturating_mul(1000),
                }),
            )
            .await?;
        let out = |key: &str| -> Result<Vec<u8>> {
            B64.decode(ran[key].as_str().unwrap_or_default())
                .map_err(|e| anyhow!("{key}: {e}"))
        };
        let (stdout, stderr) = (out("stdout")?, out("stderr")?);
        if json_out {
            let text = |b: &[u8]| Value::from(String::from_utf8_lossy(b));
            println!(
                "{}",
                json!({
                    "code": ran["code"],
                    "stdout": text(&stdout),
                    "stderr": text(&stderr),
                    "timed_out": ran["timed_out"],
                })
            );
        } else {
            std::io::stdout().write_all(&stdout)?;
            std::io::stderr().write_all(&stderr)?;
        }
        let code = match ran["code"].as_i64() {
            Some(code) => code as i32,
            None if ran["timed_out"] == true => {
                eprintln!("{}", t!("cmd_hostd_run_timed_out", secs = self.timeout));
                TIMED_OUT
            }
            None => 1,
        };
        std::io::stdout().flush()?;
        std::process::exit(code)
    }
}

/// This terminal's environment without what names its login: the command gets hostd's.
fn env() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| !atlas_core::sys::LOGIN_VARS.contains(&k.as_str()))
        .chain([(THROUGH_HOSTD.to_string(), "1".to_string())])
        .collect()
}
