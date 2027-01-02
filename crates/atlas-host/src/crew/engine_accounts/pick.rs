//! Which account carries a crewmate's next turn: the first of the accounts it may use that is signed in and not at its
//! limit. The runner asks before every task and before every turn (`runner::accounts`).

use super::{DEFAULT, DEFAULT_HOLD, Hold, Limited};
use crate::crew::engine::codes;
use crate::crew::engine_login::{self, Check, Engine, NEEDS_SIGNIN, NOT_INSTALLED, find};
use crate::crew::store::Crewmate;
use crate::server::Hub;

/// The accounts a crewmate may run on, in the order it tries them.
pub(crate) struct Pool {
    pub engine: &'static Engine,
    /// Account ids, the default sign-in (`DEFAULT`) among them.
    pub ids: Vec<String>,
    /// Whether the server has more than one account for the engine: only then does a task name the account that carried it,
    /// so a server with one account records and shows exactly what it always did.
    pub named: bool,
}

impl Pool {
    /// Whether there is another account to move to: holds and failover only matter then.
    pub(crate) fn several(&self) -> bool {
        self.ids.len() > 1
    }
}

/// The engine of `crewmate` that takes accounts, and the accounts it may use: its own list (the ones that still exist, in its
/// order), else every account of the engine with the default sign-in first. `None` for an engine that takes one sign-in only.
pub(crate) fn pool(hub: &Hub, crewmate: &Crewmate) -> Option<Pool> {
    let cfg = crewmate.engine.as_ref()?;
    let engine = find(&cfg.kind)?;
    engine.accounts.as_ref()?;
    let mut all = vec![DEFAULT.to_string()];
    all.extend(
        hub.crew
            .engine_accounts
            .list(engine.id)
            .into_iter()
            .map(|a| a.id),
    );
    let named = all.len() > 1;
    let mut ids: Vec<String> = vec![];
    for id in cfg.settings.accounts.iter().flatten() {
        if all.contains(id) && !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    if ids.is_empty() {
        ids = all;
    }
    Some(Pool { engine, ids, named })
}

/// What the choice came to.
pub(crate) enum Picked {
    /// Nothing to choose: an engine of one sign-in that is ready, or a crewmate with credentials of its own. It runs as
    /// it always did.
    Legacy,
    /// Run on this account (an id; `DEFAULT` for the default sign-in).
    On(String),
    /// The task ends with this `Task::error_code` and text.
    Refuse(&'static str, String),
    /// Every account that could carry it is at its limit; the earliest returns first.
    AllHeld(Vec<Limited>),
}

/// The label of `id` for `engine`: empty for the default sign-in, and for an account that is gone.
pub(crate) fn label_of(hub: &Hub, id: &str) -> String {
    hub.crew
        .engine_accounts
        .get(id)
        .map(|a| a.label)
        .unwrap_or_default()
}

/// Choose the account for the next turn of `crewmate`. `tried` are the accounts a turn of this very task just failed on and
/// must not be chosen again whatever the check says. `agent_env` is the agent's env file (a key of its own there means no
/// account is chosen).
pub(crate) async fn pick(
    hub: &Hub,
    crewmate: &Crewmate,
    agent_env: &std::collections::BTreeMap<String, String>,
    tried: &[String],
) -> Picked {
    let engine = crewmate
        .engine
        .as_ref()
        .map_or(crewmate.agent.as_str(), |e| e.kind.as_str());
    let Some(e) = find(engine) else {
        return Picked::Legacy;
    };
    if engine_login::brings_credentials(hub, crewmate, engine, agent_env) {
        return Picked::Legacy;
    }
    let Some(pool) = pool(hub, crewmate) else {
        // An engine of one sign-in (or a terminal agent): the check it always had.
        return match engine_login::check(hub, crewmate, e, None).await {
            Check::Ready => Picked::Legacy,
            Check::NotInstalled(t) => Picked::Refuse(NOT_INSTALLED, t),
            Check::NeedsSignin(t) | Check::Unusable(t) => Picked::Refuse(NEEDS_SIGNIN, t),
        };
    };
    let several = pool.several();
    let now = crate::crew::budget::now();
    let (mut held, mut why) = (vec![], None::<String>);
    for id in &pool.ids {
        // A hold is said first: an account a turn of this task just failed on is held now, and when it was the last one the
        // task waits for the earliest return instead of ending.
        if several && let Some(h) = hub.crew.engine_accounts.hold_of(e.id, id, now) {
            held.push(Limited {
                id: id.clone(),
                label: label_of(hub, id),
                until: h.until,
                known: h.known,
            });
            continue;
        }
        if tried.contains(id) {
            continue;
        }
        let account = (id != DEFAULT)
            .then(|| hub.crew.engine_accounts.get(id))
            .flatten();
        match engine_login::check(hub, crewmate, e, account.as_ref()).await {
            Check::Ready => return Picked::On(id.clone()),
            Check::NotInstalled(t) => return Picked::Refuse(NOT_INSTALLED, t),
            Check::NeedsSignin(t) | Check::Unusable(t) => {
                why.get_or_insert(t);
            }
        }
    }
    if !held.is_empty() {
        return Picked::AllHeld(held);
    }
    Picked::Refuse(
        NEEDS_SIGNIN,
        why.unwrap_or_else(|| {
            format!("{engine}: every account was tried and none could carry the task")
        }),
    )
}

/// `CrewEngineStatus` with `ready_for`: `{engines: [], blocked}`, where `blocked` is what would end the crewmate's next
/// task before it starts (`needs_signin`, `not_installed`), or null. It is the check that task meets ([`pick`]), so a
/// person is told before the message is sent and never of something the task would not stop at.
pub(crate) async fn blocked(hub: &Hub, id: &str) -> Result<serde_json::Value, String> {
    let crewmate = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|_| format!("no crewmate {id:?}"))?;
    let env = crate::crew::runner::prompt::load_agent_env(&hub.dir, &crewmate.agent);
    let blocked = match pick(hub, &crewmate, &env, &[]).await {
        Picked::Refuse(NOT_INSTALLED, _) => Some("not_installed"),
        Picked::Refuse(NEEDS_SIGNIN, _) => Some("needs_signin"),
        _ => None,
    };
    Ok(serde_json::json!({"engines": [], "blocked": blocked}))
}

/// Whether a failed turn's coded error is the account's: its plan is used up, it cannot pay, or its sign-in is refused. Any
/// other failure (a model that does not exist, a rate limit that passes) says nothing of the account.
pub(crate) fn is_account_failure(code: Option<&str>) -> bool {
    matches!(
        code,
        Some(codes::USAGE_LIMIT | codes::BILLING | codes::NEEDS_SIGNIN)
    )
}

/// Hold `engine`'s account `id` after a turn failed with `code`: until the reset the engine said (`resets_at`, unix seconds),
/// else [`DEFAULT_HOLD`] from now. A sign-in that was refused is not held: the account is flipped to `needs_signin` instead and
/// comes back when it is signed in again. Returns the hold when one was made.
pub(crate) fn hold_after(
    hub: &Hub,
    engine: &str,
    id: &str,
    code: &str,
    resets_at: Option<u64>,
    now: u64,
) -> Option<Hold> {
    if code == codes::NEEDS_SIGNIN {
        return None;
    }
    // A reset in the past is no reset: the engine's clock and ours differ, or it was already over.
    let known = resets_at.filter(|r| *r > now);
    let hold = Hold {
        until: known.unwrap_or(now + DEFAULT_HOLD),
        known: known.is_some(),
        code: code.to_string(),
        since: now,
    };
    hub.crew.engine_accounts.hold(engine, id, hold.clone());
    Some(hold)
}

/// The earliest return among `limited`.
pub(crate) fn earliest(limited: &[Limited]) -> u64 {
    limited.iter().map(|l| l.until).min().unwrap_or(0)
}
