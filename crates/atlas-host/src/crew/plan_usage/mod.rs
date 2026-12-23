//! How much of each engine plan is used (#1267): the 5-hour and weekly windows of every engine account the crew runs on.
//!
//! hostd asks the engine ([`read`]) every [`EVERY`] while a crewmate that runs on the account works, after a limit error,
//! and when a client asks, never more than once a minute ([`MIN_GAP`]). What it read is kept in `<hostd dir>/plan-usage.json`,
//! so a restart forgets nothing, and pushed (`crew_plan_usage`) when it moves by [`MOVE`] points. A number is only ever what
//! an engine said: an engine that cannot say is `not_available`, a read that failed keeps the last value as `stale`.
//!
//! The reading also ends a limit hold at the right time (`engine_accounts`): an account the engine refused without saying
//! until when is held until the reset of its used-up window. It reports once per window when an account passes
//! [`ALERT_PCT`], and, when the owner set `plan_hold_pct`, automations do not start above that ([`holds_automations`]).

pub(crate) mod read;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::Weak;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use self::read::{Miss, Reading, Reason, Window};
use super::engine_accounts::{DEFAULT, Hold, Kind, pick};
use super::engine_login::{self, Engine, find};
use super::store::Crewmate;
use crate::server::Hub;

/// How often a running crew's accounts are read.
#[cfg(any(unix, not(test)))]
const EVERY: u64 = 5 * 60;
/// An account is never asked more often than this.
const MIN_GAP: u64 = 60;
/// A value older than this is `stale`.
pub(crate) const STALE_AFTER: u64 = 15 * 60;
/// Points a window moves before clients are told.
const MOVE: u32 = 3;
/// The share of a window that is reported once.
const ALERT_PCT: u32 = 90;
/// A window at this share is the one that is used up.
const FULL_PCT: u32 = 99;
/// Two reset times this close are the same window.
const SAME_RESET: u64 = 10 * 60;
/// How often the timer looks for work.
#[cfg(not(test))]
const TICK: Duration = Duration::from_secs(30);
/// The longest an engine may take to answer.
const ANSWER: Duration = Duration::from_secs(30);

/// One thing that has a plan: an engine's account, and on a server where crewmates run as their own users the crewmate
/// whose sign-in it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Key {
    pub engine: String,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crewmate: Option<String>,
}

impl Key {
    fn id(&self) -> String {
        match &self.crewmate {
            Some(c) => format!("{}/{}/{c}", self.engine, self.account),
            None => format!("{}/{}", self.engine, self.account),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Entry {
    #[serde(default)]
    windows: Vec<Window>,
    /// When `windows` were read; 0: never.
    #[serde(default)]
    read_at: u64,
    #[serde(default)]
    reason: Option<Reason>,
    /// When the engine was last asked.
    #[serde(skip)]
    asked: u64,
    /// What clients were last told.
    #[serde(skip)]
    pushed: Option<(Vec<Window>, Option<Reason>)>,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
    /// The windows already reported past [`ALERT_PCT`]: `<key>/<window>` to the reset of the window reported.
    #[serde(default)]
    told: BTreeMap<String, u64>,
}

/// The readings of a crew server.
pub(crate) struct Plans {
    path: PathBuf,
    state: Mutex<State>,
}

/// Whether `a` and `b` differ enough to tell a client.
fn moved(a: &[Window], b: &[Window]) -> bool {
    a.len() != b.len()
        || a.iter().zip(b).any(|(a, b)| {
            a.name != b.name
                || a.provider != b.provider
                || a.used_pct.abs_diff(b.used_pct) >= MOVE
                || a.resets_at.unwrap_or(0).abs_diff(b.resets_at.unwrap_or(0)) > SAME_RESET
        })
}

impl Plans {
    pub(crate) fn new(dir: &Path) -> Self {
        let path = dir.join("plan-usage.json");
        // tree-access: hostd's own file under the hostd dir
        let state = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            state: Mutex::new(state),
        }
    }

    fn save(&self, state: &State) {
        let done = serde_json::to_vec(state)
            .map_err(std::io::Error::other)
            .and_then(|data| crate::paths::write_private(&self.path, &data));
        if let Err(e) = done {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot keep the plan readings: {e}");
        }
    }

    /// Take the turn to ask about `key`: `false` when it was asked less than `gap` seconds ago.
    pub(crate) fn claim(&self, key: &Key, now: u64, gap: u64) -> bool {
        let mut st = self.state.lock();
        let e = st.entries.entry(key.id()).or_default();
        if e.asked != 0 && now < e.asked + gap {
            return false;
        }
        e.asked = now;
        true
    }

    /// Keep what a read of `key` gave. `true` when clients should be told.
    pub(crate) fn record(&self, key: &Key, now: u64, reading: Reading) -> bool {
        let mut st = self.state.lock();
        let e = st.entries.entry(key.id()).or_default();
        match reading {
            Ok(windows) => {
                e.windows = windows;
                e.read_at = now;
                e.reason = None;
            }
            Err(Miss { reason, why }) => {
                // i18n-ignore: log
                eprintln!("atlas crew: plan usage of {} not read: {why}", key.id());
                e.reason = Some(reason);
                // Only a read that may work next time leaves the last value standing.
                if reason != Reason::Failed {
                    e.windows.clear();
                    e.read_at = 0;
                }
            }
        }
        let tell = e
            .pushed
            .as_ref()
            .is_none_or(|(w, r)| *r != e.reason || moved(w, &e.windows));
        if tell {
            e.pushed = Some((e.windows.clone(), e.reason));
        }
        self.save(&st);
        tell
    }

    fn windows(&self, key: &Key) -> Vec<Window> {
        self.state
            .lock()
            .entries
            .get(&key.id())
            .map(|e| e.windows.clone())
            .unwrap_or_default()
    }

    /// One reading as clients see it.
    pub(crate) fn row(&self, key: &Key, label: &str, crewmates: &[String], now: u64) -> Value {
        let e = self
            .state
            .lock()
            .entries
            .get(&key.id())
            .cloned()
            .unwrap_or_default();
        let outdated = now > e.read_at + STALE_AFTER
            || e.windows
                .iter()
                .any(|w| w.resets_at.is_some_and(|r| r <= now));
        let state = if e.windows.is_empty() {
            "not_available"
        } else if e.reason.is_some() || outdated {
            "stale"
        } else {
            "ok"
        };
        let mut row = json!({
            "engine": key.engine,
            "account": key.account,
            "label": label,
            "state": state,
            "windows": e.windows,
            "crewmates": crewmates,
        });
        if let Some(c) = &key.crewmate {
            row["crewmate"] = json!(c);
        }
        if let Some(r) = e.reason {
            row["reason"] = json!(r);
        }
        if e.read_at != 0 {
            row["read_at"] = json!(e.read_at);
        }
        row
    }

    /// The windows of `key` at [`ALERT_PCT`] or more that were not reported yet, marked reported.
    pub(crate) fn crossed(&self, key: &Key, windows: &[Window], now: u64) -> Vec<Window> {
        let mut st = self.state.lock();
        let mut new = vec![];
        for w in windows.iter().filter(|w| w.used_pct >= ALERT_PCT) {
            let at = format!(
                "{}/{}/{}",
                key.id(),
                w.provider.as_deref().unwrap_or_default(),
                w.name
            );
            // A window with no reset is told again after its own length.
            let reset = w.resets_at.unwrap_or(now + w.window_mins * 60);
            let told = st.told.get(&at).is_some_and(|r| match w.resets_at {
                Some(_) => r.abs_diff(reset) <= SAME_RESET,
                None => now < *r,
            });
            if !told {
                st.told.insert(at, reset);
                new.push(w.clone());
            }
        }
        if !new.is_empty() {
            self.save(&st);
        }
        new
    }

    /// When the used-up window of `key` ends: the latest reset among those that are full.
    fn full_until(&self, key: &Key, now: u64) -> Option<u64> {
        self.windows(key)
            .iter()
            .filter(|w| w.used_pct >= FULL_PCT)
            .filter_map(|w| w.resets_at)
            .filter(|r| *r > now)
            .max()
    }

    /// Whether a window of `key` that has not reset is above `pct`.
    fn above(&self, key: &Key, pct: u32, now: u64) -> bool {
        self.windows(key)
            .iter()
            .any(|w| w.used_pct > pct && w.resets_at.is_none_or(|r| r > now))
    }
}

/// A plan the crew runs on, with the crewmates whose next task runs on it.
struct Target {
    key: Key,
    label: String,
    crewmates: Vec<String>,
    /// Every crewmate that may run on it: the account is read while one of them works.
    may: Vec<String>,
}

/// The keys `c` may run on, in the order it tries them; empty for an engine that is no CLI of a plan, and for a crewmate
/// that brings credentials of its own.
fn keys_of(hub: &Hub, c: &Crewmate) -> Vec<Key> {
    let Some(kind) = c.engine.as_ref().map(|e| e.kind.as_str()) else {
        return vec![];
    };
    let env = super::runner::prompt::load_agent_env(&hub.dir, &c.agent);
    if find(kind).is_none() || engine_login::brings_credentials(hub, c, kind, &env) {
        return vec![];
    }
    let crewmate = hub.crew.store.isolation().map(|_| c.id.clone());
    let ids = pick::pool(hub, c).map_or_else(|| vec![DEFAULT.to_string()], |p| p.ids);
    ids.into_iter()
        .map(|account| Key {
            engine: kind.to_string(),
            account,
            crewmate: crewmate.clone(),
        })
        .collect()
}

fn targets(hub: &Hub) -> Vec<Target> {
    let now = crate::crew::budget::now();
    let mut all: BTreeMap<Key, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for c in hub.crew.store.list_crewmates() {
        let keys = keys_of(hub, &c);
        let next = keys
            .iter()
            .position(|k| {
                hub.crew
                    .engine_accounts
                    .hold_of(&k.engine, &k.account, now)
                    .is_none()
            })
            .unwrap_or(0);
        for (i, key) in keys.into_iter().enumerate() {
            let at = all.entry(key).or_default();
            if i == next {
                at.0.push(c.id.clone());
            }
            at.1.push(c.id.clone());
        }
    }
    // An account no crewmate uses yet is shown too, where one sign-in serves the server.
    if hub.crew.store.isolation().is_none() {
        for e in engine_login::ENGINES
            .iter()
            .filter(|e| e.accounts.is_some())
        {
            for a in hub.crew.engine_accounts.list(e.id) {
                all.entry(Key {
                    engine: e.id.to_string(),
                    account: a.id,
                    crewmate: None,
                })
                .or_default();
            }
        }
    }
    all.into_iter()
        .map(|(key, (crewmates, may))| Target {
            label: pick::label_of(hub, &key.account),
            key,
            crewmates,
            may,
        })
        .collect()
}

/// Ask the engine of `key`.
async fn ask(hub: &Hub, key: &Key) -> Reading {
    let fail = |reason, why: String| Err(Miss { reason, why });
    let Some(e) = find(&key.engine) else {
        return fail(Reason::Unsupported, format!("{} is no engine", key.engine));
    };
    let account = hub
        .crew
        .engine_accounts
        .get(&key.account)
        .filter(|a| a.engine == key.engine);
    if account.as_ref().is_some_and(|a| a.kind == Kind::ApiKey) {
        return fail(Reason::NoPlan, "an API key has no plan window".into());
    }
    let Some((args, input)) = read::request(e.id) else {
        return fail(
            Reason::Unsupported,
            format!("{} has no readable source", e.id),
        );
    };
    let out = tokio::time::timeout(ANSWER, run(hub, e, key, account.as_ref(), args, &input)).await;
    match out {
        Ok(Ok(out)) => read::parse(e.id, &out),
        Ok(Err(miss)) => Err(miss),
        Err(_) => fail(Reason::Failed, format!("{} did not answer in time", e.id)),
    }
}

/// Run the engine's usage command as whoever is signed in for `key`, and collect its output up to the answer.
async fn run(
    hub: &Hub,
    e: &'static Engine,
    key: &Key,
    account: Option<&super::engine_accounts::Account>,
    args: &[&str],
    input: &str,
) -> Result<String, Miss> {
    use super::engine::{codex_home, launch};
    let failed = |why: String| Miss {
        reason: Reason::Failed,
        why,
    };
    let ctx = key
        .crewmate
        .as_deref()
        .map(|c| super::runner::isolation::Ctx::of(hub, c));
    let iso = ctx.as_ref().and_then(|c| c.isolated());
    let env = match account {
        Some(a) => hub
            .crew
            .engine_accounts
            .env_for(e, a, iso)
            .map_err(failed)?,
        None => vec![],
    };
    let mut cmd;
    let exec;
    if let (Some(ctx), Some(iso)) = (&ctx, iso) {
        cmd = launch::Cmd::new(e.id, &iso.home().to_string_lossy());
        if let Some((k, v)) = codex_home::env_for(e.id, iso) {
            cmd.env(k, v);
        }
        exec = ctx.exec();
    } else {
        let path = engine_login::engine_path();
        let program = atlas_core::paths::which_in(e.id, &path).ok_or_else(|| Miss {
            reason: Reason::NotInstalled,
            why: format!("{} is not installed", e.id),
        })?;
        cmd = launch::Cmd::new(&program.to_string_lossy(), &hub.dir.to_string_lossy());
        cmd.env("PATH", path.to_string_lossy().into_owned());
        exec = launch::Exec::local();
    }
    cmd.args(args.iter().map(|a| a.to_string()));
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut rpc = launch::rpc(&exec, cmd, e.id).await.map_err(|why| Miss {
        reason: if why.contains("not found") {
            Reason::NotInstalled
        } else {
            Reason::Failed
        },
        why,
    })?;
    // The stream stays open until the answer: codex ends on end of input before it answers.
    rpc.writer
        .write_all(input.as_bytes())
        .await
        .map_err(|err| failed(format!("{}: {err}", e.id)))?;
    let mut lines = BufReader::new(&mut rpc.reader).lines();
    let mut out = String::new();
    while let Ok(Some(line)) = lines.next_line().await {
        let done = read::answers(e.id, &line);
        out.push_str(&line);
        out.push('\n');
        if done || out.len() > 1 << 20 {
            break;
        }
    }
    Ok(out)
}

/// The reply of `crew_plan_usage` and the body of its push.
fn view(hub: &Hub, targets: &[Target]) -> Vec<Value> {
    let now = crate::crew::budget::now();
    targets
        .iter()
        .map(|t| hub.crew.plans.row(&t.key, &t.label, &t.crewmates, now))
        .collect()
}

/// Ask about each of `due` not asked in the last `gap` seconds, together; keep the answers, report a window that passed
/// [`ALERT_PCT`], end the holds the reading dates, and push when something moved.
async fn refresh(hub: &Hub, all: &[Target], due: Vec<&Target>, gap: u64) {
    let now = crate::crew::budget::now();
    let asked: Vec<_> = due
        .into_iter()
        .filter(|t| hub.crew.plans.claim(&t.key, now, gap))
        .collect();
    let readings = engine_login::join_all(
        asked
            .iter()
            .map(|t| {
                Box::pin(ask(hub, &t.key))
                    as std::pin::Pin<Box<dyn Future<Output = Reading> + Send + '_>>
            })
            .collect(),
    )
    .await;
    let mut tell = false;
    for (t, reading) in asked.iter().zip(readings) {
        if let Ok(windows) = &reading {
            for w in hub.crew.plans.crossed(&t.key, windows, now) {
                report(hub, t, &w);
            }
        }
        tell |= hub.crew.plans.record(&t.key, now, reading);
        date_hold(hub, &t.key, now);
    }
    if tell {
        hub.broadcast(super::events::plan_usage(&view(hub, all)));
    }
}

/// An account held without a known reset is held until the reset of its used-up window, when the engine says one.
fn date_hold(hub: &Hub, key: &Key, now: u64) {
    let accounts = &hub.crew.engine_accounts;
    if let Some(hold) = accounts.hold_of(&key.engine, &key.account, now)
        && !hold.known
        && let Some(until) = hub.crew.plans.full_until(key, now)
    {
        accounts.hold(
            &key.engine,
            &key.account,
            Hold {
                until,
                known: true,
                ..hold
            },
        );
    }
}

fn report(hub: &Hub, t: &Target, w: &Window) {
    // The report is filed under a crewmate that runs on the account.
    let Some(c) = t
        .may
        .first()
        .and_then(|id| hub.crew.store.load_crewmate(id).ok())
    else {
        return;
    };
    let account = w.provider.clone().unwrap_or_else(|| t.label.clone());
    crate::crew::notify::notify(
        hub,
        crate::crew::notify::Report::plan(
            &c.id,
            &c.name,
            crate::crew::notify::Body::Plan {
                engine: t.key.engine.clone(),
                account,
                window: w.name.clone(),
                used_pct: w.used_pct,
                resets_at: w.resets_at,
            },
            &format!("{}/{}/{}", t.key.id(), w.name, w.resets_at.unwrap_or(0)),
        ),
    );
}

/// `CrewPlanUsage`: `{readings, hold_pct}`. An account never asked is asked now; `refresh` asks every one not asked in the
/// last minute.
pub(crate) async fn get(hub: &Hub, again: bool) -> Result<Value, String> {
    let all = targets(hub);
    let gap = if again { MIN_GAP } else { u64::MAX / 2 };
    refresh(hub, &all, all.iter().collect(), gap).await;
    Ok(json!({
        "readings": view(hub, &all),
        "hold_pct": hub.crew.store.load_crew_settings().plan_hold_pct,
    }))
}

/// A turn of `c` was refused at its plan limit on `account`: read it now, so the hold ends when the plan resets.
pub(crate) async fn after_limit(hub: &Hub, c: &Crewmate, account: &str) {
    let all = targets(hub);
    let mine: BTreeSet<Key> = keys_of(hub, c)
        .into_iter()
        .filter(|k| k.account == account)
        .collect();
    refresh(
        hub,
        &all,
        all.iter().filter(|t| mine.contains(&t.key)).collect(),
        MIN_GAP,
    )
    .await;
    let now = crate::crew::budget::now();
    for key in &mine {
        date_hold(hub, key, now);
    }
}

// Its test is Unix-only, and a test build starts no timer.
#[cfg(any(unix, not(test)))]
/// Read the accounts of the crewmates that work now, each at most every [`EVERY`].
pub(crate) async fn tick(hub: &Hub) {
    let all = targets(hub);
    let working: Vec<&Target> = all
        .iter()
        .filter(|t| {
            t.may
                .iter()
                .any(|id| !hub.crew.runners.running_tasks(id).is_empty())
        })
        .collect();
    if !working.is_empty() {
        refresh(hub, &all, working, EVERY).await;
    }
}

/// Run [`tick`] until hostd stops.
#[cfg(not(test))]
pub(crate) fn start(hub: Weak<Hub>) {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(TICK);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            let Some(h) = hub.upgrade() else { return };
            tick(&h).await;
        }
    });
}

/// Whether the owner's `plan_hold_pct` keeps automations of `c` from starting: every account it may run on has a window
/// above it that has not reset. An account nobody could read holds nothing.
pub(crate) fn holds_automations(hub: &Hub, c: &Crewmate, now: u64) -> bool {
    let Some(pct) = hub.crew.store.load_crew_settings().plan_hold_pct else {
        return false;
    };
    let keys = keys_of(hub, c);
    !keys.is_empty()
        && keys
            .iter()
            .all(|k| hub.crew.plans.above(k, u32::from(pct), now))
}

/// The reading of the account `c`'s next task runs on, for the agent's own `my_limits`.
pub(crate) fn of_crewmate(hub: &Hub, c: &Crewmate) -> Option<Value> {
    let all = targets(hub);
    let t = all.iter().find(|t| t.crewmates.contains(&c.id))?;
    view(hub, std::slice::from_ref(t))
        .pop()
        .filter(|row| row["state"] != "not_available")
}
