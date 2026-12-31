//! The conversations with coding agents a person can go back to on this computer, as one list: the chats of Atlas and
//! the sessions the engines keep themselves (`sessions_dir` in `agents.json`), wherever they ran.
//!
//! An engine's folder holds far more than that, so what is not a conversation of a person is left out: the files of an
//! agent's helpers (`<session>/<name>.jsonl` beside `<session>.jsonl`), a crewmate's task, and a session nothing was said
//! in. Only the head of a file is read (and the tail, for a title given later), and again only once the file changed.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::commands::home;
use super::marks;
use super::record::{self, Record};
use crate::agents::history::{clean_title, text_of, typed};
use crate::server::Hub;

const HEAD_LINES: usize = 80;
const HEAD_BYTES: u64 = 512 * 1024;
const TAIL_BYTES: u64 = 64 * 1024;
/// How deep the engines nest their files (codex: a folder per year, month and day).
const DEPTH: u8 = 4;
const LIMIT: usize = 100;
const LIMIT_MAX: usize = 500;
/// A file written this recently while nobody here has its session: an agent outside Atlas is probably at work in it.
const FRESH: Duration = Duration::from_secs(60);

/// What a session file says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Head {
    id: String,
    /// The folder the session began in: where its engine finds it again.
    pub(super) cwd: PathBuf,
    title: Option<String>,
    prompt: Option<String>,
}

/// The heads read so far, each good for as long as its file has this time and size. `None`: no conversation of a person.
#[derive(Default)]
pub(super) struct Index(HashMap<PathBuf, (SystemTime, u64, Option<Head>)>);

struct File {
    agent: &'static str,
    path: PathBuf,
    changed: SystemTime,
    head: Head,
}

impl Index {
    fn read(&mut self, home: &Path) -> Vec<File> {
        let mut out = Vec::new();
        let mut kept = HashMap::with_capacity(self.0.len());
        for def in atlas_core::agents::all() {
            let Some(dir) = def.sessions_dir.as_deref() else {
                continue;
            };
            let names = names_beside(&home.join(dir));
            let mut files = Vec::new();
            session_files(&home.join(dir), DEPTH, &mut files);
            for path in files {
                let Some((changed, size)) = std::fs::metadata(&path)
                    .ok()
                    .and_then(|m| Some((m.modified().ok()?, m.len())))
                else {
                    continue;
                };
                let head = match self.0.remove(&path) {
                    Some((at, long, head)) if at == changed && long == size => head,
                    _ => head(&path),
                };
                if let Some(mut head) = head.clone() {
                    if let Some(name) = names.get(&head.id) {
                        head.title = Some(name.clone());
                    }
                    out.push(File {
                        agent: &def.id,
                        path: path.clone(),
                        changed,
                        head,
                    });
                }
                kept.insert(path, (changed, size, head));
            }
        }
        self.0 = kept;
        out
    }
}

/// The names codex keeps for its sessions, in a file of their own beside the folder; the last one of an id counts.
fn names_beside(sessions: &Path) -> HashMap<String, String> {
    let text = std::fs::read_to_string(sessions.with_file_name("session_index.jsonl"));
    text.unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let name = v["thread_name"].as_str()?.trim();
            (!name.is_empty()).then(|| Some((v["id"].as_str()?.to_string(), name.to_string())))?
        })
        .collect()
}

/// Every session file under `dir`. A folder named as a file beside it holds that session's helpers.
fn session_files(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut folders = Vec::new();
    let mut names = HashSet::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            folders.push(path);
        } else if kind.is_file()
            && path.extension().is_some_and(|x| x == "jsonl")
            && let Some(name) = path.file_stem()
            // omp's own (`__advisor.jsonl`).
            && !name.to_string_lossy().starts_with("__")
        {
            names.insert(name.to_os_string());
            out.push(path);
        }
    }
    if depth == 0 {
        return;
    }
    for folder in folders {
        if folder.file_name().is_none_or(|n| !names.contains(n)) {
            session_files(&folder, depth - 1, out);
        }
    }
}

/// What `file` says of itself, in any of the three formats: omp `{type: session, id, cwd}`, `{type: title}` and
/// `{type: message, message}`; claude `{sessionId, cwd, type, message}`; codex `{type: session_meta, payload: {id, cwd}}`
/// and `{type: response_item, payload: {role, content}}`. `None`: it is no conversation of a person.
pub(super) fn head(file: &Path) -> Option<Head> {
    // tree-access: an engine's session files under the person's own home
    let mut lines = BufReader::new(crate::fs::open_regular(file).ok()?.take(HEAD_BYTES));
    let (mut id, mut cwd, mut title, mut prompt) = (None, None, None, None);
    let (mut line, mut read) = (Vec::new(), 0);
    let mut whole = false;
    while prompt.is_none() && read < HEAD_LINES {
        line.clear();
        if lines.read_until(b'\n', &mut line).ok()? == 0 {
            whole = lines.get_ref().limit() > 0;
            break;
        }
        read += 1;
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let text = |at: &Value| at.as_str().map(str::to_string);
        match v["type"].as_str().unwrap_or_default() {
            // A helper's file (`agents::history::first_prompt_title`).
            "session_init" => return None,
            "session" => {
                id = text(&v["id"]);
                title = title.or_else(|| v["title"].as_str().and_then(clean_title));
            }
            "session_meta" => id = text(&v["payload"]["id"]),
            "title" => title = v["title"].as_str().and_then(clean_title),
            _ => id = id.or_else(|| text(&v["sessionId"])),
        }
        cwd = cwd
            .or_else(|| text(&v["cwd"]))
            .or_else(|| text(&v["payload"]["cwd"]));
        if v["isSidechain"] == true {
            return None;
        }
        let message = if v["message"].is_object() {
            &v["message"]
        } else {
            &v["payload"]
        };
        if message["role"] == "user" && v["isMeta"] != true {
            let said = text_of(&message["content"]);
            // What a crewmate's task begins with (`crew::approval`, `crew::read_only`).
            if said.trim_start().starts_with("[Atlas ") {
                return None;
            }
            prompt = typed(&said);
        }
    }
    // The end of the file, and nobody said anything.
    if prompt.is_none() && whole {
        return None;
    }
    Some(Head {
        id: id?,
        cwd: PathBuf::from(cwd.unwrap_or_default()),
        title: named_later(file).or(title),
        prompt,
    })
}

/// The title claude writes into the file again as it goes on: the person's own, else the one it made up.
fn named_later(file: &Path) -> Option<String> {
    let mut f = crate::fs::open_regular(file).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    f.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let last = |kind: &str, key: &str| {
        let mark = format!("\"type\":\"{kind}\"");
        tail.lines()
            .rev()
            .filter(|l| l.contains(&mark))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find_map(|v| clean_title(v[key].as_str()?))
    };
    last("custom-title", "customTitle").or_else(|| last("ai-title", "aiTitle"))
}

fn under(cwd: &Path, folders: &[PathBuf]) -> bool {
    // macOS says `/tmp` as `/private/tmp` in some engines.
    let bare = |p: &Path| -> PathBuf {
        let p = p.to_string_lossy();
        PathBuf::from(p.strip_prefix("/private").unwrap_or(&p))
    };
    let cwd = bare(cwd);
    folders.is_empty() || folders.iter().any(|f| cwd.starts_with(bare(f)))
}

fn ms(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Where each session is open right now: the agents in terminals, by session id.
fn in_terminals(hub: &Hub) -> HashMap<String, Value> {
    let at_prompt: HashSet<String> = hub
        .sessions
        .lock()
        .values()
        .filter(|s| s.exited().is_none() && s.at_prompt())
        .filter_map(|s| s.meta.scope.pane_key.clone())
        .collect();
    let mut live = hub.agents.live();
    live.retain(|(pane, _)| !hub.hides_pane(pane) && !at_prompt.contains(pane));
    live.into_iter()
        .filter_map(|(pane, st)| {
            let open = json!({"in": "terminal", "pane": pane, "state": st.state});
            Some((st.session_id?, open))
        })
        .collect()
}

/// The chats whose engine is at work, or waits for the person.
fn in_chats(hub: &Hub) -> HashMap<String, &'static str> {
    let chats: Vec<_> = {
        let open = hub.chat.open.lock();
        open.iter().map(|(k, c)| (k.clone(), c.clone())).collect()
    };
    chats
        .into_iter()
        .filter_map(|(id, chat)| {
            // A chat that is stuck is not waited for.
            let inner = chat.inner.try_lock_for(Duration::from_millis(50))?;
            inner.record.running.as_ref()?;
            let state = if inner.asks.is_empty() {
                "working"
            } else {
                "waiting"
            };
            Some((id, state))
        })
        .collect()
}

/// `chat_sessions`: what is open first, then the newest. `folders`: only what began in or under one of them.
pub(super) fn list(
    hub: &Hub,
    folders: &[PathBuf],
    query: Option<&str>,
    limit: Option<usize>,
) -> Value {
    let files = hub.chat.sessions.lock().read(&home(hub));
    let mut by_session: HashMap<(&str, &str), &File> = files
        .iter()
        .map(|f| ((f.agent, f.head.id.as_str()), f))
        .collect();
    let (terminals, chats) = (in_terminals(hub), in_chats(hub));
    let records = record::all(&hub.dir);
    let mut rows: Vec<Row> = Vec::new();
    for r in &records {
        // What a chat went through before it changed engine is in that chat.
        for (agent, session) in &r.previous {
            by_session.remove(&(agent.as_str(), session.as_str()));
        }
        let file = r
            .session_id
            .as_deref()
            .and_then(|s| by_session.remove(&(r.agent.as_str(), s)));
        rows.extend(Row::of_chat(r, file, &terminals, &chats));
    }
    rows.extend(
        by_session
            .into_values()
            .map(|f| Row::of_file(f, &terminals)),
    );
    rows.retain(|r| under(&r.cwd, folders));
    let words: Vec<String> = query
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    rows.retain(|r| r.has(&words));
    rows.sort_by_key(|r| std::cmp::Reverse((r.open.is_some(), r.updated_ms)));
    let limit = limit.unwrap_or(LIMIT).min(LIMIT_MAX);
    let more = rows.len() > limit;
    let sessions: Vec<Value> = rows.into_iter().take(limit).map(Row::view).collect();
    let unreadable: Vec<Value> = record::unreadable(&hub.dir)
        .into_iter()
        .map(|(conversation, why)| json!({"conversation": conversation, "code": why.code()}))
        .collect();
    json!({"sessions": sessions, "more": more, "unreadable": unreadable})
}

struct Row {
    agent: String,
    session_id: Option<String>,
    conversation: Option<String>,
    cwd: PathBuf,
    title: Option<String>,
    prompt: Option<String>,
    file: Option<PathBuf>,
    updated_ms: u64,
    open: Option<Value>,
    /// Somebody else wrote in it a moment ago.
    outside: bool,
}

impl Row {
    /// `None`: a chat nothing was said in yet.
    fn of_chat(
        r: &Record,
        file: Option<&File>,
        terminals: &HashMap<String, Value>,
        chats: &HashMap<String, &'static str>,
    ) -> Option<Self> {
        let draft = r.draft.as_ref().and_then(|d| record::title_of(&d.text));
        let title = r
            .title
            .clone()
            .or_else(|| file.and_then(|f| f.head.title.clone().or_else(|| f.head.prompt.clone())))
            .or(draft)?;
        let terminal = r.session_id.as_ref().and_then(|s| terminals.get(s));
        let open = match chats.get(&r.conversation) {
            Some(state) => Some(json!({"in": "chat", "state": state})),
            None => terminal.cloned(),
        };
        Some(Self {
            agent: r.agent.clone(),
            session_id: r.session_id.clone(),
            conversation: Some(r.conversation.clone()),
            cwd: r.cwd.clone(),
            title: Some(title),
            prompt: file.and_then(|f| f.head.prompt.clone()),
            file: file.map(|f| f.path.clone()),
            updated_ms: r.updated_ms.max(file.map_or(0, |f| ms(f.changed))),
            outside: r.released && open.is_none() && file.is_some_and(File::fresh),
            open,
        })
    }

    fn of_file(f: &File, terminals: &HashMap<String, Value>) -> Self {
        let open = terminals.get(&f.head.id).cloned();
        Self {
            agent: f.agent.into(),
            session_id: Some(f.head.id.clone()),
            conversation: None,
            cwd: f.head.cwd.clone(),
            title: f.head.title.clone().or_else(|| f.head.prompt.clone()),
            prompt: f.head.prompt.clone(),
            file: Some(f.path.clone()),
            updated_ms: ms(f.changed),
            outside: open.is_none() && f.fresh(),
            open,
        }
    }

    fn has(&self, words: &[String]) -> bool {
        let text = [
            self.title.as_deref().unwrap_or_default(),
            self.prompt.as_deref().unwrap_or_default(),
            &self.cwd.to_string_lossy(),
            &self.agent,
        ]
        .join("\n")
        .to_lowercase();
        words.iter().all(|w| text.contains(w))
    }

    fn view(self) -> Value {
        let mut v = json!({
            "agent": self.agent, "session_id": self.session_id, "cwd": self.cwd,
            "title": self.title, "updated_ms": self.updated_ms,
        });
        // The chat's own id where it is one: that stays when its engine changes.
        let id = self.conversation.as_deref().or(self.session_id.as_deref());
        if let Some(mark) =
            id.and_then(|id| marks::of_session(self.title.as_deref().unwrap_or_default(), id))
        {
            v["mark"] = mark.into();
        }
        if let Some(id) = self.conversation {
            v["conversation"] = id.into();
        }
        if let Some(file) = self.file {
            v["file"] = json!(file);
        }
        if self.prompt.is_some() && self.prompt != self.title {
            v["prompt"] = json!(self.prompt);
        }
        if let Some(open) = self.open {
            v["open"] = open;
        }
        for (key, on) in [
            ("outside", self.outside),
            ("folder_gone", !self.cwd.is_dir()),
        ] {
            if on {
                v[key] = true.into();
            }
        }
        v
    }
}

impl File {
    fn fresh(&self) -> bool {
        SystemTime::now()
            .duration_since(self.changed)
            .map_or(true, |d| d < FRESH)
    }
}
