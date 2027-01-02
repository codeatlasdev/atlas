//! What the mail keeps on disk, in `<hostd dir>/mail`: one file per message (`m-<id>.json`), the names given to live
//! agents (`names.json`) and the quiet switch (`quiet.json`). Every write replaces its file, so a hostd that dies or is
//! replaced loses nothing it answered for.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use atlas_core::fs::{Mode, write_atomic};
use serde::{Deserialize, Serialize};

/// How long a message that ended is kept.
/// The most ended messages kept, whatever their age.
const ENDED_MAX: usize = 2000;
const KEEP_MS: u64 = 7 * 24 * 3_600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    Waiting,
    Delivered,
    Read,
    Answered,
    Refused,
    Expired,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    #[default]
    Say,
    Ask,
}

/// One end of a message. `key`: the session it is bound to (`pane:<pane>:<engine>` or `chat:<conversation>`); `None`
/// for the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Party {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl Party {
    pub(crate) fn person() -> Self {
        Self {
            name: super::PERSON.into(),
            key: None,
        }
    }

    pub(crate) fn is_person(&self) -> bool {
        self.key.is_none() && self.name == super::PERSON
    }

    /// The person, writing from the other side of `my_work` (their computer, or their server).
    pub(crate) fn is_far_person(&self) -> bool {
        self.key.as_deref().is_some_and(|k| {
            (k.starts_with("mywork:") || k.starts_with("server:")) && k.ends_with(":person")
        })
    }

    /// The same end: the session when both have one, else the name.
    pub(crate) fn is(&self, other: &Party) -> bool {
        match (&self.key, &other.key) {
            (Some(a), Some(b)) => a == b,
            _ => self.name == other.name,
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Message {
    pub id: String,
    /// The channel it carries (`crate::channels`): shown there, not in the list of messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    pub from: Party,
    pub to: Party,
    #[serde(default)]
    pub kind: Kind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    pub sent_at: u64,
    pub expires_at: u64,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What its sender could do without asking when it was written: the receiver is checked against it again when the
    /// message is handed over. None for the person's, an answer to a question and what a crewmate only looks at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// Not delivered before this: a runaway is slowed ([`super::send::held_ms`]). 0: at once.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_before: u64,
    /// The line that says mail waits was typed for it.
    #[serde(default)]
    pub nudged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<u64>,
    /// How often a chat engine did not take it.
    #[serde(default)]
    pub tries: u8,
    /// The task a crewmate was given for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Its sender may do less than the crewmate: the task it makes only looks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

impl Message {
    pub(crate) fn open(&self) -> bool {
        matches!(self.state, State::Waiting | State::Delivered)
    }
}

/// The name a session was given.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Named {
    pub name: String,
    /// The day (since the epoch) the session ended: its name is free again the next day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_day: Option<u64>,
    /// The engine's own session id, to say how to resume an ended one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Store {
    dir: PathBuf,
    pub messages: BTreeMap<String, Message>,
    /// Session key to name.
    pub names: HashMap<String, Named>,
    pub quiet: bool,
    /// The projects whose crewmates do not see the person's agents (`atlas agent crew off`).
    pub crew_hidden: std::collections::BTreeSet<String>,
    /// `<server>|<project>`: the projects one crew server is not told of.
    crew_off: std::collections::BTreeSet<String>,
}

impl Store {
    pub(crate) fn load(hostd: &Path, now: u64) -> Self {
        let dir = hostd.join("mail");
        let mut messages = BTreeMap::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let file = entry.file_name();
            if !file.to_string_lossy().starts_with("m-") {
                continue;
            }
            let Some(m) = std::fs::read(entry.path())
                .ok()
                .and_then(|b| serde_json::from_slice::<Message>(&b).ok())
            else {
                continue;
            };
            if !m.open() && now.saturating_sub(m.sent_at) > KEEP_MS {
                let _ = std::fs::remove_file(entry.path());
                continue;
            }
            messages.insert(m.id.clone(), m);
        }
        let names = std::fs::read(dir.join("names.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let quiet = dir.join("quiet.json").exists();
        let crew_hidden = std::fs::read(dir.join("crew-hidden.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let crew_off = std::fs::read(dir.join("crew-off-servers.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            crew_off,
            dir,
            messages,
            names,
            quiet,
            crew_hidden,
        }
    }

    /// Forget the ended messages that are old, and the oldest past [`ENDED_MAX`]: agents talk with no limit.
    pub(crate) fn prune(&mut self, now: u64) {
        let mut ended: Vec<(u64, String)> = self
            .messages
            .values()
            .filter(|m| !m.open())
            .map(|m| (m.sent_at, m.id.clone()))
            .collect();
        ended.sort_unstable();
        let over = ended.len().saturating_sub(ENDED_MAX);
        for (i, (sent_at, id)) in ended.into_iter().enumerate() {
            if i < over || now.saturating_sub(sent_at) > KEEP_MS {
                self.messages.remove(&id);
                let _ = std::fs::remove_file(self.dir.join(format!("m-{id}.json")));
            }
        }
    }

    fn write(&self, file: &str, value: &impl Serialize) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        write_atomic(
            &self.dir.join(file),
            &serde_json::to_vec(value)?,
            Mode::OwnerOnly,
        )
    }

    /// Keep `m`, on disk before it is answered for.
    pub(crate) fn put(&mut self, m: Message) -> std::io::Result<()> {
        self.write(&format!("m-{}.json", m.id), &m)?;
        self.messages.insert(m.id.clone(), m);
        Ok(())
    }

    pub(crate) fn save_names(&self) {
        // A name that cannot be written is given again after a restart: nothing is lost.
        let _ = self.write("names.json", &self.names);
    }

    pub(crate) fn set_crew_sees(&mut self, projects: &[String], on: bool) -> std::io::Result<()> {
        let mut hidden = self.crew_hidden.clone();
        for project in projects {
            if on {
                hidden.remove(project);
            } else {
                hidden.insert(project.clone());
            }
        }
        self.write("crew-hidden.json", &hidden)?;
        self.crew_hidden = hidden;
        Ok(())
    }

    pub(crate) fn off_at(&self, server: &str, project: &str) -> bool {
        self.crew_off.contains(&format!("{server}|{project}"))
    }

    pub(crate) fn set_crew_sees_at(
        &mut self,
        server: &str,
        projects: &[String],
        on: bool,
    ) -> std::io::Result<()> {
        let mut off = self.crew_off.clone();
        for project in projects {
            let entry = format!("{server}|{project}");
            if on {
                off.remove(&entry);
            } else {
                off.insert(entry);
            }
        }
        self.write("crew-off-servers.json", &off)?;
        self.crew_off = off;
        Ok(())
    }

    pub(crate) fn set_quiet(&mut self, on: bool, by: &str) -> std::io::Result<()> {
        if on {
            self.write("quiet.json", &serde_json::json!({ "by": by }))?;
        } else if let Err(e) = std::fs::remove_file(self.dir.join("quiet.json"))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e);
        }
        self.quiet = on;
        Ok(())
    }
}
