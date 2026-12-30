//! `atlas machine ls|add|share|rename|remove`: the computers of one person (`atlas_host::computers`), and `--on
//! <computer>`, the one argument that runs a command on another of them.

use std::io::{IsTerminal as _, Write as _};
use std::time::Duration;

use anyhow::Result;
use atlas_core::progress::Coded;
use atlas_host::HostClient;
use atlas_host::computers as core;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use clap::{Args, Subcommand};
use serde_json::{Value, json};

/// The exit status of a wait that ran out.
const EXIT_WAIT: i32 = 75;

#[derive(Debug, Subcommand)]
pub enum ComputerCommands {
    /// Your computers: the ones this one reaches and the ones that can use it
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Add a computer of yours: paste the code it shows, or give user@host
    Add {
        /// The code `atlas machine share` shows on the other computer, or user@host
        target: String,
        #[arg(long)]
        json: bool,
    },
    /// Show a code that gives another computer of yours full access to this one, and say yes to it (a person's act)
    Share {
        #[arg(long)]
        json: bool,
    },
    /// Name a computer
    Rename {
        /// Its name or id
        computer: String,
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Forget a computer and take away its access to this one
    Remove {
        /// Its name or id
        computer: String,
        #[arg(long)]
        json: bool,
    },
}

/// `--on <computer>`, shared by every command that can run on another computer of this person.
#[derive(Debug, Clone, Default, Args)]
pub struct OnArg {
    /// Run it on another computer of yours (`atlas machine ls`)
    #[arg(long = "on", value_name = "COMPUTER", global = true)]
    pub on: Option<String>,
}

impl OnArg {
    /// The hostd of the computer named, through this computer's; `None` without `--on`. A computer that is unknown or
    /// does not answer ends the command here: it never runs on this computer instead.
    pub async fn client(&self, json_output: bool) -> Option<HostClient> {
        let computer = self.on.as_deref()?;
        let dir = atlas_host::paths::base();
        let connected = async {
            local().await?;
            atlas_host::client::computer(&dir, "cli", computer).await
        };
        match connected.await {
            Ok(c) => Some(c),
            Err(e) => refuse(&e, json_output),
        }
    }
}

/// The local hostd, started when it is not running.
async fn local() -> Result<HostClient> {
    let dir = atlas_host::paths::base();
    if let Ok(c) = HostClient::connect_dir(&dir, "cli").await {
        return Ok(c);
    }
    atlas_host::client::ensure_in(&dir, &std::env::current_exe()?, "cli").await
}

/// What a refusal says to a person and what to type next.
fn words(code: &str, args: &serde_json::Map<String, Value>) -> (String, Option<&'static str>) {
    let arg = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default();
    let (name, why) = (arg("name"), arg("why"));
    match code {
        core::UNKNOWN => (
            t!("cmd_machine_unknown", computer = arg("computer")),
            Some("atlas machine ls"),
        ),
        core::AMBIGUOUS => (
            t!("cmd_machine_ambiguous", computer = arg("computer")),
            Some("atlas machine ls --json"),
        ),
        core::UNREACHABLE => (
            t!("cmd_machine_unreachable", name = name, why = why),
            Some("atlas machine ls"),
        ),
        core::REMOVED => (
            t!("cmd_machine_removed", name = name),
            Some("atlas machine add <code>"),
        ),
        core::NEEDS_PERSON => (t!("cmd_machine_needs_person"), None),
        // The kinds of `short_code::Found` that are not a computer's: all short codes look the same.
        core::BAD_LINK if matches!(why, "pair" | "invite") => {
            (t!("cmd_machine_crew_code"), Some("atlas machine share"))
        }
        core::BAD_LINK => (t!("cmd_machine_bad_link"), Some("atlas machine share")),
        core::BAD_CODE if why == "tries" => (
            t!("cmd_machine_too_many_tries"),
            Some("atlas machine share"),
        ),
        core::BAD_CODE => (t!("cmd_machine_bad_code"), Some("atlas machine share")),
        core::CODE_UNKNOWN => (t!("cmd_machine_code_unknown"), Some("atlas machine share")),
        core::OFFLINE => (t!("cmd_machine_offline"), None),
        core::NOT_CONFIRMED => (t!("cmd_machine_not_confirmed"), Some("atlas machine share")),
        core::OUTDATED => (
            t!("cmd_machine_outdated", name = name),
            Some("atlas update"),
        ),
        core::SSH => (t!("cmd_machine_ssh_failed", why = why), None),
        _ => (why.to_string(), None),
    }
}

/// Say why nothing happened, and end with status 1.
fn refuse(e: &anyhow::Error, json_output: bool) -> ! {
    let coded = e.downcast_ref::<Coded>();
    let (sentence, next) =
        coded.map_or_else(|| (format!("{e:#}"), None), |c| words(c.code, &c.args));
    if json_output {
        println!(
            "{}",
            json!({"ok": false, "code": coded.map_or("error", |c| c.code),
                   "message": coded.map_or_else(|| format!("{e:#}"), |c| c.message.clone()),
                   "next": next})
        );
    } else {
        let out = Out::stderr();
        eprintln!("{}", out.line(Mark::Failed, &sentence));
        if let Some(next) = next {
            eprintln!("{}", out.next(next, ""));
        }
    }
    std::process::exit(1);
}

impl ComputerCommands {
    pub async fn run(self) -> Result<()> {
        let json_output = match &self {
            Self::Ls { json }
            | Self::Add { json, .. }
            | Self::Share { json }
            | Self::Rename { json, .. }
            | Self::Remove { json, .. } => *json,
        };
        if let Err(e) = self.act().await {
            refuse(&e, json_output);
        }
        Ok(())
    }

    async fn act(self) -> Result<()> {
        match self {
            Self::Ls { json } => {
                let v = local()
                    .await?
                    .call("computer_list", json!({"probe": true}))
                    .await?;
                if json {
                    let mut v = v;
                    v["ok"] = true.into();
                    println!("{v}");
                } else {
                    print!("{}", render_list(Out::stdout(), &v));
                }
            }
            Self::Add { target, json } => add(&target, json).await?,
            Self::Share { json } => share(json).await?,
            Self::Rename {
                computer,
                name,
                json,
            } => {
                let v = local()
                    .await?
                    .call(
                        "computer_rename",
                        json!({"computer": computer, "name": name}),
                    )
                    .await?;
                done(json, v, &t!("cmd_machine_renamed", name = name.as_str()));
            }
            Self::Remove { computer, json } => {
                let c = local().await?;
                let args = json!({"computer": computer});
                // Access first: it is what cannot wait. A computer known only by its access has no route to forget.
                let mut v = c.call("computer_revoke", args.clone()).await?;
                if let Err(e) = c.call("computer_remove", args).await
                    && v["had_access"] != true
                {
                    return Err(e);
                }
                v["removed"] = true.into();
                done(
                    json,
                    v,
                    &t!("cmd_machine_removed_done", name = computer.as_str()),
                );
            }
        }
        Ok(())
    }
}

fn done(json_output: bool, mut v: Value, sentence: &str) {
    if json_output {
        v["ok"] = true.into();
        println!("{v}");
    } else {
        let out = Out::stdout();
        println!("{}", out.line(Mark::Done, sentence));
    }
}

fn step_words(step: &str) -> String {
    match step {
        "reach" => t!("cmd_machine_step_reach"),
        "install" => t!("cmd_machine_step_install"),
        "start" => t!("cmd_machine_step_start"),
        _ => t!("cmd_machine_step_pair"),
    }
}

async fn add(target: &str, json_output: bool) -> Result<()> {
    let c = local().await?;
    let mut pushes = c.events();
    let call = c.call("computer_add", json!({"target": target}));
    tokio::pin!(call);
    let added = loop {
        tokio::select! {
            r = &mut call => break r?,
            Ok(ev) = pushes.recv() => {
                if ev["ev"] == "computer_progress" && ev["done"] == false {
                    let step = ev["step"].as_str().unwrap_or_default();
                    if !json_output {
                        eprintln!("  {}", step_words(step));
                    }
                    // The other screen shows the same characters beside its question.
                    if step == "pair" {
                        let tail = ev["tail"].as_str().unwrap_or_default();
                        eprintln!("  {}", t!("cmd_machine_check_tail", tail = tail));
                    }
                }
            }
        }
    };
    let name = added["name"].as_str().unwrap_or_default().to_string();
    if json_output {
        println!("{}", json!({"ok": true, "computer": added}));
    } else {
        let out = Out::stdout();
        println!(
            "{}",
            out.line(
                Mark::Done,
                &t!("cmd_machine_added", name = out.strong(&name))
            )
        );
        println!(
            "{}",
            out.next(&format!("atlas term ls --on {}", quoted(&name)), "")
        );
    }
    Ok(())
}

fn quoted(name: &str) -> String {
    if name.contains(char::is_whitespace) {
        format!("\"{name}\"")
    } else {
        name.to_string()
    }
}

/// The first push that ends the wait for who types the code: the question, or the code ending. `None`: the link to
/// hostd went; `Err`: nobody came by `expires_at` (ms).
async fn first_answer(
    pushes: &mut tokio::sync::broadcast::Receiver<atlas_host::client::HostEvent>,
    expires_at: u64,
) -> Result<Option<Value>, tokio::time::error::Elapsed> {
    let left = expires_at.saturating_sub(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
    );
    tokio::time::timeout(Duration::from_millis(left), async {
        loop {
            match pushes.recv().await {
                Ok(ev) if ev["ev"] == "computer_request" || ev["ev"] == "pairing_ended" => {
                    break Some(Value::clone(&ev));
                }
                Ok(ev) if ev["ev"] == "disconnected" => break None,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break None,
                _ => {}
            }
        }
    })
    .await
}

/// Show the code, wait for the computer that types it and ask the person here.
async fn share(json_output: bool) -> Result<()> {
    let env = |k: &str| std::env::var(k).ok();
    if atlas_core::agents::inside_agent(env)
        || !std::io::stdin().is_terminal()
        || !std::io::stderr().is_terminal()
    {
        return Err(Coded::new(core::NEEDS_PERSON, json!({}), "only a person may share").into());
    }
    let c = local().await?;
    let mut pushes = c.events();
    let shared = c.call("computer_share", json!({})).await?;
    let code = shared["code"].as_str().unwrap_or_default();
    let out = Out::stderr();
    eprintln!(
        "{}",
        out.line(Mark::Needs, &t!("cmd_machine_share_warning"))
    );
    eprintln!(
        "{}",
        out.dim(&format!("    {}", t!("cmd_machine_share_paste")))
    );
    let typed = shared["short_code"]
        .as_str()
        .map_or_else(|| format!("'{code}'"), str::to_string);
    eprintln!("{}", out.next(&format!("atlas machine add {typed}"), ""));
    let asked = first_answer(&mut pushes, shared["expires_at"].as_u64().unwrap_or(0)).await;
    let Ok(Some(request)) = asked else {
        let _ = c.call("computer_share_cancel", json!({})).await;
        if json_output {
            println!(
                "{}",
                json!({"ok": false, "code": core::BAD_CODE, "message": "nobody used the code in time",
                       "next": "atlas machine share"})
            );
        } else {
            eprintln!(
                "{}",
                out.line(Mark::Failed, &t!("cmd_machine_share_expired"))
            );
        }
        std::process::exit(EXIT_WAIT);
    };
    if request["ev"] == "pairing_ended" {
        return Err(Coded::new(
            core::BAD_CODE,
            json!({"why": "tries"}),
            "too many wrong tries",
        )
        .into());
    }
    let name = request["name"].as_str().unwrap_or_default().to_string();
    eprint!(
        "  {} ",
        t!(
            "cmd_machine_share_ask",
            name = name.as_str(),
            os = request["os"]
                .as_str()
                .filter(|o| !o.is_empty())
                .unwrap_or("?"),
            tail = request["tail"].as_str().unwrap_or_default()
        )
    );
    std::io::stderr().flush()?;
    let answer = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await??;
    let allow = matches!(
        answer.trim().to_lowercase().as_str(),
        "y" | "yes" | "s" | "sim"
    );
    c.call(
        "computer_confirm",
        json!({"request": request["request"], "allow": allow}),
    )
    .await?;
    if !allow {
        return Err(Coded::new(core::NOT_CONFIRMED, json!({}), "not confirmed").into());
    }
    done(
        json_output,
        json!({"name": name}),
        &t!("cmd_machine_share_done", name = name.as_str()),
    );
    Ok(())
}

fn render_list(out: Out, v: &Value) -> String {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let rows = v["computers"].as_array().map_or(&[][..], Vec::as_slice);
    let mut s = String::new();
    for c in rows {
        let (mark, state) = match (c["here"] == true, c["why"].as_str(), c["link"].as_str()) {
            (true, ..) => (Mark::Here, t!("cmd_machine_here")),
            (_, Some("removed"), _) => (Mark::Needs, t!("cmd_machine_state_removed")),
            (_, _, Some("update_needed")) => (Mark::Needs, t!("cmd_machine_state_update")),
            (_, _, Some("live")) => (Mark::Live, text(&c["route"])),
            _ => (Mark::Off, t!("cmd_machine_state_away")),
        };
        let mut facts = vec![state, text(&c["os"])];
        if c["agents"].as_u64().unwrap_or(0) > 0 {
            facts.push(t!(
                "cmd_machine_agents",
                n = c["agents"].as_u64().unwrap_or(0)
            ));
        }
        facts.retain(|f| !f.is_empty());
        s.push_str(&out.line(
            mark,
            &format!(
                "{}  {}",
                out.strong(&text(&c["name"])),
                out.dim(&facts.join(" · "))
            ),
        ));
        s.push('\n');
    }
    let access = v["access"].as_array().map_or(&[][..], Vec::as_slice);
    if !access.is_empty() {
        s.push('\n');
        s.push_str(&format!("  {}\n", t!("cmd_machine_access")));
        for a in access {
            s.push_str(&out.line(Mark::Needs, &text(&a["name"])));
            s.push('\n');
        }
    }
    if rows.len() <= 1 {
        s.push('\n');
        s.push_str(&out.next("atlas machine add <code>", &t!("cmd_machine_add_hint")));
        s.push('\n');
    }
    s
}
