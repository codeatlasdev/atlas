//! `crew_engine_account_add` and `crew_engine_account_remove`: the owner's two edits of the list of accounts.
//! Both are the owner's alone (a crewmate's agent that reaches hostd over its hook refuses), audited with who asked, the
//! label and the kind, never a key.

use serde_json::{Value, json};

use super::check::{Refused, validate};
use super::{AddError, Kind, UNSUPPORTED};
use crate::crew::engine_login::find;
use crate::protocol::{Failure, SecretText};
use crate::server::Hub;
use atlas_core::progress::Coded;

/// `CrewEngineAccountAdd`: a new account of `engine` named `label`. With `api_key` it is an API key account, checked with
/// the provider first (a key that is refused adds nothing); without, a subscription account the client then signs in
/// with `crew_engine_login {account}`. Replies `{account}`.
pub(crate) async fn add(
    hub: &Hub,
    origin: &str,
    engine: &str,
    label: &str,
    api_key: Option<SecretText>,
) -> Result<Value, Failure> {
    crate::crew::approval::owner_only(origin, "add an engine account")?;
    let e = find(engine).ok_or_else(|| format!("{engine:?} is not an engine"))?;
    let Some(support) = &e.accounts else {
        return Err(Coded::new(
            UNSUPPORTED,
            json!({"engine": engine, "reason": "engine"}),
            format!("{engine} takes one sign-in only: it has no accounts to add"),
        )
        .into());
    };
    let kind = if api_key.is_some() {
        Kind::ApiKey
    } else {
        Kind::Subscription
    };
    if kind == Kind::Subscription
        && hub.crew.store.isolation().is_some()
        && crate::crew::engine::gate_of(engine) == Some("pre_tool_use_hook")
    {
        return Err(Coded::new(
            UNSUPPORTED,
            json!({"engine": engine, "reason": "isolated_codex"}),
            format!(
                "{engine} subscription accounts cannot be kept where crewmates run as their own Linux user: add an API key account"
            ),
        )
        .into());
    }
    if let Some(key) = &api_key {
        validate(support.key_check, key).await.map_err(|why| {
            let (reason, status, text) = match why {
                Refused::Empty => ("empty", None, "the API key is empty".to_string()),
                Refused::Long => ("long", None, "that is too long to be an API key".to_string()),
                Refused::Rejected(s) => (
                    "rejected",
                    Some(s),
                    format!("the provider refused the key (HTTP {s}): check it and add it again"),
                ),
                Refused::Unreachable => (
                    "unreachable",
                    None,
                    "the provider could not be asked, so the key was not checked: try again".to_string(),
                ),
            };
            Coded::new(
                super::KEY_REFUSED,
                json!({"engine": engine, "reason": reason, "status": status}),
                text,
            )
        })?;
    }
    let now = crate::crew::budget::now();
    let account = hub
        .crew
        .engine_accounts
        .add(engine, label, kind, now)
        .map_err(|why| match why {
            AddError::Label(reason) => Failure::from(crate::protocol::invalid_argument(
                "label",
                reason,
                match reason {
                    "empty" => "an account needs a label",
                    "long" => "the label is too long (40 characters at most)",
                    "taken" => "another account of this engine has that label",
                    _ => "the label has a character that is not text",
                },
            )),
            AddError::Full => Failure::from(format!(
                "{engine} has {} accounts already, the most a server keeps",
                super::MAX_PER_ENGINE
            )),
            AddError::Io(e) => Failure::from(format!("cannot keep the account: {e}")),
        })?;
    if let Some(key) = &api_key
        && let Err(e) = hub.crew.engine_accounts.set_key(&account.id, key.trim())
    {
        let _ = hub.crew.engine_accounts.remove(&account.id);
        return Err(format!("cannot keep the API key: {e}").into());
    }
    hub.crew.audit.record(
        None,
        "engine_account_added",
        json!({"engine": engine, "account": account.id, "label": account.label, "kind": account.kind, "by": origin}),
    );
    let state = if kind == Kind::ApiKey { "signed_in" } else { "needs_signin" };
    Ok(json!({"account": super::view(&account, state, None, None)}))
}

/// Delete what hostd wrote for the account `id` inside the home of the isolated crewmate `crewmate`
/// (`<home>/.atlas-accounts/<id>`, the only place an account's sign-in lands there): through the helper, as the crewmate, since
/// hostd cannot enter its home. A sign-in the person made by hand elsewhere (`~/.claude`) is never touched. `true` when it is gone.
async fn forget_in_home(hub: &Hub, crewmate: &str, id: &str) -> bool {
    use crate::crew::engine::{TurnCancel, launch};
    let Some(iso) = hub.crew.store.isolated(crewmate) else {
        return true;
    };
    let ctx = crate::crew::runner::isolation::Ctx::of(hub, crewmate);
    let folder = iso.home().join(".atlas-accounts").join(id);
    let mut cmd = launch::Cmd::new("rm", &iso.home().to_string_lossy());
    cmd.arg("-rf").arg("--").arg(folder.to_string_lossy().as_ref());
    let cancel = TurnCancel::new();
    let run = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        launch::output(&ctx.exec(), cmd, &cancel, "rm"),
    )
    .await;
    matches!(run, Ok(Ok(out)) if out.success())
}

/// `CrewEngineAccountRemove`: sign the account out and forget it: its folder, with the key and the CLI's sign-in, is deleted,
/// so is the sign-in hostd wrote for it in every isolated crewmate's home, and every crewmate's list drops it (a crewmate whose
/// list is then empty uses every account left, the default first). A task already running on it finishes its turn. Replies
/// `{id, engine, cleaned, failed}`: `failed` names the crewmates whose home could not be cleaned (their copy is unused from now).
pub(crate) async fn remove(hub: &Hub, origin: &str, id: &str) -> Result<Value, Failure> {
    crate::crew::approval::owner_only(origin, "remove an engine account")?;
    let gone = hub
        .crew
        .engine_accounts
        .remove(id)?
        .ok_or_else(|| format!("no account {id:?}: the default sign-in is not removed here (sign it out with its CLI)"))?;
    // The crewmates that were given it keep working on the others.
    for mut c in hub.crew.store.list_crewmates() {
        let Some(engine) = c.engine.as_mut() else {
            continue;
        };
        let Some(list) = engine.settings.accounts.as_mut() else {
            continue;
        };
        if list.iter().any(|a| a == id) {
            list.retain(|a| a != id);
            if list.is_empty() {
                engine.settings.accounts = None;
            }
            if hub.crew.store.save_crewmate(&c).is_ok() {
                hub.broadcast(crate::crew::events::crewmate_updated(&c.id));
            }
        }
    }
    let (mut cleaned, mut failed) = (0usize, vec![]);
    if gone.kind == Kind::Subscription {
        for c in hub.crew.store.list_crewmates() {
            if hub.crew.store.isolated(&c.id).is_none() {
                continue;
            }
            if forget_in_home(hub, &c.id, id).await {
                cleaned += 1;
            } else {
                failed.push(c.id);
            }
        }
    }
    hub.crew.audit.record(
        None,
        "engine_account_removed",
        json!({"engine": gone.engine, "account": gone.id, "label": gone.label, "kind": gone.kind, "by": origin,
               "homes_cleaned": cleaned, "homes_failed": failed}),
    );
    Ok(json!({"id": gone.id, "engine": gone.engine, "cleaned": cleaned, "failed": failed}))
}
