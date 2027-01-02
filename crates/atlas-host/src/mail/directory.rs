//! The live agent sessions of this computer: terminals whose hooks report, and project chats. Each has a name,
//! `<worktree>/<engine>`, given when it is first seen, kept until it ends and not given to another session that day.

use std::path::Path;

use atlas_core::heavy::now_ms;
use serde_json::{Value, json};

use super::crewmates;
use super::store::{Named, Store};
use super::who::{self, Agent};
use crate::agents::State;
use crate::server::Hub;

/// A chat nobody touched for this long is not listed.
const CHAT_LISTED_MS: u64 = 24 * 3_600_000;
const DAY_MS: u64 = 24 * 3_600_000;

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub name: String,
    pub key: String,
    pub engine: String,
    pub worktree: String,
    pub cwd: String,
    /// `idle`, `working`, `waiting` (for a person) or `unknown`.
    pub state: &'static str,
    /// What it does now, in its own words.
    pub now: String,
    /// Of one that waits: for an `approval` or a `question`.
    pub needs: Option<&'static str>,
    /// What it may do without asking: 0 asks, 1 edits, 2 everything.
    pub level: u8,
    pub pane: Option<String>,
    pub pty: Option<String>,
    pub conversation: Option<String>,
    /// Its terminal's line holds something a person typed and did not send.
    pub draft: bool,
    /// The crewmate it is; none for an agent of this computer's person.
    pub crewmate: Option<String>,
    /// The session's title, and since when it is in its state (ms): what a crewmate is told in place of `now`.
    pub title: String,
    pub since: u64,
    /// Where it lives when that is not here.
    pub far: Option<Box<Far>>,
}

/// An entry of another side of `my_work`: the person's computer on a server, or a server's crewmate on their computer.
#[derive(Clone, Debug)]
pub(crate) struct Far {
    /// The computer's or server's name.
    pub computer: String,
    pub keys: Vec<String>,
    pub files: Vec<String>,
    pub off_since: Option<u64>,
}

impl Row {
    /// What the app opens to show it: the terminal or the chat.
    pub(crate) fn tab(&self) -> Option<String> {
        self.pty.clone().or_else(|| self.conversation.clone())
    }

    /// What it is as a member of a channel.
    pub(crate) fn item(&self) -> String {
        match &self.crewmate {
            Some(id) => format!("crewmate:local/{id}"),
            None => self.key.clone(),
        }
    }

    pub(crate) fn wire(&self, computer: &str, you: bool) -> Value {
        let kind = if self.crewmate.is_some() {
            "crewmate"
        } else {
            "agent"
        };
        let mut row = json!({"name": self.name, "kind": kind, "engine": self.engine, "worktree": self.worktree,
            "cwd": self.cwd, "state": self.state, "now": self.now, "tab": self.tab(), "item": self.item(),
            "computer": self.far.as_ref().map_or(computer, |f| f.computer.as_str()), "you": you});
        if let Some(needs) = self.needs {
            row["needs"] = needs.into();
        }
        // The main checkout, as a channel names its project; only this computer's folders are here to look at.
        if self.far.is_none() && !self.cwd.is_empty() {
            row["project"] = json!(crate::folders::project_of(self.cwd.as_ref()));
        }
        row
    }
}

/// How much a permission mode, as an engine names it, lets an agent do without asking.
fn level_of(mode: &str) -> u8 {
    match mode {
        "bypassPermissions" | "bypass" | "dontAsk" | "yolo" | "never" | "full-access"
        | "danger-full-access" => 2,
        "acceptEdits" | "auto" | "write" | "workspace-write" => 1,
        _ => 0,
    }
}

/// The level the arguments of an engine ask for, if they say one.
fn level_of_args(engine: &str, argv: &[String]) -> Option<u8> {
    let yolo = atlas_core::agents::get(engine).map_or(&[][..], |a| &a.yolo_args);
    if argv.iter().any(|a| yolo.contains(a) || a == "--yolo") {
        return Some(2);
    }
    argv.windows(2)
        .find(|w| matches!(w[0].as_str(), "--permission-mode" | "--approval-mode"))
        .map(|w| level_of(&w[1]))
}

/// omp's own setting when nothing else says: `tools.approvalMode`, whose default approves everything.
fn omp_level(home: &Path) -> u8 {
    let config = std::fs::read_to_string(home.join(".omp/agent/config.yml")).unwrap_or_default();
    config
        .lines()
        .find_map(|l| l.trim().strip_prefix("approvalMode:"))
        .map_or(2, |v| {
            level_of(
                v.split('#')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(['"', '\'']),
            )
        })
}

pub(crate) fn level(engine: &str, mode: Option<&str>, argv: &[String]) -> u8 {
    if let Some(mode) = mode {
        return level_of(mode);
    }
    level_of_args(engine, argv).unwrap_or_else(|| {
        if engine == "omp" {
            dirs::home_dir().map_or(0, |h| omp_level(&h))
        } else {
            0
        }
    })
}

/// The name of the checkout `cwd` is in, else of the folder.
fn worktree_of(cwd: &str) -> String {
    let path = Path::new(cwd);
    let root = crate::agents::place::checkout(path).unwrap_or_else(|| path.to_path_buf());
    root.file_name()
        .map(|n| atlas_core::agents::clean_name(&n.to_string_lossy()))
        .unwrap_or_else(|| "root".into())
}

pub(super) fn clip(s: &str) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    match line.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_string(),
    }
}

/// [`name_of`] for a session that works in `cwd`.
pub(crate) fn name_for(store: &mut Store, key: &str, cwd: &Path, engine: &str) -> (String, bool) {
    let worktree = worktree_of(&cwd.to_string_lossy());
    name_of(store, key, &worktree, engine)
}

/// `name` for `key` (made unique), or its default name again.
pub(crate) fn rename(
    store: &mut Store,
    key: &str,
    cwd: &Path,
    engine: &str,
    name: Option<&str>,
) -> String {
    let Some(name) = name else {
        store.names.remove(key);
        return name_for(store, key, cwd, engine).0;
    };
    let taken = |n: &str| {
        n == super::PERSON
            || store
                .names
                .iter()
                .any(|(k, held)| k != key && held.name == n)
    };
    let name = atlas_core::agents::clean_name(name);
    let name = std::iter::once(name.clone())
        .chain((2..).map(|i| format!("{name}-{i}")))
        .find(|n| !taken(n))
        .unwrap_or_else(|| name.clone());
    store.names.insert(
        key.to_string(),
        Named {
            name: name.clone(),
            ended_day: None,
            session: None,
        },
    );
    name
}

/// The name of `key`, given now if it has none.
fn name_of(store: &mut Store, key: &str, worktree: &str, engine: &str) -> (String, bool) {
    if let Some(n) = store.names.get(key)
        && n.ended_day.is_none()
    {
        return (n.name.clone(), false);
    }
    let base = format!("{worktree}/{engine}");
    let taken = |name: &str| store.names.values().any(|n| n.name == name);
    let name = std::iter::once(base.clone())
        .chain((2..).map(|i| format!("{base}-{i}")))
        .find(|n| !taken(n))
        .unwrap_or(base);
    // A session that ended leaves its name entry under another key, so a new one of the same pane starts fresh.
    if let Some(old) = store.names.remove(key) {
        store.names.insert(format!("{key}#{}", old.name), old);
    }
    store.names.insert(
        key.to_string(),
        Named {
            name: name.clone(),
            ended_day: None,
            session: None,
        },
    );
    (name, true)
}

struct Seen {
    key: String,
    engine: String,
    cwd: String,
    state: &'static str,
    now: String,
    needs: Option<&'static str>,
    level: u8,
    pane: Option<String>,
    pty: Option<String>,
    conversation: Option<String>,
    draft: bool,
    title: String,
    since: u64,
    session: Option<String>,
}

fn terminals(hub: &Hub, store: &Store, caller: Option<&Agent>) -> Vec<Seen> {
    let asking: Vec<String> = hub
        .agents
        .pending_approvals()
        .iter()
        .filter_map(|a| a["pane_key"].as_str().map(str::to_string))
        .collect();
    let modes = hub.mail.modes.lock().clone();
    let mut out = Vec::new();
    for s in hub.sessions_snapshot() {
        let Some(pane) = s.meta.scope.pane_key.clone() else {
            continue;
        };
        if s.exited().is_some()
            || crate::crew::pane::is_crewmate_pane(&pane)
            || hub.agents.ended(&pane)
        {
            continue;
        }
        let status = hub.agents.status_of(&pane);
        // The program in front and its arguments: it says what runs before any hook did, and how it was started.
        let front = s
            .foreground()
            .and_then(|(pid, _)| atlas_core::procs::args(pid as u32, &mut Vec::new()));
        // A status first; then an agent someone typed by hand that has not reported; then, without either (a hostd
        // that just started), what the name says, unless the terminal is back at its shell.
        let prefix = format!("pane:{pane}:");
        let engine = status
            .as_ref()
            .map(|st| st.agent.clone())
            .or_else(|| {
                front
                    .as_deref()
                    .and_then(who::engine_of_args)
                    .map(str::to_string)
            })
            .or_else(|| {
                if crate::close::at_shell_prompt(&s) {
                    return None;
                }
                store.names.iter().find_map(|(k, n)| {
                    let engine = k.strip_prefix(&prefix)?;
                    (n.ended_day.is_none() && !engine.contains('#')).then(|| engine.to_string())
                })
            })
            .or_else(|| {
                caller
                    .filter(|a| a.pty.as_deref() == Some(&s.id))
                    .and_then(|a| a.key.strip_prefix(&prefix).map(str::to_string))
            });
        let Some(engine) = engine else { continue };
        let cwd = status
            .as_ref()
            .and_then(|st| st.work_dir.clone().or_else(|| st.cwd.clone()))
            .unwrap_or_else(|| s.meta.cwd.clone());
        let state = match status.as_ref().map(|st| st.state) {
            _ if asking.contains(&pane) => "waiting",
            Some(State::Idle | State::Done) => "idle",
            Some(State::Working) => "working",
            Some(State::Blocked | State::Waiting) => "waiting",
            None => "unknown",
        };
        let mut argv = s.meta.argv.clone();
        argv.extend(front.into_iter().flatten());
        out.push(Seen {
            needs: asking.contains(&pane).then_some("approval"),
            key: who::pane_key(&pane, &engine),
            level: level(&engine, modes.get(&pane).map(String::as_str), &argv),
            engine,
            cwd,
            state,
            now: status
                .as_ref()
                .and_then(|st| st.title.as_deref().or(st.prompt.as_deref()))
                .map(clip)
                .unwrap_or_default(),
            title: status
                .as_ref()
                .and_then(|st| st.title.as_deref())
                .map(clip)
                .unwrap_or_default(),
            since: status.as_ref().map_or(0, |st| st.state_started_at),
            session: status.and_then(|st| st.session_id),
            pane: Some(pane),
            pty: Some(s.id.clone()),
            draft: s.has_draft(),
            conversation: None,
        });
    }
    out
}

fn chats(hub: &Hub, caller: Option<&Agent>) -> Vec<Seen> {
    let since = now_ms().saturating_sub(CHAT_LISTED_MS);
    crate::chat::known(hub, since)
        .into_iter()
        .filter(|c| !c.released)
        .map(|c| seen_chat(c, caller))
        .collect()
}

fn seen_chat(c: crate::chat::Facts, caller: Option<&Agent>) -> Seen {
    let key = who::chat_key(&c.conversation);
    let calling = caller.is_some_and(|a| a.key == key);
    Seen {
        level: level(&c.agent, c.mode.as_deref(), &[]),
        key,
        engine: c.agent,
        cwd: c.cwd.to_string_lossy().into_owned(),
        needs: c.needs,
        state: if c.needs.is_some() {
            "waiting"
        } else if c.running || calling {
            "working"
        } else {
            "idle"
        },
        now: String::new(),
        pane: None,
        pty: None,
        draft: false,
        conversation: Some(c.conversation),
        title: String::new(),
        since: 0,
        session: None,
    }
}

fn row_of(s: Seen, name: String, worktree: String) -> Row {
    Row {
        name,
        key: s.key,
        engine: s.engine,
        worktree,
        cwd: s.cwd,
        state: s.state,
        now: s.now,
        needs: s.needs,
        level: s.level,
        pane: s.pane,
        pty: s.pty,
        conversation: s.conversation,
        draft: s.draft,
        crewmate: None,
        title: s.title,
        since: s.since,
        far: None,
    }
}

/// The chat `conversation` as a row, listed or not; `None` when there is none.
pub(crate) fn chat_row(hub: &Hub, store: &mut Store, conversation: &str) -> Option<Row> {
    let seen = seen_chat(crate::chat::facts(hub, conversation, None)?, None);
    let worktree = worktree_of(&seen.cwd);
    let (name, _) = name_of(store, &seen.key, &worktree, &seen.engine);
    Some(row_of(seen, name, worktree))
}

/// The chat `who` names when it is left out of the list: one nobody used in a day.
pub(crate) fn unlisted_chat(hub: &Hub, store: &mut Store, who: &str) -> Option<Row> {
    let conversation = store
        .names
        .iter()
        .filter(|(_, n)| n.name == who && n.ended_day.is_none())
        .find_map(|(k, _)| k.strip_prefix("chat:"))
        .map(str::to_string)?;
    crate::chat::facts(hub, &conversation, None).filter(|c| !c.released)?;
    chat_row(hub, store, &conversation)
}

/// End the names of sessions that are gone and forget those that ended before today.
fn retire(hub: &Hub, store: &mut Store, live: &[Seen]) -> bool {
    // Terminals the keeper still holds are not gone.
    if hub
        .keeper_missing
        .load(std::sync::atomic::Ordering::Relaxed)
        > 0
    {
        return false;
    }
    let today = now_ms() / DAY_MS;
    let mut changed = false;
    let panes: Vec<String> = hub
        .sessions_snapshot()
        .iter()
        .filter(|s| s.exited().is_none())
        .filter_map(|s| s.meta.scope.pane_key.clone())
        .filter(|p| !hub.agents.ended(p))
        .collect();
    for (key, n) in &mut store.names {
        if n.ended_day.is_some() || live.iter().any(|s| &s.key == key) {
            continue;
        }
        let gone = if let Some(rest) = key.strip_prefix("pane:") {
            // The same pane with another engine in it is another session.
            rest.rsplit_once(':').is_none_or(|(pane, _)| {
                !panes.iter().any(|p| p == pane)
                    || live.iter().any(|s| s.pane.as_deref() == Some(pane))
            })
        } else {
            key.strip_prefix("chat:")
                .is_some_and(|c| !crate::chat::exists(hub, c))
        };
        if gone {
            n.ended_day = Some(today);
            changed = true;
        }
    }
    let before = store.names.len();
    store
        .names
        .retain(|_, n| n.ended_day.is_none_or(|d| d >= today));
    changed || before != store.names.len()
}

/// The directory, in the order of names. `caller`: an agent that is calling is listed even before a hook of it.
pub(crate) fn rows(hub: &Hub, store: &mut Store, caller: Option<&Agent>) -> Vec<Row> {
    let mut seen = terminals(hub, store, caller);
    seen.extend(chats(hub, caller));
    let mut changed = retire(hub, store, &seen);
    // A stable order, so two sessions seen at once are always numbered the same way.
    seen.sort_by(|a, b| a.key.cmp(&b.key));
    let mut out: Vec<Row> = seen
        .into_iter()
        .map(|s| {
            let worktree = worktree_of(&s.cwd);
            let (name, new) = name_of(store, &s.key, &worktree, &s.engine);
            changed |= new;
            if let (Some(session), Some(n)) = (s.session.clone(), store.names.get_mut(&s.key))
                && n.session.as_ref() != Some(&session)
            {
                n.session = Some(session);
                changed = true;
            }
            row_of(s, name, worktree)
        })
        .collect();
    if changed {
        store.save_names();
    }
    out.extend(crewmates::rows(hub));
    out.extend(super::far::rows(hub));
    out.extend(super::publish::rows(hub));
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The command that takes an ended session up again.
pub(crate) fn resume(_hub: &Hub, key: &str, named: &Named) -> String {
    let key = key.split('#').next().unwrap_or(key);
    if let Some(conversation) = key.strip_prefix("chat:") {
        return format!("atlas chat open {conversation}");
    }
    let engine = key.rsplit(':').next().unwrap_or("");
    match (atlas_core::agents::get(engine), &named.session) {
        (Some(a), Some(session)) if !a.resume.is_empty() => std::iter::once(a.bin.clone())
            .chain(a.resume.iter().map(|t| t.replace("{session}", session)))
            .collect::<Vec<_>>()
            .join(" "),
        _ => "atlas agent ls".into(),
    }
}

/// What the agent of `row` said last.
pub(crate) fn last_words(hub: &std::sync::Arc<Hub>, row: &Row) -> Option<String> {
    if let Some(pane) = &row.pane {
        return hub.agents.status_of(pane)?.last_message;
    }
    crate::chat::last_words(hub, row.conversation.as_deref()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_mode_or_a_flag_says_how_much_an_agent_may_do_without_asking() {
        assert_eq!(level("claude", Some("bypassPermissions"), &[]), 2);
        assert_eq!(level("claude", Some("acceptEdits"), &[]), 1);
        assert_eq!(
            level(
                "claude",
                Some("plan"),
                &args(&["--dangerously-skip-permissions"])
            ),
            0
        );
        assert_eq!(
            level(
                "claude",
                None,
                &args(&["claude", "--dangerously-skip-permissions"])
            ),
            2
        );
        assert_eq!(level("codex", None, &args(&["codex"])), 0);
        assert_eq!(
            level(
                "omp",
                None,
                &args(&["omp", "--approval-mode", "always-ask"])
            ),
            0
        );
    }

    #[test]
    fn omp_approves_everything_unless_its_config_says_otherwise() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(omp_level(home.path()), 2);
        let dir = home.path().join(".omp/agent");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.yml"),
            "tools:\n  approvalMode: write # safe\n",
        )
        .unwrap();
        assert_eq!(omp_level(home.path()), 1);
    }

    #[test]
    fn a_name_is_never_given_twice_while_its_day_lasts() {
        let mut store = Store::default();
        assert_eq!(
            name_of(&mut store, "pane:a:claude", "wt", "claude").0,
            "wt/claude"
        );
        assert_eq!(
            name_of(&mut store, "pane:b:claude", "wt", "claude").0,
            "wt/claude-2"
        );
        // The same session keeps it, even when it moves to another worktree.
        assert_eq!(
            name_of(&mut store, "pane:a:claude", "other", "claude").0,
            "wt/claude"
        );
        store.names.get_mut("pane:a:claude").unwrap().ended_day = Some(now_ms() / DAY_MS);
        assert_eq!(
            name_of(&mut store, "pane:a:claude", "wt", "claude").0,
            "wt/claude-3"
        );
    }
}
