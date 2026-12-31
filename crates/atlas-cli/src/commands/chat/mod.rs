//! `atlas chat`: everything the project chat of the app does, without the app, over hostd's `chat_*` commands.
//! Non-interactive; `--json` is one object (`follow`: one object per line) and never translated.

mod aside;
mod export;
mod fail;
mod follow;
mod lists;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use atlas_host::{HostClient, paths};
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Map, Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::AtlasCommand;
use fail::Fail;

#[derive(Debug, Args)]
pub struct ChatArgs {
    #[command(subcommand)]
    pub command: ChatCommand,
    #[command(flatten)]
    pub on: crate::commands::computers::OnArg,
    /// Machine-readable output
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum ChatCommand {
    /// The chats of this computer, newest first
    #[command(visible_alias = "ls")]
    List {
        /// Only the chats of this folder
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
    /// The conversations you can go back to, of every engine, wherever they ran: what is open first, then the newest
    Sessions {
        /// Only those with all these words in the title, the first message, the folder or the engine
        words: Vec<String>,
        /// Only what began in this folder or under it (repeat for more)
        #[arg(long)]
        cwd: Vec<PathBuf>,
        /// How many (at most 500)
        #[arg(long, value_name = "N", default_value_t = 30)]
        limit: usize,
    },
    /// What `/` starts in a chat: the engine's commands, skills and MCP prompts, asked of the engine
    Commands {
        /// The chat, or an engine (claude, codex, omp) for what it has outside any project
        of: String,
        /// Only those with all these words in the name or the description
        words: Vec<String>,
    },
    /// Show a chat, start a new one, or hand it to a terminal
    Open(OpenArgs),
    /// Send a message; the same client id is never sent twice
    Send(SendArgs),
    /// Say something to one running helper of a chat, where the engine can (omp)
    Tell {
        /// The chat
        conversation: String,
        /// The helper, by the id of its `child` event
        helper: String,
        /// The message; `-` reads it from the input
        text: String,
        /// Your id for this message; sent again, it is not sent twice (default: a new one, printed)
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Ask beside the turn: the answer is printed, the work goes on and the conversation never sees it
    Aside {
        /// The chat
        conversation: String,
        /// The question; leave out to print the last ones asked
        question: Option<String>,
        /// Go on with this side question, by its id
        #[arg(long, value_name = "ID", requires = "question")]
        after: Option<String>,
    },
    /// Print the events of a turn as they happen, until it ends
    Follow {
        /// The chat
        conversation: String,
        /// The turn to follow (the client id of its message); else the running or the last one
        #[arg(long)]
        turn: Option<String>,
        /// Also print every event after this sequence number
        #[arg(long)]
        since: Option<u64>,
    },
    /// Show or change the messages waiting for the turn to end
    Queue(QueueArgs),
    /// Stop the running turn
    Stop {
        /// The chat
        conversation: String,
        /// Only say what would be stopped
        #[arg(long)]
        dry_run: bool,
    },
    /// Answer a permission request or a question (a person's act: refused to agents)
    Answer(AnswerArgs),
    /// The models of every engine of this computer
    Models {
        /// Ask the engines again
        #[arg(long)]
        refresh: bool,
        /// How long to wait for the engines, in seconds
        #[arg(long, value_name = "SECONDS", default_value_t = 30)]
        wait: u64,
    },
    /// Delete a chat and its record (a person's act: refused to agents)
    Delete {
        /// The chat
        conversation: String,
        /// Only say what would be deleted
        #[arg(long)]
        dry_run: bool,
    },
    /// Change the engine, model, effort or permission mode of a chat
    Switch(SwitchArgs),
    /// Write a chat as Markdown or JSON
    #[command(visible_alias = "read")]
    Export {
        /// The chat
        conversation: String,
        /// Markdown unless --json
        #[arg(long, value_enum)]
        format: Option<Format>,
        /// Write to this file instead of the output
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Add the raw frames of the engine, secrets scrubbed (refused to agents)
        #[arg(long)]
        debug: bool,
    },
    /// List what a folder would run; with --digest, trust exactly that list (a person's act: refused to agents)
    Trust {
        /// The folder
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Only what this engine would run
        #[arg(long)]
        agent: Option<String>,
        /// Trust the list that has this digest, as the listing and the refusal of `send` print it
        #[arg(long)]
        digest: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct OpenArgs {
    /// The chat; leave out to start one with --agent
    #[arg(required_unless_present = "agent", conflicts_with = "agent")]
    pub conversation: Option<String>,
    /// Start a chat of this engine
    #[arg(long)]
    pub agent: Option<String>,
    /// The folder of a new chat (default: this one)
    #[arg(long, requires = "agent")]
    pub cwd: Option<PathBuf>,
    /// Carry on this session of the engine
    #[arg(long, requires = "agent")]
    pub session: Option<String>,
    /// Hand the session to a terminal and print the command it runs (a person's act: refused to agents)
    #[arg(long, requires = "conversation")]
    pub terminal: bool,
    /// With --terminal while a turn runs: let it end first
    #[arg(long, requires = "terminal", conflicts_with = "stop")]
    pub wait: bool,
    /// With --terminal while a turn runs: stop it
    #[arg(long, requires = "terminal")]
    pub stop: bool,
    /// With --terminal: only say what would happen
    #[arg(long, requires = "terminal")]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct SendArgs {
    /// The chat
    pub conversation: String,
    /// The message; `-` reads it from the input
    pub text: String,
    /// Your id for this message; sent again, it is not sent twice (default: a new one, printed)
    #[arg(long)]
    pub client_id: Option<String>,
    /// Attach a picture (png, jpg, gif or webp)
    #[arg(long = "image", value_name = "FILE")]
    pub images: Vec<PathBuf>,
    /// Add to the running turn, where the engine can
    #[arg(long)]
    pub now: bool,
}

#[derive(Debug, Args)]
#[group(skip)]
pub struct QueueArgs {
    /// The chat
    pub conversation: String,
    /// Change the text of a waiting message
    #[arg(long, num_args = 2, value_names = ["ID", "TEXT"], group = "op", allow_hyphen_values = true)]
    pub edit: Option<Vec<String>>,
    /// Move a waiting message to a place, from 0
    #[arg(long = "move", num_args = 2, value_names = ["ID", "PLACE"], group = "op")]
    pub to: Option<Vec<String>>,
    /// Take a waiting message out
    #[arg(long, value_name = "ID", group = "op")]
    pub remove: Option<String>,
    /// Go on after a failed or stopped turn paused the queue
    #[arg(long, group = "op")]
    pub resume: bool,
}

#[derive(Debug, Args)]
#[group(skip)]
pub struct AnswerArgs {
    /// The chat
    pub conversation: String,
    /// The request, by the id `follow` and `open` show
    pub ask: String,
    /// Allow the call
    #[arg(long, group = "how", required_unless_present_any = ["deny", "choose", "cancel"])]
    pub allow: bool,
    /// With --allow: for the rest of the session
    #[arg(long, requires = "allow")]
    pub always: bool,
    /// Deny the call
    #[arg(long, group = "how")]
    pub deny: bool,
    /// Answer a question, as question=answer; repeat for each
    #[arg(long, value_name = "QUESTION=ANSWER", group = "how")]
    pub choose: Vec<String>,
    /// Close the request without answering
    #[arg(long, group = "how")]
    pub cancel: bool,
}

#[derive(Debug, Args)]
pub struct SwitchArgs {
    /// The chat
    pub conversation: String,
    /// Another engine: a new session that receives the conversation
    #[arg(long, required_unless_present_any = ["model", "effort", "mode"])]
    pub agent: Option<String>,
    /// Another model
    #[arg(long)]
    pub model: Option<String>,
    /// Another effort
    #[arg(long)]
    pub effort: Option<String>,
    /// Another permission mode (a person's act: refused to agents)
    #[arg(long)]
    pub mode: Option<String>,
    /// Only say what would change and what would be left behind
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Md,
    Json,
}

impl AtlasCommand for ChatArgs {
    async fn run(self) -> Result<()> {
        let json = self.json;
        let there = self.on.client(json).await;
        if let Err(fail) = run(self.command, there, json).await {
            fail.exit(json);
        }
        Ok(())
    }
}

/// hostd, checked to have the chat. Its failures are coded. `there`: it is another computer's (`--on`).
pub(crate) struct Host {
    pub(crate) client: HostClient,
    there: bool,
}

impl Host {
    async fn connect(there: Option<HostClient>) -> Result<Self, Fail> {
        let (there, client) = match there {
            Some(client) => (true, client),
            None => (
                false,
                HostClient::connect_dir(&paths::base(), "cli")
                    .await
                    .map_err(|e| {
                        Fail::new("chat.hostd_down", &e.to_string()).next("atlas hostd")
                    })?,
            ),
        };
        let got = client
            .call(
                "push_wants",
                json!({"caps": [atlas_host::protocol::PUSH_CHAT]}),
            )
            .await;
        let has = got.is_ok_and(|v| {
            v["caps"]
                .as_array()
                .is_some_and(|c| c.iter().any(|c| c == atlas_host::protocol::PUSH_CHAT))
        });
        if !has {
            return Err(Fail::new("chat.hostd_old", "this hostd has no chat")
                .next("atlas hostd --reconcile"));
        }
        Ok(Self { client, there })
    }

    pub(crate) async fn call(&self, cmd: &str, args: Value) -> Result<Value, Fail> {
        // What may rightly take longer than hostd's usual answer: engines are asked, or a turn is waited for.
        let long = match cmd {
            "chat_models" => Some(90),
            "chat_open" | "chat_switch" | "chat_trust" => Some(60),
            "chat_release" => Some(24 * 3600),
            _ => None,
        };
        match long {
            Some(secs) => {
                self.client
                    .call_within(cmd, args, Duration::from_secs(secs))
                    .await
            }
            None => self.client.call(cmd, args).await,
        }
        .map_err(Fail::from)
    }

    /// The chat of `conversation` as `list` has it: reading it changes nothing.
    pub(crate) async fn entry(&self, conversation: &str) -> Result<Value, Fail> {
        let mut list = self.call("chat_list", json!({})).await?;
        list["chats"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .find(|c| c["conversation"] == conversation)
            .map(Value::take)
            .ok_or_else(|| {
                Fail::new("chat.unknown_conversation", "there is no such chat")
                    .arg("conversation", conversation)
                    .next("atlas chat list")
            })
    }

    /// The whole view of a chat without taking its session back from a terminal.
    async fn peek(&self, conversation: &str) -> Result<Value, Fail> {
        self.call(
            "chat_open",
            json!({"conversation": conversation, "peek": true}),
        )
        .await
    }
}

fn inside_agent() -> bool {
    atlas_core::agents::inside_agent(|k| std::env::var(k).ok())
}

/// Refuse what only a person may do to a command run inside an agent's session, its own chat or another's.
fn person_only() -> Result<(), Fail> {
    if inside_agent() {
        return Err(Fail::new(
            "chat.agent_refused",
            "only a person can do this, not a command inside an agent's session",
        ));
    }
    Ok(())
}

fn out(line: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
}

fn print(json: bool, value: &Value, human: impl FnOnce(&Value)) {
    if json {
        out(&value.to_string());
    } else {
        human(value);
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// The bytes of one piece of a picture: hostd drops a request line over 1 MiB, so a message carries only the hash.
const PIECE: usize = 512 * 1024;

fn read_picture(path: &Path) -> Result<(&'static str, Vec<u8>), Fail> {
    let bad =
        |why: String| Fail::new("chat.bad_picture", &why).arg("path", &path.display().to_string());
    let mime = mime(path).ok_or_else(|| bad("not a png, jpg, gif or webp".into()))?;
    let data = std::fs::read(path).map_err(|e| bad(e.to_string()))?;
    if data.is_empty() {
        return Err(bad("the file is empty".into()));
    }
    Ok((mime, data))
}

/// The `images` of a message: each file is read, then sent in pieces, and named by the hash hostd answers.
async fn pictures(host: &Host, conversation: &str, paths: &[PathBuf]) -> Result<Vec<Value>, Fail> {
    let read = paths
        .iter()
        .map(|p| read_picture(p))
        .collect::<Result<Vec<_>, _>>()?;
    let mut images = Vec::with_capacity(read.len());
    for ((mime, data), path) in read.into_iter().zip(paths) {
        let upload = paths::new_id();
        let pieces = data.len().div_ceil(PIECE);
        let mut done = Value::Null;
        for (seq, piece) in data.chunks(PIECE).enumerate() {
            done = host
                .call(
                    "chat_picture_put",
                    json!({"conversation": conversation, "upload": upload, "seq": seq,
                           "data": B64.encode(piece), "last": seq + 1 == pieces}),
                )
                .await?;
        }
        if !done["hash"].is_string() {
            return Err(Fail::new("chat.bad_picture", str_of(&done, "state"))
                .arg("path", &path.display().to_string()));
        }
        images.push(json!({"mime": mime, "hash": done["hash"]}));
    }
    Ok(images)
}

/// Who, how it is, where, and the id `atlas chat` takes.
fn chat_row(out: Out, c: &Value) -> [String; 4] {
    let id = out.dim(str_of(c, "conversation"));
    if let Some(code) = c["unreadable"].as_str() {
        return [
            format!("{} {code}", out.mark(Mark::Failed)),
            Fail::new(code, code).sentence(),
            id,
            String::new(),
        ];
    }
    let (mark, state) = if c["released"] == true {
        (Mark::Off, t!("cmd_chat_in_terminal"))
    } else if c["running"] == true {
        (Mark::Live, t!("cmd_chat_running"))
    } else {
        (Mark::Off, t!("cmd_chat_idle"))
    };
    [
        format!("{} {}", out.mark(mark), out.strong(str_of(c, "agent"))),
        state,
        id,
        atlas_look::tilde(Path::new(str_of(c, "cwd"))),
    ]
}

fn chat_lines(chats: &[Value]) {
    let look = Out::stdout();
    let rows: Vec<_> = chats.iter().map(|c| chat_row(look, c)).collect();
    for line in look.columns(2, &rows) {
        out(&line);
    }
}

fn queue_lines(queue: &Value) {
    let items = queue["items"].as_array().map_or(&[][..], Vec::as_slice);
    if items.is_empty() {
        out(&t!("cmd_chat_queue_empty"));
    }
    for (at, m) in items.iter().enumerate() {
        out(&format!(
            "{at}  {}  {}",
            str_of(m, "client_id"),
            str_of(m, "text")
        ));
    }
    if queue["paused"] == true {
        out(&t!("cmd_chat_queue_paused"));
    }
}

fn view_lines(view: &Value) {
    chat_lines(std::slice::from_ref(view));
    for ask in view["asks"].as_array().into_iter().flatten() {
        let waits = t!(
            "cmd_chat_waits",
            tool = str_of(ask, "tool"),
            ask = str_of(ask, "id")
        );
        out(&Out::stdout().said(Mark::Needs, &waits));
    }
    queue_lines(&view["queue"]);
}

/// A folder of this computer means nothing on another one.
fn refuse_path_from_here(command: &ChatCommand) -> Result<(), Fail> {
    let needs = match command {
        ChatCommand::Open(a) => {
            a.agent.is_some() && !a.cwd.as_deref().is_some_and(Path::is_absolute)
        }
        ChatCommand::Trust { dir, .. } => !dir.is_absolute(),
        _ => false,
    };
    if needs {
        return Err(Fail::new(
            "chat.path_on_other_computer",
            &t!("cmd_chat_on_needs_path"),
        ));
    }
    Ok(())
}

async fn run(command: ChatCommand, there: Option<HostClient>, json: bool) -> Result<(), Fail> {
    // Refused before anything is asked of hostd.
    match &command {
        ChatCommand::Answer(_) | ChatCommand::Trust { .. } => person_only()?,
        ChatCommand::Switch(a) if a.mode.is_some() => person_only()?,
        ChatCommand::Delete { dry_run: false, .. } => person_only()?,
        // A terminal takes the session over, and the raw frames hold what the thread left out.
        ChatCommand::Open(a) if a.terminal && !a.dry_run => person_only()?,
        ChatCommand::Export { debug: true, .. } => person_only()?,
        _ => {}
    }
    if there.is_some() {
        refuse_path_from_here(&command)?;
    }
    let host = Host::connect(there).await?;
    match command {
        ChatCommand::List { cwd } => {
            let v = host
                .call(
                    "chat_list",
                    json!({"cwd": cwd.map(|c| if host.there { c } else { absolute(&c) })}),
                )
                .await?;
            print(json, &v, |v| {
                let chats = v["chats"].as_array().map_or(&[][..], Vec::as_slice);
                if chats.is_empty() {
                    out(&t!("cmd_chat_none"));
                }
                chat_lines(chats);
            });
        }
        ChatCommand::Sessions { words, cwd, limit } => {
            let cwds: Vec<_> = cwd
                .into_iter()
                .map(|c| if host.there { c } else { absolute(&c) })
                .collect();
            let args = json!({"cwds": cwds, "query": words.join(" "), "limit": limit});
            let v = host.call("chat_sessions", args).await?;
            print(json, &v, lists::sessions);
        }
        ChatCommand::Commands { of, words } => {
            let v = lists::menu(&host, &of, &words).await?;
            print(json, &v, lists::commands);
        }
        ChatCommand::Open(a) => open(&host, a, json).await?,
        ChatCommand::Send(a) => send(&host, a, json).await?,
        ChatCommand::Tell {
            conversation,
            helper,
            text,
            client_id,
        } => tell(&host, conversation, helper, text, client_id, json).await?,
        ChatCommand::Aside {
            conversation,
            question,
            after,
        } => {
            aside::aside(
                &host,
                &conversation,
                question.as_deref(),
                after.as_deref(),
                json,
            )
            .await?;
        }
        ChatCommand::Follow {
            conversation,
            turn,
            since,
        } => follow::follow(&host, &conversation, turn, since, json).await?,
        ChatCommand::Queue(a) => queue(&host, a, json).await?,
        ChatCommand::Stop {
            conversation,
            dry_run,
        } => stop(&host, &conversation, dry_run, json).await?,
        ChatCommand::Answer(a) => answer(&host, a, json).await?,
        ChatCommand::Models { refresh, wait } => models(&host, refresh, wait, json).await?,
        ChatCommand::Delete {
            conversation,
            dry_run,
        } => delete(&host, &conversation, dry_run, json).await?,
        ChatCommand::Switch(a) => switch(&host, a, json).await?,
        ChatCommand::Export {
            conversation,
            format,
            output,
            debug,
        } => {
            let format = format.unwrap_or(if json { Format::Json } else { Format::Md });
            export::export(&host, &conversation, format, output.as_deref(), debug).await?;
        }
        ChatCommand::Trust { dir, agent, digest } => {
            trust(&host, &dir, agent, digest, json).await?;
        }
    }
    Ok(())
}

async fn stop(host: &Host, conversation: &str, dry_run: bool, json: bool) -> Result<(), Fail> {
    if dry_run {
        let entry = host.entry(conversation).await?;
        let v = json!({"dry_run": true, "stopping": entry["running"], "queued": entry["queued"]});
        print(json, &v, |v| {
            out(&if v["stopping"] == true {
                t!("cmd_chat_would_stop", queued = v["queued"].to_string())
            } else {
                t!("cmd_chat_nothing_running")
            });
        });
        return Ok(());
    }
    let v = host
        .call("chat_stop", json!({"conversation": conversation}))
        .await?;
    print(json, &v, |v| {
        out(&if v["stopping"] == true {
            t!("cmd_chat_stopping")
        } else {
            t!("cmd_chat_nothing_running")
        });
    });
    Ok(())
}

async fn answer(host: &Host, a: AnswerArgs, json: bool) -> Result<(), Fail> {
    let mut answers = Map::new();
    for pair in &a.choose {
        let (q, value) = pair
            .split_once('=')
            .ok_or_else(|| Fail::new("chat.bad_choice", "--choose takes question=answer"))?;
        answers.insert(q.into(), value.into());
    }
    if a.always {
        let view = host.peek(&a.conversation).await?;
        let named = view["asks"].as_array().into_iter().flatten().any(|ask| {
            ask["id"] == a.ask.as_str() && ask["rules"].as_array().is_some_and(|r| !r.is_empty())
        });
        if !named {
            return Err(Fail::new(
                "chat.no_rule",
                "the request names no rule to allow for the session",
            )
            .next(&format!(
                "atlas chat answer {} {} --allow",
                a.conversation, a.ask
            )));
        }
    }
    let allow = (a.allow || a.deny).then_some(a.allow);
    let v = host
        .call(
            "chat_answer",
            json!({"conversation": a.conversation, "ask": a.ask, "answer": {
                "allow": allow, "always": a.always, "answers": answers, "cancel": a.cancel,
            }}),
        )
        .await?;
    print(json, &v, |_| out(&t!("cmd_chat_answered")));
    Ok(())
}

/// hostd answers from its cache at once and pushes each engine's own answer: wait for the ones still to come.
async fn models(host: &Host, refresh: bool, wait: u64, json: bool) -> Result<(), Fail> {
    // Listening before asking, so no answer is missed.
    let mut pushed = host.client.events();
    let asked = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut v = host
        .call("chat_models", json!({"refresh": refresh}))
        .await?;
    let mut pending: Vec<String> = v["engines"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, e)| {
            e["status"] == "loading"
                // Asked again: what was answered before this call is the old list.
                || refresh
                    && e["status"] != "missing"
                    && e["fetched_ms"].as_u64().is_some_and(|at| at < asked)
        })
        .map(|(agent, _)| agent.clone())
        .collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
    while !pending.is_empty() {
        match tokio::time::timeout_at(deadline, pushed.recv()).await {
            Ok(Ok(line)) if line["ev"] == "chat_models" => {
                let agent = str_of(&line, "agent");
                if let Some(at) = pending.iter().position(|p| p == agent) {
                    pending.remove(at);
                    let mut engine = line["engine"].clone();
                    if engine["capabilities"].is_null() {
                        engine["capabilities"] = v["engines"][agent]["capabilities"].take();
                    }
                    v["engines"][agent] = engine;
                }
            }
            Ok(Ok(line)) if line["ev"] == "disconnected" => break,
            Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
            Ok(Err(RecvError::Closed)) | Err(_) => break,
        }
    }
    v["unanswered"] = json!(pending);
    print(json, &v, |v| {
        for (agent, e) in v["engines"].as_object().into_iter().flatten() {
            out(&format!("{agent}  {}", str_of(e, "status")));
            for m in e["models"].as_array().into_iter().flatten() {
                out(&format!("  {}  {}", str_of(m, "id"), str_of(m, "label")));
            }
        }
        for agent in v["unanswered"].as_array().into_iter().flatten() {
            out(&t!(
                "cmd_chat_unanswered",
                agent = agent.as_str().unwrap_or_default(),
                seconds = wait.to_string()
            ));
        }
    });
    Ok(())
}

async fn delete(host: &Host, conversation: &str, dry_run: bool, json: bool) -> Result<(), Fail> {
    // Also what `list` cannot read: a record that is damaged is deleted this way.
    let entry = host.entry(conversation).await?;
    if !dry_run {
        host.call(
            "chat_close",
            json!({"conversation": conversation, "delete": true}),
        )
        .await?;
    }
    let v = json!({"conversation": conversation, "dry_run": dry_run, "deleted": !dry_run,
                   "running": entry["running"], "queued": entry["queued"]});
    print(json, &v, |_| {
        out(&if dry_run {
            t!("cmd_chat_would_delete")
        } else {
            t!("cmd_chat_deleted")
        });
    });
    Ok(())
}

async fn open(host: &Host, a: OpenArgs, json: bool) -> Result<(), Fail> {
    if a.terminal {
        let conversation = a.conversation.unwrap_or_default();
        if a.dry_run {
            let entry = host.entry(&conversation).await?;
            let v = json!({"dry_run": true, "running": entry["running"], "queued": entry["queued"],
                           "released": entry["released"]});
            print(json, &v, |v| {
                out(&if v["running"] == true {
                    t!("cmd_chat_would_release_running")
                } else {
                    t!("cmd_chat_would_release")
                });
            });
            return Ok(());
        }
        let running = match (a.wait, a.stop) {
            (true, _) => Some("wait"),
            (_, true) => Some("stop"),
            _ => None,
        };
        let v = host
            .call(
                "chat_release",
                json!({"conversation": conversation, "running": running}),
            )
            .await?;
        print(json, &v, |v| {
            let argv: Vec<&str> = v["argv"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            out(&format!("cd {} && {}", str_of(v, "cwd"), argv.join(" ")));
        });
        return Ok(());
    }
    let cwd = a
        .agent
        .is_some()
        .then(|| absolute(a.cwd.as_deref().unwrap_or(Path::new("."))));
    let v = host
        .call(
            "chat_open",
            json!({"conversation": a.conversation, "agent": a.agent, "cwd": cwd, "session_id": a.session}),
        )
        .await?;
    print(json, &v, view_lines);
    Ok(())
}

/// `-`: the input is the message.
fn message_text(text: String) -> Result<String, Fail> {
    if text != "-" {
        return Ok(text);
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| Fail::new("chat.failed", &e.to_string()))?;
    Ok(text)
}

async fn tell(
    host: &Host,
    conversation: String,
    helper: String,
    text: String,
    client_id: Option<String>,
    json: bool,
) -> Result<(), Fail> {
    let text = message_text(text)?;
    let client_id = client_id.unwrap_or_else(paths::new_id);
    let args = json!({"conversation": conversation, "client_id": client_id, "helper": helper, "text": text});
    let mut v = host
        .call("chat_tell", args)
        .await
        .map_err(|f| f.arg("client_id", &client_id))?;
    v["conversation"] = conversation.into();
    v["helper"] = helper.into();
    v["client_id"] = client_id.into();
    print(json, &v, |v| {
        let (id, state) = (str_of(v, "client_id"), str_of(v, "state"));
        out(&t!("cmd_chat_sent", id = id, state = state));
    });
    Ok(())
}

async fn send(host: &Host, a: SendArgs, json: bool) -> Result<(), Fail> {
    let text = message_text(a.text)?;
    let images = pictures(host, &a.conversation, &a.images).await?;
    let client_id = a.client_id.unwrap_or_else(paths::new_id);
    let cmd = if a.now { "chat_steer" } else { "chat_send" };
    let sent = host
        .call(
            cmd,
            json!({"conversation": a.conversation, "client_id": client_id, "text": text, "images": images}),
        )
        .await;
    // The id goes with every failure: the same one sends it again without doubling it.
    let mut v = sent.map_err(|f| f.arg("client_id", &client_id))?;
    if v["state"] == "not_sent" {
        return Err(
            Fail::new("chat.not_sent", "the engine did not take the message")
                .arg("client_id", &client_id)
                .next(&format!(
                    "atlas chat follow {} --turn {client_id}",
                    a.conversation
                )),
        );
    }
    v["conversation"] = a.conversation.into();
    v["client_id"] = client_id.into();
    print(json, &v, |v| {
        let id = str_of(v, "client_id");
        out(&if v["queued"] == true {
            t!("cmd_chat_queued", id = id)
        } else {
            t!("cmd_chat_sent", id = id, state = str_of(v, "state"))
        });
    });
    Ok(())
}

async fn queue(host: &Host, a: QueueArgs, json: bool) -> Result<(), Fail> {
    let op = if let Some([id, text]) = a.edit.as_deref() {
        Some(json!({"do": "edit", "client_id": id, "text": text}))
    } else if let Some([id, place]) = a.to.as_deref() {
        let to: usize = place
            .parse()
            .map_err(|_| Fail::new("chat.bad_place", "the place is a number from 0"))?;
        Some(json!({"do": "move", "client_id": id, "to": to}))
    } else if let Some(id) = a.remove {
        Some(json!({"do": "remove", "client_id": id}))
    } else {
        a.resume.then(|| json!({"do": "resume"}))
    };
    let v = match op {
        Some(op) => {
            host.call(
                "chat_queue",
                json!({"conversation": a.conversation, "op": op}),
            )
            .await?
        }
        None => host.peek(&a.conversation).await?["queue"].take(),
    };
    print(json, &v, queue_lines);
    Ok(())
}

async fn switch(host: &Host, a: SwitchArgs, json: bool) -> Result<(), Fail> {
    let id = a.conversation;
    let mut v = json!({"conversation": id, "dry_run": a.dry_run});
    if let Some(agent) = &a.agent {
        v["switch"] = host
            .call(
                "chat_switch",
                json!({"conversation": id, "agent": agent, "model": a.model, "dry_run": a.dry_run}),
            )
            .await?;
    }
    // With another engine the model went with the switch.
    let model = a.model.filter(|_| a.agent.is_none());
    if a.dry_run {
        host.entry(&id).await?;
        v["would_set"] = json!({"model": model, "effort": a.effort, "mode": a.mode});
    } else if model.is_some() || a.effort.is_some() || a.mode.is_some() {
        v["options"] = host
            .call(
                "chat_options",
                json!({"conversation": id, "model": model, "effort": a.effort, "mode": a.mode}),
            )
            .await?["options"]
            .take();
    }
    print(json, &v, |v| {
        let s = &v["switch"];
        if s.is_object() {
            let args = (
                str_of(s, "from"),
                str_of(s, "to"),
                s["carried"].to_string(),
                s["dropped"].to_string(),
            );
            out(&if v["dry_run"] == true {
                t!(
                    "cmd_chat_would_switch",
                    from = args.0,
                    to = args.1,
                    carried = args.2,
                    dropped = args.3
                )
            } else {
                t!(
                    "cmd_chat_switched",
                    from = args.0,
                    to = args.1,
                    carried = args.2,
                    dropped = args.3
                )
            });
        }
        if v["options"].is_object() {
            out(&t!("cmd_chat_options_set"));
        }
    });
    Ok(())
}

async fn trust(
    host: &Host,
    dir: &Path,
    agent: Option<String>,
    digest: Option<String>,
    json: bool,
) -> Result<(), Fail> {
    let dir = absolute(dir);
    let dry_run = digest.is_none();
    let v = host
        .call(
            "chat_trust",
            json!({"dir": dir, "agent": agent, "digest": digest, "dry_run": dry_run}),
        )
        .await?;
    if v["trusted"] != true {
        // Listed, not granted: the yes is the next command, and names exactly this list.
        let mut command = format!(
            "atlas chat trust {}",
            atlas_core::heavy::sh_quote(&dir.to_string_lossy())
        );
        if let Some(agent) = &agent {
            command = format!("{command} --agent {agent}");
        }
        command = format!("{command} --digest {}", str_of(&v, "digest"));
        let mut fail = Fail::new("chat.folder_not_trusted", "this folder is not trusted")
            .arg("root", str_of(&v, "folder"))
            .next(&command);
        for key in ["folder", "digest", "runs"] {
            fail = fail.value(key, v[key].clone());
        }
        return Err(fail);
    }
    print(json, &v, |v| {
        fail::runs_lines(&v["runs"], out);
        out(&t!("cmd_chat_trusted", folder = str_of(v, "folder")));
    });
    Ok(())
}
