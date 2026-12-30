//! Crewmates in the directory, and the road of a message to one and from one. A crewmate that lives in this hostd is an
//! entry like any agent. A message to it becomes a task of it (a question to a busy one is answered beside its work,
//! `crew::runner::side`) and what the task answers comes back as mail.
//!
//! **Who may read the person's agents** (closed by default): a crewmate sees them, and writes to them, only in a task the
//! person of this computer started, only those of its own project, and only while the person has not turned that project
//! off. Anywhere else it sees the other crewmates and nothing says more exists.

use std::path::Path;
use std::sync::Arc;

use atlas_core::heavy::now_ms;
use atlas_core::progress::Failure;
use atlas_core::sys::CommandExt as _;
use serde_json::{Value, json};

use super::directory::{self, Row};
use super::send::{Sender, put};
use super::store::{Kind, Message, Party, State, Store};
use super::{Put, TEXT_MAX, WAITS_MS, end, read, update, wire};
use crate::crew::handlers::tasks::{Marks, send_task};
use crate::crew::members::OWNER;
use crate::crew::policy::Origin;
use crate::crew::store::{Crewmate, Mode, ProjectRef, SideAsk, Task, TaskState};
use crate::server::Hub;

/// The most changed files an entry names.
const FILES: usize = 30;

pub(crate) fn key(crewmate_id: &str) -> String {
    format!("crewmate:{crewmate_id}")
}

/// The one name of a repository, for comparing a crewmate's project with a checkout's remote.
fn project_of_url(url: &str) -> Option<String> {
    crate::crew::policy::project_key(url)
}

/// The project keys of the checkout at `dir`: of each of its remotes.
pub(super) fn keys_of(dir: &str) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args(["-C", dir, "config", "--get-regexp", r"^remote\..*\.url$"])
        .no_window()
        .output();
    let Ok(out) = out else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| project_of_url(l.split_once(' ')?.1))
        .collect()
}

fn keys_of_crewmate(c: &Crewmate) -> Vec<String> {
    match &c.project {
        Some(ProjectRef::Git { url, .. }) => project_of_url(url).into_iter().collect(),
        Some(ProjectRef::Path { path }) => keys_of(path),
        None => Vec::new(),
    }
}

fn level(mode: Mode) -> u8 {
    match mode {
        Mode::Ask => 0,
        Mode::Edits => 1,
        Mode::Bypass => 2,
    }
}

/// The crewmates that live here, as entries of the directory.
pub(super) fn rows(hub: &Hub) -> Vec<Row> {
    if !hub.hosts_crew() {
        return Vec::new();
    }
    let mut mates = hub.crew.store.list_crewmates();
    mates.retain(|c| !hub.crew.is_archived(&c.id));
    mates.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    let mut taken = std::collections::HashSet::new();
    mates
        .into_iter()
        .map(|c| {
            let mut name = c.name.clone();
            for i in 2.. {
                if taken.insert(name.to_lowercase()) {
                    break;
                }
                name = format!("{}-{i}", c.name);
            }
            let task = hub
                .crew
                .runners
                .running_tasks(&c.id)
                .first()
                .and_then(|id| hub.crew.store.task(&c.id, id));
            let state = match &task {
                Some(t) if t.state == TaskState::WaitingAction => "waiting",
                _ if hub.crew.may_start(&c.id).is_err() => "paused",
                Some(_) => "working",
                None => "idle",
            };
            Row {
                name,
                key: key(&c.id),
                engine: c
                    .engine
                    .as_ref()
                    .map_or(c.agent.clone(), |e| e.kind.clone()),
                worktree: String::new(),
                cwd: match &c.project {
                    Some(ProjectRef::Path { path }) => path.clone(),
                    _ => String::new(),
                },
                state,
                // The title only: a task's prompt can be a stranger's words, and agents read this list.
                now: task
                    .as_ref()
                    .and_then(|t| t.title.clone())
                    .unwrap_or_default(),
                level: level(c.mode),
                pane: None,
                pty: None,
                conversation: None,
                draft: false,
                crewmate: Some(c.id),
                title: task
                    .as_ref()
                    .and_then(|t| t.title.clone())
                    .unwrap_or_default(),
                since: task
                    .and_then(|t| t.started_at)
                    .map_or(0, |s| s.saturating_mul(1000)),
            }
        })
        .collect()
}

/// Whether `task` was started by the person of this computer, so its crewmate may read their agents. A task of another
/// member, an automation, GitHub, a webhook, a customer or another crewmate is not.
pub(super) fn opens_for(task: &Task) -> bool {
    task.creator.as_ref().is_none_or(|c| c.id == OWNER)
        && task.steered_by.iter().all(|id| id == OWNER)
        && task.trigger_id.is_none()
        && task.origin.is_none()
        && !task.untrusted()
        && task.origin() == Origin::Owner
        && task.source != "telegram"
        // Another computer's message (`computer:<name>`): not this computer's person.
        && task.source != "remote"
        && !task.source.starts_with("agui")
}

/// The keys of the rows the crewmate of `me` may read in a task that is `open`.
fn visible(store: &Store, rows: &[Row], c: &Crewmate, open: bool) -> Vec<String> {
    let me = key(&c.id);
    // A conversation carried into the next task would carry what it read with it, into anyone's.
    let projects: Vec<String> = if open && c.session.is_fresh() {
        let mut p = keys_of_crewmate(c);
        p.retain(|k| !store.crew_hidden.contains(k));
        p
    } else {
        Vec::new()
    };
    rows.iter()
        .filter(|r| r.key != me)
        .filter(|r| {
            r.crewmate.is_some()
                || (!projects.is_empty() && keys_of(&r.cwd).iter().any(|k| projects.contains(k)))
        })
        .map(|r| r.key.clone())
        .collect()
}

/// The files a checkout has changed, by name. A file that reads like a secret is not named.
fn changed(dir: &str) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args(["--no-optional-locks", "-C", dir])
        .args(["status", "--porcelain", "-z", "--no-renames"])
        .args(["--untracked-files=normal"])
        .no_window()
        .output();
    let Ok(out) = out else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter_map(|e| e.get(3..))
        .filter(|path| !secretish(path))
        .take(FILES)
        .map(str::to_string)
        .collect()
}

fn secretish(path: &str) -> bool {
    let file = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    file.starts_with(".env")
        || file.starts_with("id_rsa")
        || file.starts_with("id_ed25519")
        || [".pem", ".key", ".p12", ".pfx", ".keystore"]
            .iter()
            .any(|e| file.ends_with(e))
        || ["secret", "credential", "password", "token"]
            .iter()
            .any(|w| file.contains(w))
}

/// What a crewmate is told of an entry: never a transcript, a prompt, terminal text or a folder.
fn view(r: &Row, computer: &str) -> Value {
    let mine = r.crewmate.is_some();
    json!({
        "name": r.name,
        "kind": if mine { "crewmate" } else { "agent" },
        "engine": r.engine,
        "worktree": r.worktree,
        "state": r.state,
        "since": r.since,
        "title": r.title,
        "files": if mine { Vec::new() } else { changed(&r.cwd) },
        "computer": computer,
    })
}

struct Calling {
    crewmate: Crewmate,
    task: Task,
}

fn calling(hub: &Hub, crewmate_id: &str, body: &Value) -> Result<Calling, String> {
    let task = body["pane_key"]
        .as_str()
        .and_then(|p| crate::crew::pane::task_id(p, crewmate_id))
        .and_then(|id| hub.crew.store.task(crewmate_id, id))
        .ok_or("this call names no task of yours")?;
    let crewmate = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_err(|_| "there is no such crewmate")?;
    Ok(Calling { crewmate, task })
}

/// `atlas_agents` and `atlas_agent_send` of a crewmate (`POST /crew/<id>/…`). Who it is comes from the token the route
/// was opened with; `bound` says the token is this task's own, without which it is told of crewmates alone.
pub(crate) fn route(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    body: &Value,
    send: bool,
    bound: bool,
) -> Result<Value, String> {
    let c = calling(hub, crewmate_id, body)?;
    let open = bound && opens_for(&c.task);
    let (me, rows, sees) = hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, None);
        let sees = visible(store, &rows, &c.crewmate, open);
        let me = rows.iter().find(|r| r.key == key(crewmate_id)).cloned();
        (me, rows, sees)
    });
    let me = me.ok_or("you are not in the directory")?;
    if !send {
        let computer = crate::server::hostname();
        let agents: Vec<Value> = rows
            .iter()
            .filter(|r| sees.contains(&r.key))
            .map(|r| view(r, &computer))
            .collect();
        return Ok(json!({ "agents": agents }));
    }
    let args = &body["args"];
    let to = args["to"].as_str().unwrap_or_default().to_lowercase();
    // A message to a crewmate is a new task the person's own words would make, so one crewmate writing to another would
    // wash any task (a stranger's too) into one that reads everything: between crewmates there is `delegate`, with its
    // approval and its limits.
    let (mates, local): (Vec<&Row>, Vec<&Row>) = rows
        .iter()
        .filter(|r| sees.contains(&r.key))
        .partition(|r| r.crewmate.is_some());
    if mates.iter().any(|r| r.name.to_lowercase() == to) {
        return Err("atlas_agent_send writes to your person's agents: hand work to a crewmate with delegate".into());
    }
    let sees: Vec<String> = local.into_iter().map(|r| r.key.clone()).collect();
    let message = Put {
        to: args["to"].as_str().map(str::to_string),
        text: args["text"].as_str().unwrap_or_default().to_string(),
        client_id: args["client_id"].as_str().map(str::to_string),
        ..Default::default()
    };
    put(hub, Sender::Crewmate(Box::new(me), sees), message)
        .map(|v| json!({"id": v["id"], "state": v["state"], "to": v["to"]}))
        .map_err(String::from)
}

/// The line of a task's prompt that says other agents work in its project now; none when there are none.
pub(crate) fn prompt_line(hub: &Hub, crewmate: &Crewmate, task: &Task) -> String {
    let open = opens_for(task);
    let local = hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, None);
        let sees = visible(store, &rows, crewmate, open);
        rows.iter()
            .any(|r| r.crewmate.is_none() && sees.contains(&r.key))
    });
    if local {
        "Other agents work in this project now: atlas_agents lists them and what each changes; \
         atlas_agent_send writes to one.\n"
            .into()
    } else {
        String::new()
    }
}

/// Where `text` is cut to the most a message holds.
fn clip(text: &str) -> &str {
    let mut at = text.len().min(TEXT_MAX);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    &text[..at]
}

/// One step of a message to a crewmate: make its task, then follow it.
pub(super) fn advance(hub: &Hub, m: &Message) {
    let Some(id) =
        m.to.key
            .as_deref()
            .and_then(|k| k.strip_prefix("crewmate:"))
    else {
        return;
    };
    let Some(task_id) = &m.task else {
        return start(hub, id, m);
    };
    let Some(task) = hub.crew.store.task(id, task_id) else {
        hub.mail
            .with(hub, |s| end(hub, s, &m.id, State::Refused, Some("ended")));
        return;
    };
    hub.mail.with(hub, |store| match task.state {
        TaskState::Queued => {}
        TaskState::Running | TaskState::WaitingAction => super::delivered(hub, store, &m.id),
        TaskState::Done => {
            super::delivered(hub, store, &m.id);
            let said = task.reply.as_deref().or(task.result.as_deref());
            match said.filter(|t| !t.trim().is_empty()) {
                // An answer to a crewmate's own question is not answered back.
                Some(said) if m.reply_to.is_none() => answer(hub, store, m, said),
                _ => read(hub, store, &m.id),
            }
        }
        TaskState::Failed => end(hub, store, &m.id, State::Refused, Some("failed")),
        TaskState::Cancelled => end(hub, store, &m.id, State::Refused, Some("cancelled")),
    });
}

fn start(hub: &Hub, id: &str, m: &Message) {
    let prompt = if m.from.is_person() {
        m.text.clone()
    } else {
        super::deliver::envelope_of(&m.from.name, &m.text)
    };
    // Never twice: the command id is the message's, so a hostd that died after making the task finds it.
    let command = format!("mail-{}", m.id);
    let made = send_task(
        hub,
        id.to_string(),
        prompt,
        match &m.from.key {
            None if m.from.is_person() => "mail",
            None => "remote",
            Some(_) => "agent",
        }
        .into(),
        None,
        Vec::new(),
        Marks {
            ui: false,
            dictated: false,
            read_only: m.read_only,
            follow_up_of: None,
            route: (m.kind == Kind::Ask).then_some(SideAsk::Auto),
            command_id: Some(&command),
            by: None,
        },
    );
    match made {
        Ok(v) => hub.mail.with(hub, |store| {
            let task = v["task"]["id"].as_str().map(str::to_string);
            update(hub, store, &m.id, |m| m.task = task);
        }),
        Err(e) => {
            // i18n-ignore: log
            eprintln!(
                "atlas hostd: message {} made no task: {}",
                m.id,
                String::from(e)
            );
            hub.mail
                .with(hub, |s| end(hub, s, &m.id, State::Refused, Some("failed")));
        }
    }
}

/// What the crewmate answered goes back to who asked, once.
fn answer(hub: &Hub, store: &mut Store, m: &Message, said: &str) {
    let there = store
        .messages
        .values()
        .any(|r| r.reply_to.as_deref() == Some(&m.id) && r.from.is(&m.to));
    if !there {
        let now = now_ms();
        let Ok(id) = atlas_core::sys::random_hex(4) else {
            return;
        };
        let reply = Message {
            id,
            client_id: None,
            from: m.to.clone(),
            to: m.from.clone(),
            kind: Kind::Say,
            text: clip(said).to_string(),
            reply_to: Some(m.id.clone()),
            sent_at: now,
            expires_at: now.saturating_add(WAITS_MS),
            state: State::Waiting,
            reason: None,
            depth: m.depth.saturating_add(1),
            nudged: false,
            delivered_at: None,
            read_at: None,
            tries: 0,
            task: None,
            read_only: false,
        };
        // Not kept: tried again at the next step.
        if store.put(reply.clone()).is_err() {
            return;
        }
        wire::push(hub, store, &reply);
    }
    end(hub, store, &m.id, State::Answered, None);
}

/// `atlas agent crew`: whether the crewmates of the project at `dir` see the person's agents, and the switch.
pub(super) fn sees(hub: &Hub, dir: &str, on: Option<bool>) -> Result<Value, Failure> {
    let keys = keys_of(dir);
    let Some(project) = keys.first().cloned() else {
        return Ok(json!({"project": Value::Null, "on": false}));
    };
    hub.mail.with(hub, |store| {
        if let Some(on) = on {
            store
                .set_crew_sees(&keys, on)
                .map_err(|e| Failure::from(format!("cannot keep the switch: {e}")))?;
        }
        let hidden = keys.iter().any(|k| store.crew_hidden.contains(k));
        Ok(json!({"project": project, "on": !hidden}))
    })
}

/// Whether `dir` exists: an argument of a command is the caller's word.
pub(super) fn is_dir(dir: &str) -> bool {
    Path::new(dir).is_dir()
}

/// A party that is a crewmate.
pub(super) fn is_party(p: &Party) -> bool {
    p.key.as_deref().is_some_and(|k| k.starts_with("crewmate:"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::actor::{Actor, Kind as Who};

    // One row of "who may read it" per way a task starts.
    #[test]
    fn only_a_task_the_person_of_this_computer_started_reads_their_agents() {
        let owners = || Task::new("desktop", "who is on the cart?");
        assert!(opens_for(&owners()));
        for source in ["mail", "agent", "mobile"] {
            assert!(opens_for(&Task::new(source, "x")), "{source}");
        }
        for source in ["telegram", "agui:t1", "remote"] {
            assert!(!opens_for(&Task::new(source, "x")), "{source}");
        }
        let member = Actor {
            kind: Who::Person,
            id: "m-1".into(),
            device: None,
            name: None,
        };
        let mut t = owners();
        t.creator = Some(member);
        assert!(!opens_for(&t), "another member's task");
        let mut t = owners();
        t.steered_by = vec![OWNER.into(), "m-1".into()];
        assert!(!opens_for(&t), "a member steered it");
        let mut t = owners();
        t.trigger_id = Some("t".into());
        assert!(!opens_for(&t), "an automation");
        for started in [Origin::Automatic, Origin::Delegated, Origin::Stranger] {
            let mut t = owners();
            t.started_by = Some(started);
            assert!(!opens_for(&t), "{started:?}");
        }
        let mut t = owners();
        t.origin = Some(crate::crew::store::GithubOrigin {
            repo: "codeatlasdev/shop".into(),
            kind: crate::crew::store::GithubOriginKind::Mention,
            number: Some(1),
            comment_id: None,
            branch: None,
            base: None,
            reply_comment_id: None,
            requester: None,
        });
        assert!(!opens_for(&t), "from GitHub");
        let mut t = owners();
        t.no_auto = true;
        assert!(!opens_for(&t), "text a stranger can write");
    }

    #[test]
    fn a_file_that_reads_like_a_secret_is_never_named() {
        for path in [
            ".env",
            "apps/web/.env.local",
            "deploy/id_rsa",
            "certs/api.pem",
            "config/client_secret.json",
            "credentials",
        ] {
            assert!(secretish(path), "{path}");
        }
        for path in ["src/cart.css", "env.ts", "keyboard.rs"] {
            assert!(!secretish(path), "{path}");
        }
    }

    #[test]
    fn one_repository_is_one_key_however_it_is_written() {
        let key = project_of_url("https://github.com/CodeAtlasDev/shop.git");
        assert_eq!(key.as_deref(), Some("github.com/codeatlasdev/shop"));
        assert_eq!(project_of_url("git@github.com:codeatlasdev/shop.git"), key);
        assert_eq!(project_of_url("/a/folder/on/this/disk"), None);
    }
}
