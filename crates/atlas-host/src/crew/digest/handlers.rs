//! `crew_value`, `crew_digest_get`, `crew_digest_set` and `crew_digest_list`. Owner clients only: a connection that
//! names itself `crewmate:<id>` is refused all four (a digest says what other crewmates did, and an agent trusts text it
//! reads). A phone reads (`crew_value`, `crew_digest_get`, `crew_digest_list`) and changes nothing.

use serde_json::{Value, json};

use super::config::{Config, Entry, Files, Read};
use super::scope::{Refused, Scope};
use super::value::Window;
use crate::crew::notify;
use crate::crew::schedule;
use crate::protocol::{Failure, invalid_argument};
use crate::server::Hub;

/// The longest window `crew_value` answers for.
const MAX_WINDOW_S: u64 = 400 * 24 * 3600;
/// How many digests `crew_digest_list` returns when the client gives no limit, and the most it returns.
const DEFAULT_LIST: usize = 30;
const MAX_LIST: usize = 200;

fn owner_only(origin: &str) -> Result<(), Failure> {
    if origin.starts_with("crewmate:") {
        return Err("only the owner can read or change digests".into());
    }
    Ok(())
}

fn bad(field: &str, reason: &str, message: impl Into<String>) -> Failure {
    invalid_argument(field, reason, message).into()
}

/// `crew_value {since, until?, scope?, id?, lookup?}`: the report of a window.
pub(crate) async fn value(
    hub: &Hub,
    since: u64,
    until: Option<u64>,
    scope: Option<String>,
    id: Option<String>,
    lookup: Option<bool>,
    origin: &str,
) -> Result<Value, Failure> {
    owner_only(origin)?;
    let now = notify::now();
    let until = until.unwrap_or(now);
    if since >= until || until - since > MAX_WINDOW_S {
        return Err(bad(
            "since",
            "window",
            "since is before until, and the window is at most 400 days",
        ));
    }
    let scope =
        Scope::parse(scope.as_deref(), id.as_deref()).map_err(|m| bad("scope", "invalid", m))?;
    let lookup = lookup.unwrap_or_else(|| match Files::at(&hub.dir).read() {
        Read::Ok(c) => c.lookup,
        Read::Missing | Read::Unusable(_) => true,
    });
    let window = Window {
        from: since,
        until,
        tz: None,
        capped: false,
    };
    let report = super::report(hub, &scope, window, lookup)
        .await
        .map_err(refused)?;
    serde_json::to_value(report).map_err(|e| e.to_string().into())
}

fn refused(r: Refused) -> Failure {
    match r {
        Refused::Unsupported => bad("scope", "unsupported", "this hostd has no teams yet"),
        Refused::NotFound => bad("scope", "not_found", "no such group or crewmate"),
    }
}

/// `crew_digest_get`: the configuration, with when each digest fires next and its last period end.
pub(crate) fn get(hub: &Hub, origin: &str) -> Result<Value, Failure> {
    owner_only(origin)?;
    Ok(config_view(hub))
}

fn config_view(hub: &Hub) -> Value {
    view(&Files::at(&hub.dir), notify::now())
}

/// The configuration of `files` as `crew_digest_get` replies, at `now`.
pub(crate) fn view(files: &Files, now: u64) -> Value {
    let (config, error) = match files.read() {
        Read::Ok(c) => (c, None),
        Read::Missing => (Config::default(), None),
        Read::Unusable(e) => (Config::default(), Some(e)),
    };
    let state = files.state();
    let digests: Vec<Value> = config
        .digests
        .iter()
        .map(|e| {
            let mut v = serde_json::to_value(e).unwrap_or_default();
            if let Some(last) = state.get(&e.id) {
                v["last_period_end"] = json!(last);
            }
            if e.enabled
                && let Ok(cron) = schedule::parse_cron(&e.cron)
                && let Some(next) = schedule::next_fire_after(&cron, now, e.tz.as_deref())
            {
                v["next_fire"] = json!(next);
            }
            v
        })
        .collect();
    let mut out = json!({"digests": digests, "lookup": config.lookup});
    if let Some(e) = error {
        out["error"] = json!(e);
    }
    out
}

/// `crew_digest_set {digests?, lookup?}`: replace the list of digests and/or the lookup switch. The result is checked as
/// a whole; a digest that is new, or newly enabled, begins at this moment.
pub(crate) fn set(
    hub: &Hub,
    digests: Option<Vec<Value>>,
    lookup: Option<bool>,
    origin: &str,
) -> Result<Value, Failure> {
    owner_only(origin)?;
    let files = Files::at(&hub.dir);
    let mut config = match files.read() {
        Read::Ok(c) => c,
        Read::Missing | Read::Unusable(_) => Config::default(),
    };
    if let Some(list) = digests {
        config.digests = list
            .into_iter()
            .map(serde_json::from_value::<Entry>)
            .collect::<Result<_, _>>()
            .map_err(|e| bad("digests", "invalid", e.to_string()))?;
    }
    if let Some(l) = lookup {
        config.lookup = l;
    }
    config
        .check()
        .map_err(|m| bad("digests", "invalid", m))?;
    files
        .write(&config, notify::now())
        .map_err(|e| Failure::from(format!("cannot write the digests: {e}")))?;
    hub.crew.audit.record(
        None,
        "config_changed",
        json!({"field": "digests", "ids": config.digests.iter().map(|e| &e.id).collect::<Vec<_>>(),
               "lookup": config.lookup, "by": origin}),
    );
    Ok(config_view(hub))
}

/// `crew_digest_list {limit?, before?}`: the digests made, newest first (`before`: a period end, unix seconds).
pub(crate) fn list(
    hub: &Hub,
    limit: Option<usize>,
    before: Option<u64>,
    origin: &str,
) -> Result<Value, Failure> {
    owner_only(origin)?;
    let limit = limit.unwrap_or(DEFAULT_LIST).clamp(1, MAX_LIST);
    Ok(json!({"entries": Files::at(&hub.dir).history(limit, before)}))
}
