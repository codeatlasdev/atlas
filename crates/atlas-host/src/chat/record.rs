//! hostd's own record of a chat, under `<hostd dir>/chat/<conversation>/`, private to this user: `record.json` (the
//! engine's session id, queue, draft, ledger of sends; replaced atomically) and `events.jsonl` (everything a client was
//! shown, appended before it is shown; a torn last line is skipped). Opening a chat reads these two and nothing else.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::aside::Aside;
use super::driver::Message;

/// Past this the oldest half of the events is dropped.
const EVENTS_MAX: u64 = 8 * 1024 * 1024;
/// The raw engine frames kept for the debug view.
const FRAMES_MAX: u64 = 512 * 1024;
/// How many sends a chat remembers, so that one said twice is taken once.
const LEDGER: usize = 200;
/// The format of `record.json`. Raised when an older build could not read a record or keep what is in it; fields it
/// merely does not know are written back ([`Record::extra`]), so adding one raises nothing.
pub(crate) const VERSION: u32 = 1;
/// The most chats one host keeps. Nothing of a chat is deleted to make room: past this a new one is refused.
const CHATS_MAX: usize = 1000;

fn current<S: serde::Serializer>(_: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u32(VERSION)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SendState {
    /// hostd holds it.
    Accepted,
    /// The engine took it.
    Read,
    NotSent,
    /// hostd stopped between handing it to the engine and the engine saying it took it.
    Unknown,
}

/// The person's words for one helper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Tell {
    pub client_id: String,
    pub helper: String,
    pub text: String,
    /// The engine has the words; the helper's model has not been given them.
    #[serde(default)]
    pub held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<Box<super::origin::Shown>>,
}

impl SendState {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Read => "read",
            Self::NotSent => "not_sent",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Record {
    /// The [`VERSION`] it was written in.
    #[serde(default, serialize_with = "current")]
    pub version: u32,
    pub conversation: String,
    pub agent: String,
    pub cwd: PathBuf,
    /// The engine's own id of the session.
    pub session_id: Option<String>,
    /// The session exists on disk: a process resumes it instead of starting it.
    #[serde(default)]
    pub resumable: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub queue: Vec<Message>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub ledger: Vec<(String, SendState)>,
    /// The client id of the message whose turn runs.
    #[serde(default)]
    pub running: Option<String>,
    /// That message, until its turn ends: a crash before its line reached the thread must not lose the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sending: Option<Message>,
    /// Words given to a helper that the engine has not answered for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tells: Vec<Tell>,
    /// What held the engine's process to its mode when it started ([`super::adapter::Adapter::mode_args`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_to: Vec<String>,
    /// The engine process, so a later hostd can end one that outlived this one.
    #[serde(default)]
    pub pid: Option<u32>,
    /// A terminal owns the session (`chat_release`).
    #[serde(default)]
    pub released: bool,
    /// How many items of the engine's own history the events already hold (what a terminal adds comes after them).
    #[serde(default)]
    pub imported: usize,
    /// The sessions of other engines this chat went through, as (agent, session id).
    #[serde(default)]
    pub previous: Vec<(String, String)>,
    /// What the next message carries to a new engine: the conversation so far.
    #[serde(default)]
    pub carry: Option<String>,
    /// The first line of the first message: what a list of chats calls this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What the person has typed and not sent.
    #[serde(default)]
    pub draft: Option<Message>,
    /// The questions asked beside the turn, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asides: Vec<Aside>,
    #[serde(default)]
    pub updated_ms: u64,
    /// The end of the last thing the engine said, for lists that must not read the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The name, look and instructions the person gave this agent (`chat_profile`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<super::profile::Profile>,
    /// This chat is another agent's helper (`chat_delegate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<super::delegate::Delegation>,
    /// An agent opened it: what it was given chose nothing for the person.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
    /// What a later build of the same version wrote and this one does not know.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The first line that says something, cut to what a list shows. A linked file alone on its line (`@/path`,
/// `@"/a path"`, as the desktop writes one) is said by its name.
pub(super) fn title_of(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let file = line.strip_prefix("@\"").and_then(|l| l.strip_suffix('"'));
    let file = file.or_else(|| {
        line.strip_prefix('@')
            .filter(|l| !l.contains(char::is_whitespace))
    });
    let windows = |f: &str| f.as_bytes().get(1) == Some(&b':');
    let name = file
        .filter(|f| f.starts_with(['/', '\\']) || windows(f))
        .and_then(|f| f.rsplit(['/', '\\']).next())
        .filter(|name| !name.is_empty());
    Some(name.unwrap_or(line).chars().take(80).collect())
}

impl Record {
    pub(crate) fn state_of(&self, client_id: &str) -> Option<SendState> {
        self.ledger
            .iter()
            .rev()
            .find(|(id, _)| id == client_id)
            .map(|(_, s)| *s)
    }

    pub(crate) fn mark(&mut self, client_id: &str, state: SendState) {
        if let Some(entry) = self.ledger.iter_mut().rev().find(|(id, _)| id == client_id) {
            entry.1 = state;
            return;
        }
        if self.ledger.len() >= LEDGER {
            self.ledger.remove(0);
        }
        self.ledger.push((client_id.into(), state));
    }
}

pub(crate) fn root(hostd: &Path) -> PathBuf {
    hostd.join("chat")
}

/// The folder of a conversation. `None` for an id hostd did not mint: it is the client's word.
pub(crate) fn dir(hostd: &Path, conversation: &str) -> Option<PathBuf> {
    let ours = !conversation.is_empty()
        && conversation
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-');
    ours.then(|| root(hostd).join(conversation))
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    // Windows: a folder has no mode bits and cannot be opened as a file; its ACL is the user's.
    #[cfg(unix)]
    atlas_core::sys::set_file_mode(&std::fs::File::open(path)?, 0o700)?;
    Ok(())
}

pub(crate) fn save(hostd: &Path, record: &Record) -> std::io::Result<()> {
    let Some(dir) = dir(hostd, &record.conversation) else {
        return Ok(());
    };
    private_dir(&dir)?;
    let data = serde_json::to_vec(record)?;
    atlas_core::fs::write_atomic(
        &dir.join("record.json"),
        &data,
        atlas_core::fs::Mode::OwnerOnly,
    )
}

/// Why a chat cannot be read. A record that is there is never treated as absent, nor written over.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Unreadable {
    Absent,
    /// Written by a build with a later [`VERSION`].
    Newer(u64),
    Damaged(String),
}

impl Unreadable {
    /// The code a client says it by.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Newer(_) => super::error::RECORD_NEWER,
            _ => super::error::RECORD_UNREADABLE,
        }
    }
}

pub(crate) fn read(hostd: &Path, conversation: &str) -> Result<Record, Unreadable> {
    let path = dir(hostd, conversation)
        .ok_or(Unreadable::Absent)?
        .join("record.json");
    let data = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Unreadable::Absent,
        _ => Unreadable::Damaged(e.to_string()),
    })?;
    #[derive(Deserialize)]
    struct Stamp {
        #[serde(default)]
        version: u64,
    }
    let damaged = |e: serde_json::Error| Unreadable::Damaged(e.to_string());
    let stamp: Stamp = serde_json::from_slice(&data).map_err(damaged)?;
    if stamp.version > u64::from(VERSION) {
        return Err(Unreadable::Newer(stamp.version));
    }
    serde_json::from_slice(&data).map_err(damaged)
}

pub(crate) fn load(hostd: &Path, conversation: &str) -> Option<Record> {
    read(hostd, conversation).ok()
}

/// The names of the folders that are conversations.
fn conversations(hostd: &Path) -> impl Iterator<Item = String> {
    let root = root(hostd);
    std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(move |name| root.join(name).join("record.json").exists())
}

pub(crate) fn all(hostd: &Path) -> Vec<Record> {
    conversations(hostd)
        .filter_map(|c| load(hostd, &c))
        .collect()
}

/// The chats that are there and cannot be read.
pub(crate) fn unreadable(hostd: &Path) -> Vec<(String, Unreadable)> {
    conversations(hostd)
        .filter_map(|c| match read(hostd, &c) {
            Ok(_) | Err(Unreadable::Absent) => None,
            Err(why) => Some((c, why)),
        })
        .collect()
}

/// No new chat fits.
pub(crate) fn full(hostd: &Path) -> bool {
    conversations(hostd).nth(CHATS_MAX - 1).is_some()
}

pub(crate) fn remove(hostd: &Path, conversation: &str) {
    if let Some(dir) = dir(hostd, conversation) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// An append-only file of lines, bounded.
pub(crate) struct Log {
    path: PathBuf,
    max: u64,
    file: Option<std::fs::File>,
    len: u64,
    /// Secrets are taken out of every line (`atlas_core::redact`).
    scrub: bool,
    /// Times the disk was written.
    #[cfg(all(test, unix))]
    pub(crate) writes: usize,
}

impl Log {
    pub(crate) fn events(dir: &Path) -> Self {
        Self::new(dir.join("events.jsonl"), EVENTS_MAX)
    }

    pub(crate) fn frames(dir: &Path) -> Self {
        Self {
            scrub: true,
            ..Self::new(dir.join("frames.jsonl"), FRAMES_MAX)
        }
    }

    fn new(path: PathBuf, max: u64) -> Self {
        Self {
            path,
            max,
            file: None,
            len: 0,
            scrub: false,
            #[cfg(all(test, unix))]
            writes: 0,
        }
    }

    fn open(&mut self) -> std::io::Result<&mut std::fs::File> {
        if self.file.is_none() {
            if let Some(parent) = self.path.parent() {
                private_dir(parent)?;
            }
            let mut file = atlas_core::sys::owner_only(
                std::fs::OpenOptions::new()
                    .create(true)
                    .read(true)
                    .append(true),
            )
            .open(&self.path)?;
            self.len = file.metadata()?.len();
            // A line cut by a crash is ended, so the next one stands alone.
            if self.len > 0 {
                let mut last = [0u8];
                file.seek(SeekFrom::End(-1))?;
                file.read_exact(&mut last)?;
                if last != *b"\n" {
                    file.write_all(b"\n")?;
                    self.len += 1;
                }
            }
            self.file = Some(file);
        }
        self.file
            .as_mut()
            .ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }

    /// `durable`: on the disk when this returns, not only handed to the OS.
    pub(crate) fn append(&mut self, line: &str, durable: bool) -> std::io::Result<()> {
        let done = self.try_append(line, durable);
        // What was half written is ended by the next open, so the next line stands alone.
        if done.is_err() {
            self.file = None;
        }
        done
    }

    fn try_append(&mut self, line: &str, durable: bool) -> std::io::Result<()> {
        if self.len > self.max {
            self.trim()?;
        }
        let mut whole = if self.scrub {
            atlas_core::redact::redact(line)
        } else {
            let mut whole = String::with_capacity(line.len() + 1);
            whole.push_str(line);
            whole
        };
        whole.push('\n');
        #[cfg(all(test, unix))]
        {
            self.writes += 1;
        }
        let file = self.open()?;
        file.write_all(whole.as_bytes())?;
        if durable {
            file.sync_data()?;
        }
        self.len += whole.len() as u64;
        Ok(())
    }

    /// All of `lines` or none, in one flushed write: the file is replaced by what it held and them.
    pub(crate) fn append_all(&mut self, lines: &[String]) -> std::io::Result<()> {
        self.file = None;
        let mut data = match std::fs::read(&self.path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        if data.last().is_some_and(|b| *b != b'\n') {
            data.push(b'\n');
        }
        for line in lines {
            data.extend_from_slice(line.as_bytes());
            data.push(b'\n');
        }
        self.replace(&data)
    }

    /// The file as `data`, its oldest lines dropped when it is past the bound.
    fn replace(&mut self, data: &[u8]) -> std::io::Result<()> {
        #[cfg(all(test, unix))]
        {
            self.writes += 1;
        }
        let mut from = 0;
        if data.len() as u64 > self.max {
            let half = data.len() - self.max as usize / 2;
            from = data[half..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(data.len(), |at| half + at + 1);
        }
        if let Some(parent) = self.path.parent() {
            private_dir(parent)?;
        }
        atlas_core::fs::write_atomic(&self.path, &data[from..], atlas_core::fs::Mode::OwnerOnly)
    }

    fn trim(&mut self) -> std::io::Result<()> {
        self.file = None;
        let data = std::fs::read(&self.path)?;
        self.replace(&data)
    }

    pub(crate) fn read(&self) -> String {
        String::from_utf8_lossy(&std::fs::read(&self.path).unwrap_or_default()).into_owned()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_title_never_is_the_path_of_a_linked_file() {
        let title = |t: &str| title_of(t).unwrap();
        assert_eq!(
            title("\n@\"/Users/ana/Doc umentos/plano final.pdf\"\n@/a/b.ts"),
            "plano final.pdf"
        );
        assert_eq!(title("@C:\\Users\\ana\\x.md"), "x.md");
        for words in [
            "@src/cart.ts",
            "@/etc/hosts is wrong",
            "@session:a-12345678",
            "Fix it",
        ] {
            assert_eq!(title(words), words);
        }
    }

    /// Run alone in a process of its own: the limit is the process's.
    #[test]
    #[ignore = "the child of the test below"]
    fn child_appends_past_a_file_size_limit() {
        let Some(dir) = std::env::var_os("CHAT_LOG_DIR") else {
            return;
        };
        let limit = |bytes| libc::rlimit {
            rlim_cur: bytes,
            rlim_max: libc::RLIM_INFINITY,
        };
        // SAFETY: plain values; the ignored signal makes the write fail instead of ending the process.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            libc::setrlimit(libc::RLIMIT_FSIZE, &limit(30));
        }
        let mut log = Log::events(Path::new(&dir));
        log.append(r#"{"seq":1}"#, false).unwrap();
        log.append(r#"{"seq":2,"text":"longer than what fits"}"#, false)
            .unwrap_err();
        // SAFETY: as above.
        unsafe {
            libc::setrlimit(libc::RLIMIT_FSIZE, &limit(libc::RLIM_INFINITY));
        }
        log.append(r#"{"seq":3}"#, false).unwrap();
    }

    #[test]
    fn a_line_half_written_loses_nothing_that_comes_after() {
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "chat::record::tests::child_appends_past_a_file_size_limit",
                "--ignored",
            ])
            .env("CHAT_LOG_DIR", dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        let text = Log::events(dir.path()).read();
        let whole: Vec<u64> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok()?["seq"].as_u64())
            .collect();
        assert_eq!(whole, [1, 3], "{text}");
    }
}
