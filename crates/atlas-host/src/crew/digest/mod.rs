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
