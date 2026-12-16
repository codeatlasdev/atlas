//! Digests and value reports (R4, #701): what a crew did in a window, from what hostd recorded, and nothing else.
//! Design: `docs/architecture/crew-autonomous-organizations/digests.md`; the owner's view is docs/crew.md "Digests and
//! the value report".
//!
//! | module     | what it owns                                                                                     |
//! |------------|--------------------------------------------------------------------------------------------------|
//! | `value`    | the report: tasks, needs you, work, spend, elapsed, skipped, per crewmate; `absent` is unmeasured |
//! | `scope`    | the one function that turns a crew, group, team or crewmate into crewmates                       |
//! | `pr`       | the state of the pull requests a window's tasks opened, through the GitHub App token            |
//! | `config`   | `<hostd dir>/digests/`: config, each digest's clock, claims, what was sent                       |
//! | `job`      | the ticker that makes a digest when its period ends                                              |
//! | `text`     | the report as the Telegram message, in the server's language                                     |
//! | `handlers` | `crew_value`, `crew_digest_get`, `crew_digest_set`, `crew_digest_list`                           |

pub(crate) mod config;
pub(crate) mod handlers;
pub(crate) mod job;
pub(crate) mod pr;
pub(crate) mod scope;
pub(crate) mod text;
pub(crate) mod value;

use self::scope::{Refused, Scope};
use self::value::{Inputs, Report, Window};
use crate::crew::notify;
use crate::server::Hub;

/// The report of `scope` over `window`, made by the running daemon: what needs a person now is known, and with `lookup`
/// the state of each pull request is asked of GitHub.
pub(crate) async fn report(
    hub: &Hub,
    scope: &Scope,
    window: Window,
    lookup: bool,
) -> Result<Report, Refused> {
    let now = notify::now();
    let attention = hub.crew.attention.list(hub);
    let mut report = value::collect(
        &Inputs {
            store: &hub.crew.store,
            audit: &hub.crew.audit,
            now,
            attention: Some(&attention),
        },
        scope,
        window,
    )?;
    let api = hub.crew.github();
    pr::look_up(&mut report, lookup.then_some(&*api), now).await;
    Ok(report)
}

/// The seconds `text` goes back from `now`: `90m`, `24h`, `7d`, or a unix time as it is. `atlas hostd --crew-value --since`.
pub fn since_from(text: &str, now: u64) -> Result<u64, String> {
    let bad = || {
        format!(
            "--since is a number of minutes (90m), hours (24h) or days (7d), or a unix time, not {text:?}"
        )
    };
    let (digits, unit) = match text.char_indices().last() {
        Some((i, c)) if c.is_ascii_alphabetic() => (&text[..i], Some(c)),
        _ => (text, None),
    };
    let n: u64 = digits.parse().map_err(|_| bad())?;
    let secs = match unit {
        None => return Ok(n),
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => 86_400,
        Some(_) => return Err(bad()),
    };
    Ok(now.saturating_sub(n.saturating_mul(secs)))
}

/// The value report of `scope` (`crew`, `group:<id>`, `crewmate:<id>`) over `[since, until)`, from the files of the hostd
/// dir `dir` with no daemon: `live` is false, what needs a person now is only the parked cards, and no pull request is
/// asked about. `atlas hostd --crew-value` uses it when no daemon runs.
pub fn value_from_files(
    dir: &std::path::Path,
    since: u64,
    until: u64,
    scope: &str,
) -> Result<serde_json::Value, String> {
    let (kind, id) = match scope.split_once(':') {
        Some((k, i)) => (k, Some(i)),
        None => (scope, None),
    };
    let scope = Scope::parse(Some(kind), id)?;
    if since >= until {
        return Err("since is before until".into());
    }
    let store = crate::crew::store::CrewStore::new(dir);
    let audit = crate::crew::audit::Audit::new(dir);
    let mut report = value::collect(
        &Inputs {
            store: &store,
            audit: &audit,
            now: crate::crew::now_s(),
            attention: None,
        },
        &scope,
        Window {
            from: since,
            until,
            tz: None,
            capped: false,
        },
    )
    .map_err(|r| match r {
        Refused::Unsupported => "this hostd has no teams yet".to_string(),
        Refused::NotFound => "no such group or crewmate".to_string(),
    })?;
    pr::unchecked(&mut report);
    serde_json::to_value(report).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::since_from;

    #[test]
    fn since_is_a_span_back_from_now_or_a_unix_time() {
        let now = 1_000_000;
        assert_eq!(since_from("24h", now), Ok(now - 86_400));
        assert_eq!(since_from("7d", now), Ok(now - 7 * 86_400));
        assert_eq!(since_from("90m", now), Ok(now - 5_400));
        assert_eq!(since_from("123", now), Ok(123));
        // A span longer than the clock reaches is the beginning, not a wrap-around.
        assert_eq!(since_from("999d", now), Ok(0));
        for no in ["", "h", "1x", "-5", "1.5d", "7 d"] {
            assert!(since_from(no, now).is_err(), "{no:?}");
        }
    }
}
