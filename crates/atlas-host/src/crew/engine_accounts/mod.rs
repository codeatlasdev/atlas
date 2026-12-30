//! Several engine accounts on one crew server (#1266): a second Claude subscription, a Codex API key, and a crewmate that
//! runs on the ones it is given and moves to the next when one is at its plan limit.
//!
//! An account is one set of credentials of an engine that takes more than one ([`engine_login::AccountSupport`]: claude and
//! codex). The sign-in the crew user already had is the `default` account: it has no entry here and no environment, so a
//! server that never adds an account runs exactly as before. An added account is a label, an engine and a kind:
//!
//! * `subscription`: the CLI's own sign-in, kept in a configuration directory of its own (`CLAUDE_CONFIG_DIR`,
//!   `CODEX_HOME`) that `crew_engine_login` signs in;
//! * `api_key`: a key hostd checked with the provider when it was added and keeps in a file only its own user reads.
//!
//! **Where the credentials live.** `<hostd dir>/engine-accounts/<id>/` is mode 0700 and the key file 0600: the crew user
//! and hostd, nobody else. A crewmate that runs as its own Linux user (`docs/crew.md` "One Linux user per crewmate") never
//! gets that directory: a subscription account is signed in once per crewmate, inside its own home
//! (`<home>/.atlas-accounts/<id>/`, as the single sign-in already is per crewmate there), and an API key goes into the
//! environment of the turns of the crewmates that are given the account, and nowhere else. The key never leaves hostd on
//! any reply, never reaches the audit (every key is a secret of the audit's scrubber, [`key_secrets`]) and a client that
//! lists accounts sees the label, the kind and the state, never a value.
//!
//! **Who runs on which.** A crewmate lists the accounts it may use in `engine.accounts` (ordered); without a list it uses
//! every account of its engine, the default one first. [`pick`] chooses the first that is not at its limit and is signed
//! in; a task names the account that carries it (`Task::run.account`) when the server has more than one for the engine.
//! When the engine says the plan is used up (or the sign-in is refused) the account is held until the reset (or a
//! [`DEFAULT_HOLD`] when the engine does not say when), and the crewmate moves on: a turn that has not run a tool call is
//! tried again on the next account, one that has is never repeated (its task ends as it always did, and the next task runs
//! on the next account). With every account held the task parks on an `engine_limit` card with the earliest return
//! (`runner::accounts`).

pub(crate) mod check;
mod cmds;
pub(crate) mod pick;

pub(crate) use check::KeyCheck;
pub(crate) use cmds::{add, remove};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::engine_login::Engine;
use super::spawn::layout::Isolated;

/// The id of the sign-in the crew user already had (or the crewmate's own, where crewmates run as their own users).
pub(crate) const DEFAULT: &str = "default";

/// The most accounts one engine has on a server.
pub(crate) const MAX_PER_ENGINE: usize = 8;

/// The longest label, in characters.
pub(crate) const MAX_LABEL: usize = 40;

/// The longest API key hostd keeps (a key is a few hundred characters at most).
pub(crate) const MAX_KEY: usize = 2048;

/// How long an account is held when the engine says it is at its limit and not when it ends: long enough not to run a
/// turn that fails at once for every task, short enough that a plan that came back is used again within the hour.
pub(crate) const DEFAULT_HOLD: u64 = 30 * 60;

/// `Task::error_code` of a task that waits for an account to come back: every account is at its limit.
pub(crate) const AT_LIMIT: &str = "crew.engine.accounts_at_limit";

/// `crew.engine_account.key_refused` (`args: {engine, reason: rejected | unreachable | empty | long, status?}`): an API key
/// was not added because the provider refused it, could not be asked, or it is not a key.
pub const KEY_REFUSED: &str = "crew.engine_account.key_refused";

/// `crew.engine_account.unsupported` (`args: {engine, reason: engine | isolated_codex}`): the engine takes one sign-in only,
/// or this kind of account cannot be kept where crewmates run as their own Linux users.
pub const UNSUPPORTED: &str = "crew.engine_account.unsupported";

/// The refusal of a key: `reason` is `rejected` (the provider answered `status`), `unreachable`, `empty` or `long`.
pub(crate) fn key_refused(
    engine: &str,
    reason: &str,
    status: Option<u16>,
    text: impl Into<String>,
) -> Coded {
    Coded::new(
        KEY_REFUSED,
        json!({"engine": engine, "reason": reason, "status": status}),
        text,
    )
}

/// The refusal of an account the engine or the server cannot hold: `reason` is `engine` or `isolated_codex`.
pub(crate) fn unsupported(engine: &str, reason: &str, text: impl Into<String>) -> Coded {
    Coded::new(
        UNSUPPORTED,
        json!({"engine": engine, "reason": reason}),
        text,
    )
}

/// What an account is signed in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// The CLI's own sign-in (a plan).
    Subscription,
    /// An API key.
    ApiKey,
}

/// One added account (the default sign-in has no entry).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Account {
    /// `acc-<12 hex>`: names the account's folder, so it is never text a client chose.
    pub id: String,
    pub engine: String,
    pub label: String,
    pub kind: Kind,
    pub created_at: u64,
}

/// Why an account cannot be used until `until` (unix seconds).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Hold {
    pub until: u64,
    /// Whether the engine said when the plan resets (`until`), or hostd chose it ([`DEFAULT_HOLD`]).
    pub known: bool,
    /// `crew.engine.usage_limit` or `crew.engine.billing`: the code of the failure that held it.
    pub code: String,
    pub since: u64,
}

/// An account of a card or a list that is at its limit: when it returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limited {
    pub id: String,
    /// Empty for the default sign-in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub until: u64,
    pub known: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    accounts: Vec<Account>,
    /// By `<engine>/<account id>` (the default account has no entry above, so the engine is part of the key).
    #[serde(default)]
    holds: BTreeMap<String, Hold>,
}

/// The accounts of a crew server: `<hostd dir>/engine-accounts/index.json` and one folder per account.
pub(crate) struct Accounts {
    root: PathBuf,
    state: Mutex<State>,
}

fn hold_key(engine: &str, id: &str) -> String {
    format!("{engine}/{id}")
}

/// Why [`Accounts::add`] refused.
#[derive(Debug, PartialEq)]
pub(crate) enum AddError {
    Label(&'static str),
    Full,
    Io(String),
}

impl Accounts {
    pub(crate) fn new(dir: &Path) -> Self {
        let root = dir.join("engine-accounts");
        // tree-access: hostd's own accounts index under the hostd dir
        let state = std::fs::read(root.join("index.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            root,
            state: Mutex::new(state),
        }
    }

    fn save(&self, state: &State) -> std::io::Result<()> {
        // tree-access: hostd's own accounts folder under the hostd dir, mode 0700
        crate::crew::policy::private_dir(&self.root)?;
        let data = serde_json::to_vec_pretty(state)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::paths::write_private(&self.root.join("index.json"), &data)
    }

    /// The accounts added for `engine`, oldest first.
    pub(crate) fn list(&self, engine: &str) -> Vec<Account> {
        self.state
            .lock()
            .accounts
            .iter()
            .filter(|a| a.engine == engine)
            .cloned()
            .collect()
    }

    /// The added account `id`; the default account is none of them.
    pub(crate) fn get(&self, id: &str) -> Option<Account> {
        self.state
            .lock()
            .accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
    }

    /// Add an account of `engine`: a label of 1 to [`MAX_LABEL`] characters, unique for the engine without regard to case.
    pub(crate) fn add(
        &self,
        engine: &str,
        label: &str,
        kind: Kind,
        now: u64,
    ) -> Result<Account, AddError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(AddError::Label("empty"));
        }
        if label.chars().count() > MAX_LABEL {
            return Err(AddError::Label("long"));
        }
        if label.chars().any(char::is_control) {
            return Err(AddError::Label("invalid"));
        }
        let mut st = self.state.lock();
        let mine = st.accounts.iter().filter(|a| a.engine == engine);
        if mine.clone().count() >= MAX_PER_ENGINE - 1 {
            return Err(AddError::Full);
        }
        if mine
            .clone()
            .any(|a| a.label.to_lowercase() == label.to_lowercase())
        {
            return Err(AddError::Label("taken"));
        }
        let id = format!(
            "acc-{}",
            atlas_core::sys::random_hex(6).map_err(|e| AddError::Io(e.to_string()))?
        );
        let account = Account {
            id: id.clone(),
            engine: engine.to_string(),
            label: label.to_string(),
            kind,
            created_at: now,
        };
        // tree-access: hostd's own account folder under the hostd dir, mode 0700
        crate::crew::policy::private_dir(&self.root.join(&id))
            .map_err(|e| AddError::Io(e.to_string()))?;
        let mut next = State {
            accounts: st.accounts.clone(),
            holds: st.holds.clone(),
        };
        next.accounts.push(account.clone());
        self.save(&next).map_err(|e| AddError::Io(e.to_string()))?;
        *st = next;
        Ok(account)
    }

    /// Forget the account `id` and delete its credentials (its folder: the key, the CLI's sign-in).
    pub(crate) fn remove(&self, id: &str) -> Result<Option<Account>, String> {
        let mut st = self.state.lock();
        let Some(at) = st.accounts.iter().position(|a| a.id == id) else {
            return Ok(None);
        };
        let mut next = State {
            accounts: st.accounts.clone(),
            holds: st.holds.clone(),
        };
        let gone = next.accounts.remove(at);
        next.holds.remove(&hold_key(&gone.engine, id));
        self.save(&next).map_err(|e| e.to_string())?;
        *st = next;
        // tree-access: hostd's own account folder under the hostd dir (named by an id hostd made)
        let _ = std::fs::remove_dir_all(self.root.join(id));
        Ok(Some(gone))
    }

    /// Keep `key` as the API key of the account `id` (0600, replacing the one there).
    pub(crate) fn set_key(&self, id: &str, key: &str) -> std::io::Result<()> {
        crate::paths::write_private(&self.root.join(id).join("key"), key.as_bytes())
    }

    /// The API key of `id`, if it has one. Only the turn that runs on the account and the check of a key read it.
    pub(crate) fn key(&self, id: &str) -> Option<String> {
        // tree-access: hostd's own account folder under the hostd dir (named by an id hostd made)
        let k = std::fs::read_to_string(self.root.join(id).join("key")).ok()?;
        let k = k.trim();
        (!k.is_empty()).then(|| k.to_string())
    }

    /// The CLI's configuration directory of the account `id` on this server (the crew user's runs), made now.
    fn config_dir(&self, id: &str, folder: &str) -> std::io::Result<PathBuf> {
        let dir = self.root.join(id).join(folder);
        // tree-access: hostd's own account folder under the hostd dir, mode 0700
        crate::crew::policy::private_dir(&dir)?;
        Ok(dir)
    }

    /// Hold `engine`'s account `id` (`DEFAULT` for the default sign-in) until `hold.until`.
    pub(crate) fn hold(&self, engine: &str, id: &str, hold: Hold) {
        let mut st = self.state.lock();
        st.holds.insert(hold_key(engine, id), hold);
        // A hold that cannot be kept is held in memory for this run: the next failed turn holds it again.
        let snapshot = State {
            accounts: st.accounts.clone(),
            holds: st.holds.clone(),
        };
        if let Err(e) = self.save(&snapshot) {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot keep an engine account hold: {e}");
        }
    }

    /// End the hold of `engine`'s account `id`. Whether it was held.
    pub(crate) fn release(&self, engine: &str, id: &str) -> bool {
        let mut st = self.state.lock();
        let had = st.holds.remove(&hold_key(engine, id)).is_some();
        if had {
            let snapshot = State {
                accounts: st.accounts.clone(),
                holds: st.holds.clone(),
            };
            let _ = self.save(&snapshot);
        }
        had
    }

    /// The hold of `engine`'s account `id` at `now`: one that ended is no hold (and is dropped).
    pub(crate) fn hold_of(&self, engine: &str, id: &str, now: u64) -> Option<Hold> {
        let h = self
            .state
            .lock()
            .holds
            .get(&hold_key(engine, id))
            .cloned()?;
        if h.until > now {
            return Some(h);
        }
        self.release(engine, id);
        None
    }

    /// The environment that points `engine`'s CLI at `account`: a turn, the sign-in terminal and the status check all use it,
    /// so a sign-in lands where the turns read it. `iso` is the crewmate's own layout when it runs as its own Linux user.
    pub(crate) fn env_for(
        &self,
        e: &Engine,
        account: &Account,
        iso: Option<&Isolated>,
    ) -> Result<Vec<(String, String)>, String> {
        let Some(support) = &e.accounts else {
            return Err(format!("{} takes one sign-in only", e.id));
        };
        let mut env = vec![];
        let sealed_codex =
            iso.is_some() && super::engine::gate_of(e.id) == Some("pre_tool_use_hook");
        match (account.kind, iso) {
            // Where crewmates run as their own users the codex home is the sealed one hostd renders (the gate's files live
            // there): a second sign-in cannot sit beside it without a hook file the crewmate could write.
            (Kind::Subscription, Some(_)) if sealed_codex => {
                return Err(format!(
                    "{} subscription accounts cannot be kept where crewmates run as their own Linux user (its sign-in lives in a directory hostd seals); use an API key account",
                    e.id
                ));
            }
            (_, Some(iso)) if !sealed_codex => {
                // Inside the crewmate's own home: only it (and hostd, through the helper) ever sees what is signed in there.
                let dir = iso
                    .home()
                    .join(".atlas-accounts")
                    .join(&account.id)
                    .join(support.folder);
                env.push((
                    support.config_env.to_string(),
                    dir.to_string_lossy().into_owned(),
                ));
            }
            (_, None) => {
                let dir = self
                    .config_dir(&account.id, support.folder)
                    .map_err(|e| format!("cannot make the account's folder: {e}"))?;
                env.push((
                    support.config_env.to_string(),
                    dir.to_string_lossy().into_owned(),
                ));
            }
            _ => {}
        }
        if account.kind == Kind::ApiKey {
            let key = self.key(&account.id).ok_or_else(|| {
                format!(
                    "the API key of {:?} is gone: add the account again",
                    account.label
                )
            })?;
            for name in support.key_env {
                env.push((name.to_string(), key.clone()));
            }
        }
        Ok(env)
    }
}

/// Whether the accounts `engine` names (`engine.accounts`) can be set: the engine takes accounts, each is `default` or an
/// account of this engine, and none is named twice. An empty list is allowed (it clears the setting).
pub(crate) fn check_list(
    hub: &crate::server::Hub,
    engine: &super::store::EngineConfig,
) -> Result<(), String> {
    let Some(list) = engine.settings.accounts.as_ref().filter(|l| !l.is_empty()) else {
        return Ok(());
    };
    let kind = engine.kind.as_str();
    if super::engine_login::find(kind).is_none_or(|e| e.accounts.is_none()) {
        return Err(format!(
            "{kind} takes one sign-in only: it has no accounts to choose"
        ));
    }
    if list.len() > MAX_PER_ENGINE {
        return Err(format!(
            "a crewmate lists at most {MAX_PER_ENGINE} accounts"
        ));
    }
    for (i, id) in list.iter().enumerate() {
        if list[..i].contains(id) {
            return Err(format!("account {id:?} is listed twice"));
        }
        if id != DEFAULT
            && hub
                .crew
                .engine_accounts
                .get(id)
                .is_none_or(|a| a.engine != kind)
        {
            return Err(format!(
                "{kind} has no account {id:?} (crew_engine_status lists them)"
            ));
        }
    }
    Ok(())
}

/// `(name, value)` of every API key of the engine accounts under `base` (a hostd dir), for the audit's scrubber
/// ([`crate::crew::audit`]): text the audit, a task's result or a stream would carry never holds one. Read again only when
/// a key file changed, as the agent env files are.
pub(crate) fn key_secrets(base: &Path) -> Vec<(String, String)> {
    type Sig = Vec<(PathBuf, u64, Option<std::time::SystemTime>)>;
    type Cache = std::sync::Mutex<std::collections::HashMap<PathBuf, (Sig, Vec<(String, String)>)>>;
    static CACHE: std::sync::LazyLock<Cache> = std::sync::LazyLock::new(Default::default);
    let root = base.join("engine-accounts");
    // tree-access: hostd's own accounts folder under the hostd dir
    let Ok(dirs) = std::fs::read_dir(&root) else {
        return vec![];
    };
    let mut sig: Sig = dirs
        .flatten()
        .filter_map(|d| {
            let p = d.path().join("key");
            // tree-access: the metadata of hostd's own key file
            let m = std::fs::metadata(&p).ok()?;
            Some((p, m.len(), m.modified().ok()))
        })
        .collect();
    sig.sort();
    let cache = &*CACHE;
    if let Some((s, secrets)) = cache.lock().ok().and_then(|c| c.get(&root).cloned())
        && s == sig
    {
        return secrets;
    }
    let mut out = vec![];
    for (p, _, _) in &sig {
        // tree-access: hostd's own key file
        if let Ok(k) = std::fs::read_to_string(p) {
            let k = k.trim();
            if k.len() >= 8 {
                out.push(("engine_account_key".to_string(), k.to_string()));
            }
        }
    }
    if let Ok(mut c) = cache.lock() {
        c.insert(root, (sig, out.clone()));
    }
    out
}

/// The account as clients read it: never a key.
pub(crate) fn view(
    account: &Account,
    state: &str,
    reason: Option<&str>,
    hold: Option<&Hold>,
) -> Value {
    let mut v = json!({
        "id": account.id,
        "label": account.label,
        "kind": account.kind,
        "default": false,
        "state": state,
    });
    decorate(&mut v, reason, hold);
    v
}

/// The default sign-in as clients read it.
pub(crate) fn default_view(state: &str, reason: Option<&str>, hold: Option<&Hold>) -> Value {
    let mut v = json!({
        "id": DEFAULT,
        "label": "",
        "kind": Kind::Subscription,
        "default": true,
        "state": state,
    });
    decorate(&mut v, reason, hold);
    v
}

fn decorate(v: &mut Value, reason: Option<&str>, hold: Option<&Hold>) {
    if let Some(r) = reason.filter(|_| v["state"] == "needs_signin") {
        v["reason"] = json!(r);
    }
    if let Some(h) = hold {
        v["hold"] = json!({"until": h.until, "known": h.known, "code": h.code});
    }
}

#[cfg(test)]
mod tests;
