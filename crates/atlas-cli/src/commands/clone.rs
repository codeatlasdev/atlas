//! `atlas clone`: a git repository onto this computer or another of yours, over hostd's `clone_*` commands, then added to
//! the app's projects. `--json` is one document with `ok`, and on a refusal `code` and `message`. Exit 0 done, 1 refused,
//! 130 interrupted.

use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use atlas_core::progress::Coded;
use atlas_host::client::HostClient;
use atlas_host::paths;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use atlas_work::worktrees::registry;
use clap::Args;
use serde_json::{Value, json};

use super::computers::OnArg;

const POLL: Duration = Duration::from_millis(200);
const RETRY: Duration = Duration::from_secs(1);
/// How long a place may not answer before its clone is given up on.
const OUTAGE: Duration = Duration::from_secs(120);
const EXIT_INTERRUPTED: i32 = 130;

#[derive(Debug, Args)]
pub struct CloneArgs {
    /// A git URL (https, ssh, git@host:path), owner/repo of GitHub, or a folder with a repository
    source: String,

    /// The folder to make (default: the repository's name, here)
    dir: Option<PathBuf>,

    /// Say what it would do and change nothing
    #[arg(long)]
    dry_run: bool,

    /// Clone even when a clone of the same repository is already there
    #[arg(long)]
    again: bool,

    /// Print one JSON document
    #[arg(long)]
    json: bool,

    #[command(flatten)]
    on: OnArg,
}

/// What a refusal says to a person, and what to type next.
fn words(code: &str, detail: &str, path: &str) -> (String, Option<&'static str>) {
    match code {
        "clone.bad_source" => (t!("cmd_clone_bad_source"), None),
        "clone.secret_in_url" => (t!("cmd_clone_secret_in_url"), None),
        "clone.bad_folder" => (t!("cmd_clone_bad_folder", path = path), None),
        "clone.exists" => (t!("cmd_clone_exists", path = path), None),
        "clone.auth" => (t!("cmd_clone_auth"), Some("gh auth login")),
        "clone.host_key" => (t!("cmd_clone_host_key"), Some("ssh -T git@github.com")),
        "clone.not_found" => (t!("cmd_clone_not_found"), None),
        "clone.network" => (t!("cmd_clone_network"), None),
        "clone.disk" => (t!("cmd_clone_disk"), Some("atlas machine status")),
        "clone.denied" => (t!("cmd_clone_denied", path = path), None),
        "clone.no_git" => (t!("cmd_clone_no_git"), None),
        "clone.cancelled" => (t!("cmd_clone_cancelled"), None),
        "clone.already_cloned" => (t!("cmd_clone_already", path = path), None),
        "clone.too_old" => (t!("cmd_clone_too_old"), Some("atlas update")),
        _ => (t!("cmd_clone_failed", detail = detail), None),
    }
}

/// Say why nothing was cloned and end the command.
fn refuse(code: &str, detail: &str, path: &str, json_output: bool, status: i32) -> ! {
    let (sentence, next) = words(code, detail, path);
    if json_output {
        let mut doc = json!({"ok": false, "code": code, "message": detail});
        if !path.is_empty() {
            doc["path"] = path.into();
        }
        if let Some(next) = next {
            doc["next"] = next.into();
        }
        println!("{doc}");
    } else {
        let out = Out::stderr();
        eprintln!("{}", out.line(Mark::Failed, &sentence));
        // What git itself said, for the person who can read it.
        for line in detail.lines().filter(|l| l.starts_with("fatal:")).take(3) {
            eprintln!("{}", out.dim(&format!("    {line}")));
        }
        if let Some(next) = next {
            eprintln!("{}", out.next(next, ""));
        }
    }
    std::process::exit(status);
}

fn refuse_error(e: &anyhow::Error, json_output: bool) -> ! {
    match e.downcast_ref::<Coded>() {
        Some(c) => {
            let path = c.args.get("path").and_then(Value::as_str).unwrap_or("");
            refuse(c.code, &c.message, path, json_output, 1)
        }
        None => refuse("error", &format!("{e:#}"), "", json_output, 1),
    }
}

fn phase_words(phase: &str) -> String {
    match phase {
        "prepare" => t!("cmd_clone_phase_prepare"),
        "receive" => t!("cmd_clone_phase_receive"),
        "resolve" => t!("cmd_clone_phase_resolve"),
        "checkout" => t!("cmd_clone_phase_checkout"),
        _ => t!("cmd_clone_phase_connect"),
    }
}

/// A folder as the folder it is in and its name.
fn split(dir: &Path) -> Option<(Option<String>, String)> {
    // It may be a path of another computer: both separators count.
    let all = dir.to_string_lossy();
    let path = all.trim_end_matches(['/', '\\']);
    let named = |n: &str| !matches!(n, "" | "." | "..");
    let Some(at) = path.rfind(['/', '\\']) else {
        return named(path).then(|| (None, path.to_string()));
    };
    let (parent, name) = (&path[..at], &path[at + 1..]);
    // `/shop` is in `/`, and `C:\shop` in `C:\`.
    let parent = if parent.is_empty() || parent.ends_with(':') {
        &path[..=at]
    } else {
        parent
    };
    named(name).then(|| (Some(parent.to_string()), name.to_string()))
}

impl CloneArgs {
    pub async fn run(self) -> Result<()> {
        let json_output = self.json;
        if let Err(e) = self.act().await {
            refuse_error(&e, json_output);
        }
        Ok(())
    }

    /// `{source, parent?, name?}`: a folder given here is against where the command runs; on another computer it is
    /// that computer's.
    fn request(&self, here: &Path) -> Result<Value> {
        let local = self.on.on.is_none();
        let as_path = Path::new(&self.source);
        // `../shop` is a folder here, and hostd runs somewhere else.
        let source = if local && as_path.is_dir() && self.source.starts_with('.') {
            atlas_core::paths::canonical(as_path)?
                .to_string_lossy()
                .into_owned()
        } else {
            self.source.clone()
        };
        let mut args = json!({"source": source});
        match &self.dir {
            Some(dir) => {
                let dir = if local && !dir.starts_with("~") {
                    std::path::absolute(here.join(dir))?
                } else {
                    dir.clone()
                };
                let (parent, name) = split(&dir).with_context(|| {
                    t!("cmd_clone_bad_folder", path = dir.display().to_string())
                })?;
                args["name"] = name.into();
                if let Some(parent) = parent {
                    args["parent"] = parent.into();
                }
            }
            None if local => args["parent"] = here.to_string_lossy().into_owned().into(),
            None => {}
        }
        Ok(args)
    }

    async fn act(self) -> Result<()> {
        let dir = paths::base();
        let exe = std::env::current_exe()?;
        let (client, host) = match self.on.client(self.json).await {
            Some(remote) => (remote, Some(self.computer_host().await?)),
            None => (local(&dir, &exe).await?, None),
        };
        let info = client.call("info", json!({})).await?;
        if !info["caps"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c == "clone"))
        {
            refuse(
                "clone.too_old",
                "hostd is older than `atlas clone`",
                "",
                self.json,
                1,
            );
        }
        let request = self.request(&std::env::current_dir()?)?;
        let plan = client.call("clone_plan", request.clone()).await?;
        if self.dry_run {
            self.show_plan(&plan);
            return Ok(());
        }
        let dest = plan["dest"].as_str().unwrap_or_default().to_string();
        if !self.again
            && let Some(found) = plan["existing"][0].as_str()
        {
            refuse(
                "clone.already_cloned",
                "a clone of this repository is already there; --again clones another",
                found,
                self.json,
                1,
            );
        }
        let started = client.call("clone_start", request).await?;
        let job = started["job"].as_str().unwrap_or_default().to_string();
        self.follow(client, &job, &dest).await?;
        let (project, added) =
            registry::edit(|entries| Ok(registry::add(entries, host.as_deref(), &dest)))
                .map_err(anyhow::Error::msg)?;
        if self.json {
            println!(
                "{}",
                json!({"ok": true, "path": dest, "url": plan["url"], "project": project, "added": added})
            );
        } else {
            let out = Out::stdout();
            println!(
                "{}",
                out.line(Mark::Done, &t!("cmd_clone_done", path = out.strong(&dest)))
            );
        }
        Ok(())
    }

    /// The host the app keeps this computer's projects under.
    async fn computer_host(&self) -> Result<String> {
        let who = self.on.on.as_deref().unwrap_or_default();
        let local = HostClient::connect_dir(&paths::base(), "cli").await?;
        let listed = local.call("computer_list", json!({})).await?;
        let lower = who.to_lowercase();
        let id = listed["computers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| {
                c["id"].as_str().is_some_and(|id| id.starts_with(who))
                    || c["name"]
                        .as_str()
                        .is_some_and(|n| n.to_lowercase() == lower)
            })
            .and_then(|c| c["id"].as_str())
            .with_context(|| t!("cmd_machine_unknown", computer = who))?
            .to_string();
        Ok(format!("computer:{id}"))
    }

    /// A new connection to the place the clone runs on.
    async fn again(&self) -> Result<HostClient> {
        let dir = paths::base();
        match self.on.on.as_deref() {
            Some(computer) => atlas_host::client::computer(&dir, "cli", computer).await,
            None => HostClient::connect_dir(&dir, "cli").await,
        }
    }

    /// Until the job ends: progress for a person, Ctrl-C cancels and removes what was made.
    async fn follow(&self, mut client: HostClient, job: &str, dest: &str) -> Result<()> {
        let tty = !self.json && std::io::stderr().is_terminal();
        let mut said = String::new();
        let mut interrupt = std::pin::pin!(tokio::signal::ctrl_c());
        let mut interrupted = false;
        let mut lost: Option<std::time::Instant> = None;
        loop {
            let status = match client.call("clone_status", json!({"job": job})).await {
                Ok(status) => {
                    lost = None;
                    status
                }
                // A link that drops for a moment: the clone goes on there.
                Err(e) => {
                    let unknown = e
                        .downcast_ref::<Coded>()
                        .is_some_and(|c| c.code == "clone.unknown_job");
                    if unknown
                        || lost.get_or_insert_with(std::time::Instant::now).elapsed() > OUTAGE
                    {
                        return Err(e);
                    }
                    tokio::time::sleep(RETRY).await;
                    if let Ok(again) = self.again().await {
                        client = again;
                    }
                    continue;
                }
            };
            let phase = status["phase"].as_str().unwrap_or_default();
            match status["state"].as_str() {
                Some("running") => {}
                state => {
                    if tty && !said.is_empty() {
                        eprintln!();
                    }
                    return match state {
                        Some("done") => Ok(()),
                        Some("cancelled") => refuse(
                            "clone.cancelled",
                            "cancelled; what the clone made was removed",
                            "",
                            self.json,
                            EXIT_INTERRUPTED,
                        ),
                        _ => refuse(
                            status["error"]["code"].as_str().unwrap_or("clone.failed"),
                            status["error"]["detail"].as_str().unwrap_or_default(),
                            dest,
                            self.json,
                            1,
                        ),
                    };
                }
            }
            if !self.json {
                let words = phase_words(phase);
                let line = match status["percent"].as_u64().filter(|_| tty) {
                    Some(p) => format!("  {words} {p}%"),
                    None => format!("  {words}"),
                };
                if line != said {
                    if tty {
                        // Over the line before it, padded to cover a longer one.
                        eprint!("\r{line:<60}");
                        let _ = std::io::stderr().flush();
                    } else {
                        eprintln!("{line}");
                    }
                    said = line;
                }
            }
            tokio::select! {
                () = tokio::time::sleep(POLL) => {}
                _ = &mut interrupt, if !interrupted => {
                    interrupted = true;
                    client.call("clone_cancel", json!({"job": job})).await?;
                }
            }
        }
    }

    fn show_plan(&self, plan: &Value) {
        if self.json {
            let mut doc = plan.clone();
            doc["ok"] = true.into();
            doc["dry_run"] = true.into();
            println!("{doc}");
            return;
        }
        let out = Out::stdout();
        let text = |k: &str| plan[k].as_str().unwrap_or_default();
        println!(
            "{}",
            out.line(
                Mark::Here,
                &t!("cmd_clone_would", url = text("url"), path = text("dest"))
            )
        );
        if plan["taken"] == true {
            println!(
                "{}",
                out.line(Mark::Needs, &t!("cmd_clone_exists", path = text("dest")))
            );
        }
        for found in plan["existing"].as_array().into_iter().flatten() {
            println!(
                "{}",
                out.line(
                    Mark::Needs,
                    &t!(
                        "cmd_clone_already",
                        path = found.as_str().unwrap_or_default()
                    )
                )
            );
        }
    }
}

async fn local(dir: &Path, exe: &Path) -> Result<HostClient> {
    if let Ok(c) = HostClient::connect_dir(dir, "cli").await {
        return Ok(c);
    }
    atlas_host::client::ensure_in(dir, exe, "cli").await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--on` names a folder of the other computer, which may write its paths the other way.
    #[test]
    fn a_folder_of_another_computer_splits_whatever_system_wrote_it() {
        let split = |s: &str| split(Path::new(s));
        let of = |p: &str, n: &str| Some((Some(p.to_string()), n.to_string()));
        assert_eq!(split(r"C:\code\shop"), of(r"C:\code", "shop"));
        assert_eq!(split(r"C:\shop"), of(r"C:\", "shop"));
        assert_eq!(split("~/code/shop/"), of("~/code", "shop"));
        assert_eq!(split("/shop"), of("/", "shop"));
        assert_eq!(split("shop"), Some((None, "shop".to_string())));
    }
}
