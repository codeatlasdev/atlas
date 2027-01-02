//! `atlas agent`: the agents of this computer and the messages between them, over hostd's `mail_*` commands. The same
//! command for a person and for an agent: hostd tells which from the process that calls. `--json` is one document with
//! `ok`, and on a refusal `code`, `reason`, `message`, `next`. Exit 0 done, 1 refused, 75 a wait ran out.

use std::time::{Duration, Instant};

use anyhow::Result;
use atlas_host::client::HostClient;
use atlas_host::paths;
use atlas_i18n::{t, t_in};
use atlas_look::{Mark, Out};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};

use super::AtlasCommand;

/// Exit code of a wait that ran out.
const WAITED_OUT: i32 = 75;
const POLL: Duration = Duration::from_millis(500);
/// How long `ask --wait` and `wait` wait when no time is said.
const WAIT_SECS: &str = "600";

#[derive(Debug, Args)]
pub struct AgentArgs {
    #[command(subcommand)]
    pub command: Option<AgentCommand>,

    /// Print one JSON document
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum AgentCommand {
    /// The agents running on this computer
    Ls,
    /// What an agent in Atlas is told when its session starts (for the engine plugins)
    #[command(hide = true)]
    Intro,
    /// Start another agent as your helper
    Start {
        /// The engine of the helper (claude, codex, omp or opencode), then what it is to do. With --role, the engine
        /// may be left to the role
        #[arg(required = true, num_args = 1..=2, value_names = ["ENGINE", "TASK"])]
        words: Vec<String>,
        /// A role of this repository: .atlas/agents/<name>.md
        #[arg(long)]
        role: Option<String>,
        /// A name for it
        #[arg(long)]
        name: Option<String>,
        /// The model it uses
        #[arg(long)]
        model: Option<String>,
        /// How hard it thinks
        #[arg(long)]
        effort: Option<String>,
        /// Work in a new worktree of the project
        #[arg(long)]
        worktree: bool,
        /// For a person: the chat the helper is for
        #[arg(long, value_name = "CONVERSATION")]
        chat: Option<String>,
        /// Your id for this helper: the same one is never started twice
        #[arg(long)]
        client_id: Option<String>,
    },
    /// The roles this repository has for helpers
    Roles,
    /// Send a message to an agent
    Send {
        /// The agent's name, from `atlas agent ls`
        who: String,
        /// The message, 8 KB at most
        text: String,
        /// Your id for this message: the same one is never sent twice
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Ask an agent a question
    Ask {
        /// The agent's name, from `atlas agent ls`
        who: String,
        /// The question
        text: String,
        /// Wait for the answer, this many seconds at most
        #[arg(long, num_args = 0..=1, default_missing_value = WAIT_SECS, value_name = "SECONDS", require_equals = true)]
        wait: Option<u64>,
        /// Your id for this message: the same one is never sent twice
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Answer a message
    Reply {
        /// The id of the message
        id: String,
        /// The answer
        text: String,
    },
    /// The messages for you, or all of them for a person
    Inbox,
    /// What an agent said last
    Read {
        /// The agent's name
        who: String,
    },
    /// Wait for answers to messages, or for agents to finish their turns
    Wait {
        /// Message ids or agents' names
        #[arg(required = true, value_name = "TARGET")]
        targets: Vec<String>,
        /// Stop at the first one that is ready, not at the last
        #[arg(long)]
        any: bool,
        /// Seconds to wait at most
        #[arg(long, default_value = WAIT_SECS, value_name = "SECONDS")]
        timeout: u64,
    },
    /// Stop the turn of an agent; an agent stops only the helpers it started
    Stop {
        /// The agent's name, from `atlas agent ls`
        who: String,
    },
    /// Whether this project's crewmates see your agents and what they change
    Crew {
        /// Left out: say how it stands
        state: Option<Switch>,
        /// Only this crew server, as the list of this command names it
        #[arg(long)]
        server: Option<String>,
    },
    /// Stop all messages between agents, or let them run again
    Quiet {
        /// Left out: say how it stands
        state: Option<Switch>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

/// The tool that does what the command `next` does, for an agent that has tools and runs none.
fn next_tool(next: &str) -> Option<&'static str> {
    let mut words = next.strip_prefix("atlas agent ")?.split_whitespace();
    Some(match words.next()? {
        "ls" => "atlas_agents",
        "send" => "atlas_agent_send",
        "ask" => "atlas_agent_ask",
        "reply" => "atlas_agent_reply",
        "inbox" => "atlas_agent_inbox",
        "read" => "atlas_agent_read",
        "start" => "atlas_agent_start",
        "wait" => "atlas_agent_wait",
        _ => return None,
    })
}

/// A refusal or a failure: its code, what a program reads, and the command that solves it.
pub(crate) struct Refused {
    code: &'static str,
    reason: String,
    message: String,
    next: String,
    args: Box<Value>,
    pub(crate) exit: i32,
}

impl Refused {
    pub(crate) fn new(code: &'static str, message: &str, next: &str) -> Self {
        Self {
            code,
            reason: String::new(),
            message: message.into(),
            next: next.into(),
            args: Box::default(),
            exit: 1,
        }
    }

    fn from_call(e: &anyhow::Error) -> Self {
        let Some(c) = e.downcast_ref::<atlas_core::progress::Coded>() else {
            return Self::new("mail.failed", &e.to_string(), "atlas hostd --reconcile");
        };
        if c.code.starts_with("channel.") {
            let mut refused = Self::new("channel.refused", &c.message, "atlas channel ls");
            refused.reason = c.code.to_string();
            return refused;
        }
        if c.code.starts_with("chat.") {
            let next = c
                .args
                .get("next")
                .and_then(Value::as_str)
                .unwrap_or("atlas agent ls");
            let mut refused = Self::new("chat.refused", &c.message, next);
            refused.reason = c.code.to_string();
            return refused;
        }
        if c.code != "mail.refused" {
            return Self::new("mail.failed", &c.message, "atlas hostd --reconcile");
        }
        let get = |k: &str| c.args.get(k).and_then(Value::as_str).unwrap_or_default();
        Self {
            code: "mail.refused",
            reason: get("reason").into(),
            message: c.message.clone(),
            next: get("next").into(),
            args: Box::new(Value::Object(c.args.clone())),
            exit: 1,
        }
    }

    fn sentence(&self) -> String {
        let arg = |k: &str| self.args[k].as_str().unwrap_or_default().to_string();
        match (self.code, self.reason.as_str()) {
            ("mail.hostd_down", _) => t!("cmd_agent_err_hostd_down"),
            ("mail.sandbox", _) => t!("cmd_agent_err_sandbox"),
            ("mail.hostd_old", _) => t!("cmd_agent_err_hostd_old"),
            ("mail.wait_ran_out", _) => t!("cmd_agent_err_wait_ran_out"),
            (_, "unknown_sender") => t!("cmd_agent_err_unknown_sender"),
            (_, "unknown_name") => t!("cmd_agent_err_unknown_name", agent = arg("agent")),
            (_, "unknown_computer") => {
                t!("cmd_agent_err_unknown_computer", computer = arg("computer"))
            }
            (_, "ended") => t!("cmd_agent_err_ended", agent = arg("agent")),
            (_, "own") => t!("cmd_agent_err_own"),
            (_, "empty") => t!("cmd_agent_err_empty"),
            (_, "too_long") => t!("cmd_agent_err_too_long"),
            (_, "quiet") => t!("cmd_agent_err_quiet"),
            (_, "more_power") => t!("cmd_agent_err_more_power", agent = arg("agent")),
            (_, "no_message") => t!("cmd_agent_err_no_message"),
            (_, "person_only") => t!("cmd_agent_err_person_only"),
            (_, "members") => t!("cmd_agent_err_members"),
            (_, "renamed") => t!("cmd_agent_err_renamed", agent = arg("agent")),
            (_, "not_your_helper") => t!("cmd_agent_err_not_your_helper", agent = arg("agent")),
            (_, "crew_closed") => t!("cmd_agent_err_crew_closed"),
            (_, "elsewhere") => t!("cmd_agent_err_elsewhere"),
            (_, "channel.not_found") => t!("cmd_channel_err_not_found"),
            (_, "channel.bad_name") => t!("cmd_channel_err_bad_name"),
            (_, "channel.bad_member") => t!("cmd_channel_err_bad_member"),
            (_, "channel.empty_message") => t!("cmd_channel_err_empty"),
            (_, "channel.limit") => t!("cmd_channel_err_limit"),
            (_, "channel.forbidden") => t!("cmd_channel_err_forbidden"),
            _ => self.message.clone(),
        }
    }

    pub(crate) fn print(&self, json: bool) {
        if json {
            let mut v =
                json!({"ok": false, "code": self.code, "message": self.message, "next": self.next});
            if let Some(tool) = next_tool(&self.next) {
                v["next_tool"] = tool.into();
            }
            if !self.reason.is_empty() {
                v["reason"] = self.reason.clone().into();
            }
            for key in ["id", "targets", "ready"] {
                if let Some(value) = self.args.get(key) {
                    v[key] = value.clone();
                }
            }
            println!("{v}");
        } else {
            let out = Out::stderr();
            eprintln!("{}", out.line(Mark::Failed, &self.sentence()));
            eprintln!("{}", out.next(&self.next, ""));
        }
    }
}

pub(crate) struct Host(HostClient);

impl Host {
    pub(crate) async fn connect() -> Result<Self, Refused> {
        let client = HostClient::connect_dir(&paths::base(), "cli")
            .await
            .map_err(|e| {
                // Codex runs a shell command in a sandbox that may not open hostd's socket: hostd is not down.
                if std::env::var_os("CODEX_SANDBOX").is_some()
                    || std::env::var_os("CODEX_SANDBOX_NETWORK_DISABLED").is_some()
                {
                    Refused::new(
                        "mail.sandbox",
                        "this sandbox does not let you reach Atlas; use the atlas_agent_* tools",
                        "atlas setup codex --apply",
                    )
                } else {
                    Refused::new("mail.hostd_down", &e.to_string(), "atlas hostd")
                }
            })?;
        let info = client
            .call("info", json!({}))
            .await
            .map_err(|e| Refused::from_call(&e))?;
        let has = info["caps"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c == "agent_mail"));
        if !has {
            return Err(Refused::new(
                "mail.hostd_old",
                "this hostd has no messages between agents",
                "atlas hostd --reconcile",
            ));
        }
        Ok(Self(client))
    }

    pub(crate) async fn call(&self, cmd: &str, args: Value) -> Result<Value, Refused> {
        self.0
            .call(cmd, args)
            .await
            .map_err(|e| Refused::from_call(&e))
    }

    /// Poll the message `id` until it has an answer or `secs` passed. The answer is taken: no hook hands it over again.
    async fn answer(&self, id: &str, secs: u64) -> Result<Value, Refused> {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            let v = self
                .call("mail_state", json!({"id": id, "take": true}))
                .await?;
            if !v["reply"].is_null() {
                return Ok(v);
            }
            let state = v["message"]["state"].as_str().unwrap_or_default();
            if matches!(state, "refused" | "expired") {
                return Err(Refused::new(
                    "mail.no_answer",
                    "the question will not be answered",
                    "atlas agent ls",
                ));
            }
            if Instant::now() >= until {
                let mut ran_out = Refused::new(
                    "mail.wait_ran_out",
                    "no answer yet: the question stays",
                    &format!("atlas agent wait {id}"),
                );
                ran_out.args = Box::new(json!({ "id": id }));
                ran_out.exit = WAITED_OUT;
                return Err(ran_out);
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// Poll the directory until the agent `who` is not working.
    async fn turn_end(&self, who: &str, secs: u64) -> Result<String, Refused> {
        let until = Instant::now() + Duration::from_secs(secs);
        let mut seen = false;
        loop {
            let v = self.call("agents", json!({})).await?;
            let state = v["agents"]
                .as_array()
                .and_then(|a| a.iter().find(|a| a["name"] == who))
                .and_then(|a| a["state"].as_str());
            match state {
                Some("working" | "unknown") => seen = true,
                Some(state) => return Ok(state.to_string()),
                None if seen => return Ok("ended".into()),
                None => {
                    // Says why there is none by that name.
                    self.call("mail_read", json!({ "who": who })).await?;
                }
            }
            if Instant::now() >= until {
                let mut ran_out = Refused::new(
                    "mail.wait_ran_out",
                    "that agent is still working",
                    &format!("atlas agent wait {who}"),
                );
                ran_out.exit = WAITED_OUT;
                return Err(ran_out);
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

fn state_word(state: &str) -> String {
    match state {
        "idle" => t!("cmd_agent_state_idle"),
        "working" => t!("cmd_agent_state_working"),
        "waiting" => t!("cmd_agent_state_needs_you"),
        "ended" => t!("cmd_agent_state_ended"),
        "paused" => t!("cmd_agent_state_paused"),
        _ => t!("cmd_agent_state_unknown"),
    }
}

fn message_state(m: &Value) -> String {
    let word = match m["state"].as_str().unwrap_or_default() {
        "waiting" => t!("cmd_agent_msg_waiting"),
        "delivered" => t!("cmd_agent_msg_delivered"),
        "read" => t!("cmd_agent_msg_read"),
        "answered" => t!("cmd_agent_msg_answered"),
        "refused" => t!("cmd_agent_msg_refused"),
        "expired" => t!("cmd_agent_msg_expired"),
        other => other.to_string(),
    };
    match m["why"]
        .as_str()
        .and_then(|code| why_words(atlas_i18n::lang(), code))
    {
        // Not known is the state itself: "waiting" would say more than is known.
        Some(why) if m["why"] == "unknown" => why,
        Some(why) => format!("{word} ({why})"),
        None => word,
    }
}

/// What holds or stopped a message, in the language of `tag`; `None`: a code of a newer hostd.
fn why_words(tag: &str, code: &str) -> Option<String> {
    Some(match code {
        "permission" => t_in!(tag, "cmd_agent_why_permission"),
        "more_power" => t_in!(tag, "cmd_agent_why_more_power"),
        "members" => t_in!(tag, "cmd_agent_why_members"),
        "draft" => t_in!(tag, "cmd_agent_why_draft"),
        "busy" => t_in!(tag, "cmd_agent_why_busy"),
        "ended" => t_in!(tag, "cmd_agent_why_ended"),
        "slowed" => t_in!(tag, "cmd_agent_why_slowed"),
        "quiet" => t_in!(tag, "cmd_agent_why_quiet"),
        "away" => t_in!(tag, "cmd_agent_why_away"),
        "paused" => t_in!(tag, "cmd_agent_why_paused"),
        "silent" => t_in!(tag, "cmd_agent_why_silent"),
        "taken" => t_in!(tag, "cmd_agent_why_taken"),
        "failed" => t_in!(tag, "cmd_agent_why_failed"),
        "cancelled" => t_in!(tag, "cmd_agent_why_cancelled"),
        "engine" => t_in!(tag, "cmd_agent_why_engine"),
        "unknown" => t_in!(tag, "cmd_agent_why_unknown"),
        _ => return None,
    })
}

pub(crate) fn text_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn print_agents(out: Out, v: &Value) {
    let agents = v["agents"].as_array().map_or(&[][..], Vec::as_slice);
    if v["quiet"] == true {
        println!("{}", out.line(Mark::Needs, &t!("cmd_agent_quiet_on")));
        println!("{}", out.next("atlas agent quiet off", ""));
    }
    if agents.is_empty() {
        println!("{}", out.line(Mark::Off, &t!("cmd_agent_none")));
        return;
    }
    let rows: Vec<Vec<String>> = agents
        .iter()
        .map(|a| {
            let mark = match text_of(a, "state") {
                "working" => Mark::Live,
                "waiting" => Mark::Needs,
                _ => Mark::Off,
            };
            let name = text_of(a, "name");
            let name = if a["you"] == true {
                format!("{} {}", out.strong(name), out.dim(&t!("cmd_agent_you")))
            } else {
                out.strong(name)
            };
            let now = match text_of(a, "needs") {
                "approval" => t!("cmd_agent_needs_approval"),
                "question" => t!("cmd_agent_needs_question"),
                _ => text_of(a, "now").to_string(),
            };
            vec![
                format!("{} {name}", out.mark(mark)),
                state_word(text_of(a, "state")),
                out.dim(&now),
            ]
        })
        .collect();
    for line in out.columns(2, &rows) {
        println!("{line}");
    }
}

fn print_messages(out: Out, v: &Value) {
    // An agent is given each with the sentence that says whose words they are.
    if let Some(say) = v["say"].as_array().filter(|s| !s.is_empty()) {
        for text in say.iter().filter_map(Value::as_str) {
            println!("{text}\n");
        }
        return;
    }
    let messages = v["messages"].as_array().map_or(&[][..], Vec::as_slice);
    if messages.is_empty() {
        println!("{}", out.line(Mark::Off, &t!("cmd_agent_inbox_empty")));
        return;
    }
    for m in messages {
        let head = t!(
            "cmd_agent_from_to",
            from = text_of(m, "from"),
            to = text_of(m, "to")
        );
        println!(
            "  {} {}  {}",
            out.strong(&head),
            out.dim(text_of(m, "id")),
            out.dim(&message_state(m))
        );
        for line in text_of(m, "text").lines() {
            println!("    {line}");
        }
    }
}

fn print_answer(out: Out, v: &Value) {
    if let Some(say) = v["say"].as_array().filter(|s| !s.is_empty()) {
        for text in say.iter().filter_map(Value::as_str) {
            println!("{text}");
        }
        return;
    }
    let reply = &v["reply"];
    println!(
        "{}",
        out.line(
            Mark::Done,
            &t!("cmd_agent_answer", agent = text_of(reply, "from"))
        )
    );
    for line in text_of(reply, "text").lines() {
        println!("    {line}");
    }
}

pub(crate) fn done(out: Out, json: bool, mut v: Value, say: impl FnOnce(Out, &Value)) {
    if json {
        v["ok"] = true.into();
        println!("{v}");
    } else {
        say(out, &v);
    }
}

fn print_sent(out: Out, v: &Value) {
    let line = t!("cmd_agent_sent", agent = text_of(v, "to"));
    println!("{}", out.line(Mark::Done, &line));
    println!("    {}", out.dim(&message_state(&v["mail"])));
}

async fn run(command: AgentCommand, json_out: bool) -> Result<(), Refused> {
    let out = Out::stdout();
    // Files of the repository: no hostd is asked.
    if matches!(command, AgentCommand::Roles) {
        return roles(out, json_out);
    }
    if matches!(command, AgentCommand::Intro) {
        let text = intro().await.unwrap_or_default();
        done(out, json_out, json!({ "text": text }), |_, v| {
            println!("{}", text_of(v, "text"));
        });
        return Ok(());
    }
    let host = Host::connect().await?;
    match command {
        AgentCommand::Roles | AgentCommand::Intro => unreachable!("answered above"),
        AgentCommand::Ls => {
            let v = host.call("agents", json!({})).await?;
            done(out, json_out, v, print_agents);
        }
        AgentCommand::Start {
            mut words,
            role,
            name,
            model,
            effort,
            worktree,
            chat,
            client_id,
        } => {
            let client_id = match client_id {
                Some(id) => id,
                None => atlas_core::sys::random_hex(8)
                    .map_err(|e| Refused::new("mail.failed", &e.to_string(), "atlas agent ls"))?,
            };
            let task = words.pop().unwrap_or_default();
            let engine = words.pop().unwrap_or_default();
            if engine.is_empty() && role.is_none() {
                return Err(Refused::new(
                    "mail.usage",
                    "say the engine of the helper and its task",
                    "atlas agent start <engine> <task>",
                ));
            }
            let ask = json!({"agent": engine, "role": role, "task": task, "name": name, "model": model,
                "effort": effort, "worktree": worktree, "client_id": client_id, "conversation": chat});
            start(&host, out, json_out, ask).await?;
        }
        AgentCommand::Send {
            who,
            text,
            client_id,
        } => {
            let message = json!({"to": who, "text": text, "client_id": client_id});
            let v = host.call("mail_put", json!({"message": message})).await?;
            done(out, json_out, v, print_sent);
        }
        AgentCommand::Ask {
            who,
            text,
            wait,
            client_id,
        } => {
            let message = json!({"to": who, "text": text, "ask": true, "client_id": client_id});
            let sent = host.call("mail_put", json!({"message": message})).await?;
            let Some(secs) = wait else {
                done(out, json_out, sent, print_sent);
                return Ok(());
            };
            let mut v = host.answer(text_of(&sent, "id"), secs).await?;
            v["id"] = sent["id"].clone();
            done(out, json_out, v, print_answer);
        }
        AgentCommand::Reply { id, text } => {
            let message = json!({"reply_to": id, "text": text});
            let v = host.call("mail_put", json!({"message": message})).await?;
            done(out, json_out, v, print_sent);
        }
        AgentCommand::Inbox => {
            let v = host.call("mail_list", json!({"take": true})).await?;
            done(out, json_out, v, print_messages);
        }
        AgentCommand::Read { who } => {
            let v = host.call("mail_read", json!({ "who": who })).await?;
            done(out, json_out, v, |out, v| match v["text"].as_str() {
                Some(text) => println!("{text}"),
                None => println!(
                    "{}",
                    out.line(
                        Mark::Off,
                        &t!("cmd_agent_said_nothing", agent = text_of(v, "name"))
                    )
                ),
            });
        }
        AgentCommand::Wait {
            targets,
            any,
            timeout,
        } => wait_for(&host, out, json_out, targets, any, timeout).await?,
        AgentCommand::Stop { who } => stop(&host, out, json_out, who).await?,
        AgentCommand::Crew { state, server } => {
            crew(&host, out, json_out, state, server).await?;
        }
        AgentCommand::Quiet { state } => {
            let on = state.map(|s| matches!(s, Switch::On));
            let v = host.call("mail_quiet", json!({ "on": on })).await?;
            done(out, json_out, v, |out, v| {
                if v["quiet"] == true {
                    println!("{}", out.line(Mark::Needs, &t!("cmd_agent_quiet_on")));
                    println!("{}", out.next("atlas agent quiet off", ""));
                } else {
                    println!("{}", out.line(Mark::Done, &t!("cmd_agent_quiet_off")));
                }
            });
        }
    }
    Ok(())
}

fn roles(out: Out, json_out: bool) -> Result<(), Refused> {
    let cwd = std::env::current_dir()
        .map_err(|e| Refused::new("mail.failed", &e.to_string(), "atlas agent ls"))?;
    let listed: Vec<Value> = atlas_host::chat::roles::list(&cwd)
        .into_iter()
        .map(|role| match role {
            Ok(role) => json!(role),
            Err((name, why)) => json!({"name": name, "error": why}),
        })
        .collect();
    done(out, json_out, json!({ "roles": listed }), |out, v| {
        let roles = v["roles"].as_array().map_or(&[][..], Vec::as_slice);
        if roles.is_empty() {
            println!("{}", out.line(Mark::Off, &t!("cmd_agent_roles_none")));
            return;
        }
        let rows: Vec<Vec<String>> = roles
            .iter()
            .map(|r| {
                let what = r["error"].as_str().or(r["description"].as_str());
                vec![
                    out.strong(text_of(r, "name")),
                    text_of(r, "engine").to_string(),
                    out.dim(what.unwrap_or_default()),
                ]
            })
            .collect();
        for line in out.columns(2, &rows) {
            println!("{line}");
        }
    });
    Ok(())
}

async fn start(host: &Host, out: Out, json_out: bool, ask: Value) -> Result<(), Refused> {
    let v = host.call("chat_delegate", ask).await?;
    done(out, json_out, v, |out, v| {
        let line = t!("cmd_agent_started", agent = text_of(v, "name"));
        println!("{}", out.line(Mark::Done, &line));
        if let Some(files) = v["uncommitted"].as_array() {
            let files: Vec<&str> = files.iter().filter_map(Value::as_str).collect();
            let line = t!("cmd_agent_left_out", files = files.join(", "));
            println!("{}", out.line(Mark::Needs, &line));
        }
        println!(
            "{}",
            out.next(&format!("atlas agent wait \"{}\"", text_of(v, "name")), "")
        );
    });
    Ok(())
}

/// A message id is 8 hex digits; anything else is a name.
fn is_id(target: &str) -> bool {
    target.len() == 8 && target.bytes().all(|b| b.is_ascii_hexdigit())
}

/// How one target of a wait stands: `done` when there is nothing left to wait for. `seen`: it was at work.
async fn stands(host: &Host, target: &str, seen: &mut bool) -> Result<Value, Refused> {
    if is_id(target) {
        let v = host
            .call("mail_state", json!({"id": target, "take": true}))
            .await?;
        let state = v["message"]["state"].as_str().unwrap_or_default();
        let reply = &v["reply"];
        let done = !reply.is_null() || matches!(state, "refused" | "expired");
        let mut out = json!({"target": target, "state": state, "done": done});
        if !reply.is_null() {
            out["from"] = reply["from"].clone();
            out["text"] = reply["text"].clone();
            out["say"] = v["say"].clone();
        }
        return Ok(out);
    }
    let v = host.call("agents", json!({})).await?;
    let state = v["agents"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"] == target))
        .and_then(|a| a["state"].as_str());
    let (state, done) = match state {
        Some(state @ ("working" | "unknown")) => {
            *seen = true;
            (state.to_string(), false)
        }
        Some(state) => (state.to_string(), true),
        None if *seen => ("ended".into(), true),
        None => {
            // Says why there is none by that name.
            host.call("mail_read", json!({ "who": target })).await?;
            ("unknown".into(), false)
        }
    };
    Ok(json!({"target": target, "state": state, "done": done}))
}

async fn wait_many(
    host: &Host,
    out: Out,
    json_out: bool,
    targets: Vec<String>,
    any: bool,
    timeout: u64,
) -> Result<(), Refused> {
    let until = Instant::now() + Duration::from_secs(timeout);
    let mut seen = vec![false; targets.len()];
    let mut now: Vec<Value> = vec![Value::Null; targets.len()];
    loop {
        for (i, target) in targets.iter().enumerate() {
            if now[i]["done"] != true {
                now[i] = stands(host, target, &mut seen[i]).await?;
            }
        }
        let ready: Vec<&str> = now
            .iter()
            .filter(|t| t["done"] == true)
            .map(|t| text_of(t, "target"))
            .collect();
        let enough = match any {
            true => !ready.is_empty(),
            false => ready.len() == targets.len(),
        };
        if enough {
            let v = json!({"targets": now, "ready": ready});
            done(out, json_out, v, print_targets);
            return Ok(());
        }
        if Instant::now() >= until {
            let v = json!({"targets": now, "ready": ready});
            if !json_out {
                print_targets(out, &v);
            }
            let mut ran_out = Refused::new(
                "mail.wait_ran_out",
                "not all of them are ready yet",
                &format!(
                    "atlas agent wait {}{}",
                    if any { "--any " } else { "" },
                    targets
                        .iter()
                        .map(|t| format!("\"{t}\""))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            );
            ran_out.args = Box::new(v);
            ran_out.exit = WAITED_OUT;
            return Err(ran_out);
        }
        tokio::time::sleep(POLL).await;
    }
}

fn print_targets(out: Out, v: &Value) {
    for t in v["targets"].as_array().into_iter().flatten() {
        let mark = match t["done"] == true {
            true => Mark::Done,
            false => Mark::Live,
        };
        let state = match is_id(text_of(t, "target")) {
            true => message_state(t),
            false => state_word(text_of(t, "state")),
        };
        println!(
            "{}",
            out.line(
                mark,
                &format!("{}  {state}", out.strong(text_of(t, "target")))
            )
        );
        for line in text_of(t, "text").lines() {
            println!("    {line}");
        }
    }
}

/// One target alone answers as it always did; several, or `--any`, answer how each stands.
async fn wait_for(
    host: &Host,
    out: Out,
    json_out: bool,
    mut targets: Vec<String>,
    any: bool,
    timeout: u64,
) -> Result<(), Refused> {
    if targets.len() == 1 && !any {
        let target = targets.pop().unwrap_or_default();
        wait(host, out, json_out, target, timeout).await
    } else {
        wait_many(host, out, json_out, targets, any, timeout).await
    }
}

async fn stop(host: &Host, out: Out, json_out: bool, who: String) -> Result<(), Refused> {
    let v = host.call("mail_stop", json!({ "who": who })).await?;
    done(out, json_out, v, |out, v| {
        let name = text_of(v, "name");
        let line = match v["stopped"] == true {
            true => t!("cmd_agent_stopped", agent = name),
            false => t!("cmd_agent_nothing_to_stop", agent = name),
        };
        println!("{}", out.line(Mark::Done, &line));
    });
    Ok(())
}

async fn wait(
    host: &Host,
    out: Out,
    json_out: bool,
    target: String,
    timeout: u64,
) -> Result<(), Refused> {
    if !is_id(&target) {
        let state = host.turn_end(&target, timeout).await?;
        let v = json!({"name": target, "state": state});
        done(out, json_out, v, |out, v| {
            let line = format!(
                "{}  {}",
                out.strong(text_of(v, "name")),
                state_word(text_of(v, "state"))
            );
            println!("{}", out.line(Mark::Done, &line));
        });
    } else {
        let v = host.answer(&target, timeout).await?;
        done(out, json_out, v, print_answer);
    }
    Ok(())
}

async fn crew(
    host: &Host,
    out: Out,
    json_out: bool,
    state: Option<Switch>,
    server: Option<String>,
) -> Result<(), Refused> {
    let on = state.map(|s| matches!(s, Switch::On));
    let cwd = std::env::current_dir()
        .map_err(|e| Refused::new("mail.failed", &e.to_string(), "atlas agent ls"))?;
    let v = host
        .call(
            "mail_crew_sees",
            json!({ "cwd": cwd, "on": on, "server": server }),
        )
        .await?;
    done(out, json_out, v, |out, v| {
        let Some(project) = v["project"].as_str() else {
            println!("{}", out.line(Mark::Off, &t!("cmd_agent_crew_no_project")));
            return;
        };
        let line = if v["on"] == true {
            out.line(Mark::Done, &t!("cmd_agent_crew_on", project = project))
        } else {
            out.line(Mark::Off, &t!("cmd_agent_crew_off", project = project))
        };
        println!("{line}");
        for s in v["servers"].as_array().into_iter().flatten() {
            println!("{}", server_line(&out, s));
        }
    });
    Ok(())
}

/// The most agents the introduction names: it costs context.
const INTRO_MAX: usize = 12;

/// The agents of this computer as hostd lists them now; none when hostd does not answer in time.
pub(crate) async fn listed() -> Vec<Value> {
    let ask = async {
        let v = Host::connect()
            .await
            .ok()?
            .call("agents", json!({}))
            .await
            .ok()?;
        v["agents"].as_array().cloned()
    };
    tokio::time::timeout(Duration::from_millis(900), ask)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// What an agent in an Atlas terminal or chat is told once: who it is, who it reaches, and with what. `None` outside
/// Atlas. Agent text, never translated.
pub(crate) async fn intro() -> Option<String> {
    if !inside_atlas() {
        return None;
    }
    Some(intro_of(&listed().await))
}

/// This process was started in an Atlas terminal or chat.
pub(crate) fn inside_atlas() -> bool {
    std::env::var_os("ATLAS_PANE_KEY").is_some() || std::env::var_os("ATLAS_CHAT_ID").is_some()
}

fn intro_of(agents: &[Value]) -> String {
    let me = agents.iter().find(|a| a["you"] == true);
    let mut said = match me {
        Some(me) => format!("You are the agent \"{}\" in Atlas.", text_of(me, "name")),
        None => "You are an agent in Atlas.".to_string(),
    };
    let others: Vec<String> = agents
        .iter()
        .filter(|a| a["you"] != true)
        .map(|a| {
            format!(
                "{} ({}, {})",
                text_of(a, "name"),
                text_of(a, "engine"),
                text_of(a, "state")
            )
        })
        .collect();
    if !others.is_empty() {
        let more = others.len().saturating_sub(INTRO_MAX);
        said.push_str(" Agents you can reach now: ");
        said.push_str(&others[..others.len() - more].join(", "));
        if more > 0 {
            said.push_str(&format!(" and {more} more"));
        }
        said.push('.');
    }
    said.push_str(
        " To talk to other sessions use Atlas: the tools atlas_agents (list), atlas_agent_send, atlas_agent_ask, \
atlas_agent_reply, atlas_agent_inbox, atlas_agent_wait and atlas_agent_start (without them: `atlas agent --help`). \
Your engine's own agent messaging is only for your own subagents.",
    );
    said
}

impl AtlasCommand for AgentArgs {
    async fn run(self) -> Result<()> {
        let json = self.json;
        if let Err(refused) = run(self.command.unwrap_or(AgentCommand::Ls), json).await {
            refused.print(json);
            std::process::exit(refused.exit);
        }
        Ok(())
    }
}

/// How one crew server stands: told, or why not.
fn server_line(out: &Out, s: &Value) -> String {
    let name = text_of(s, "name");
    let (mark, line) = match s["why"].as_str() {
        None => (Mark::Done, t!("cmd_agent_server_on", server = name)),
        Some("off") => (Mark::Off, t!("cmd_agent_server_off", server = name)),
        Some("members") => (Mark::Off, t!("cmd_agent_server_members", server = name)),
        Some("older") => (Mark::Off, t!("cmd_agent_server_older", server = name)),
        Some("no_crewmate") => (Mark::Off, t!("cmd_agent_server_no_crewmate", server = name)),
        Some("no_link") => (Mark::Off, t!("cmd_agent_server_no_link", server = name)),
        Some(_) => (Mark::Off, t!("cmd_agent_server_unreachable", server = name)),
    };
    out.line(mark, &line)
}

#[cfg(test)]
mod tests {
    use super::why_words;

    // The list is hostd's own (`mail::wire::WHYS`), in the file its test writes.
    #[test]
    fn every_reason_hostd_sends_has_its_words_in_both_languages() {
        let sent: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../apps/desktop/src/lib/__fixtures__/agent-mail.json"
        ))
        .unwrap();
        let whys = sent["whys"].as_array().expect("the codes");
        assert!(!whys.is_empty());
        for code in whys.iter().filter_map(serde_json::Value::as_str) {
            let en = why_words("en", code);
            let pt = why_words("pt-BR", code);
            assert!(
                en.is_some() && pt.is_some() && en != pt,
                "{code}: {en:?} {pt:?}"
            );
        }
    }
}
