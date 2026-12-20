//! The reviews hostd saw a crewmate post (#1325): the evidence `review: {by_crewmate}` of a merge condition rests on.
//!
//! Every crewmate of a server writes to GitHub as the same login, so a review says nothing about which crewmate wrote it,
//! and the marker a review may carry (`<!-- atlas-crew:reviewer=<id> -->`) is text anyone who can review the repository
//! can type. What hostd itself knows is which crewmate's task made the call. So the ledger works in two steps, both
//! hostd's own:
//!
//! 1. **Intent.** When a crewmate makes a call that posts a review of a pull request it can name (`gh pr review <n|url>`,
//!    `gh api -X POST repos/<o>/<r>/pulls/<n>/reviews`), hostd reads the pull request's reviews and writes down the
//!    crewmate, the task, the pull request and the highest review id there is: [`Ledger::intend`]. Every review made from
//!    then on has a higher id.
//! 2. **Attribution.** When a merge asks, [`Ledger::settle`] goes through the reviews that exist now: the ones written by
//!    the account hostd acts as (never a stranger's), with an id above an intent's mark, that nobody has been given yet.
//!    One is the crewmate's when exactly one crewmate has an intent that covers it (and its marker, when it has one, does not
//!    name another crewmate: the marker only breaks a tie, it never makes a review someone's). The review's id and node id
//!    are kept with the crewmate: [`Ledger::of`] gives them back.
//!
//! A review nobody's call is seen to have made (a script, a GraphQL mutation, a call the pull request of which could not be
//! read, a stranger's account) is not evidence, and a review that two crewmates could each have made is nobody's.
//! One file, durable: it survives a restart, and it is cut back to its newest half past [`MAX_BYTES`].

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::approval::Call;
use super::github::GithubApi;
use super::policy::command::read_call;
use super::policy::conditions::{is_repo, url_target};
use super::policy::matching::GhApi;
use super::store::{CrewStore, jsonl};

const MAX_BYTES: u64 = 512 * 1024;
/// A review counts as made by a call only when it was let run no longer ago than this: a review that appears much later is
/// not what that call posted.
const INTENT_WINDOW_SECS: u64 = 30 * 60;
/// Pages read of a pull request's reviews (100 each): a pull request with more is not read to the end.
pub(crate) const MAX_PAGES: usize = 30;
pub(crate) const PER_PAGE: usize = 100;

static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Line {
    /// A crewmate's call that posts a review of `repo#number`; `after` is the highest review id there was.
    Intent {
        id: u64,
        crewmate: String,
        task: String,
        repo: String,
        number: u64,
        after: u64,
        /// Unix seconds when the call was let run.
        at: u64,
    },
    /// A review hostd gave to a crewmate, from the intent `intent`.
    Review {
        id: u64,
        node_id: String,
        crewmate: String,
        repo: String,
        number: u64,
        intent: u64,
    },
}

/// The ledger file of a crew store.
pub(crate) struct Ledger {
    path: PathBuf,
}

/// The crewmate a review's body names with the marker (a hint, never proof).
pub(crate) fn hint_of(body: &str) -> Option<&str> {
    let rest = body.split_once("<!-- atlas-crew:reviewer=")?.1;
    Some(rest.split_once(" -->")?.0.trim())
}

/// The reviews of a pull request, oldest first, read to the end or not at all.
pub(crate) async fn read_reviews(
    api: &dyn GithubApi,
    repo: &str,
    number: u64,
) -> Result<Vec<Value>, String> {
    let mut reviews = vec![];
    for page in 1..=MAX_PAGES {
        let body = api
            .rest_get(
                repo,
                &format!("pulls/{number}/reviews?per_page={PER_PAGE}&page={page}"),
            )
            .await?;
        let got = body
            .as_array()
            .ok_or("the reviews of the pull request are not a list")?;
        reviews.extend(got.iter().cloned());
        if got.len() < PER_PAGE {
            return Ok(reviews);
        }
    }
    Err(format!(
        "the pull request has more than {} reviews, more than hostd reads",
        MAX_PAGES * PER_PAGE
    ))
}

/// The pull requests `call` posts a review of, when it names them: `(owner/repo, number)`.
pub(crate) fn targets(call: &Call, default_repo: Option<&str>) -> Vec<(String, u64)> {
    let mut found = vec![];
    for cmd in read_call(call).cmds {
        if cmd.program() != "gh" {
            continue;
        }
        let args: Vec<&str> = cmd.argv[1..].iter().map(String::as_str).collect();
        let target = match args.as_slice() {
            ["pr", "review", rest @ ..] => pr_review_target(rest, default_repo),
            ["api", rest @ ..] => {
                let api = GhApi::read(rest);
                if api.sends() && !api.graphql && api.method.as_deref() != Some("GET") {
                    api.pulls_path("reviews").filter(|(r, _)| is_repo(r))
                } else {
                    None
                }
            }
            _ => None,
        };
        found.extend(target);
    }
    found
}

fn pr_review_target(args: &[&str], default_repo: Option<&str>) -> Option<(String, u64)> {
    let mut repo: Option<&str> = None;
    let mut selector: Option<&str> = None;
    let mut it = args.iter().copied();
    while let Some(a) = it.next() {
        if matches!(a, "--repo" | "-R") {
            repo = it.next();
        } else if let Some(v) = a.strip_prefix("--repo=") {
            repo = Some(v);
        } else if matches!(a, "--body" | "-b" | "--body-file" | "-F") {
            it.next();
        } else if !a.starts_with('-') && selector.is_none() {
            selector = Some(a);
        }
    }
    let selector = selector?;
    if let Some(t) = url_target(selector) {
        return Some(t);
    }
    let repo = repo.or(default_repo)?;
    is_repo(repo).then_some(())?;
    Some((repo.to_string(), selector.parse().ok()?))
}

impl Ledger {
    pub(crate) fn of(store: &CrewStore) -> Self {
        Self {
            path: store.review_ledger_path(),
        }
    }

    fn load(&self) -> Vec<Line> {
        jsonl::read_lines(&self.path)
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn append(&self, lines: &[Line]) -> io::Result<()> {
        let texts: Vec<String> = lines
            .iter()
            .map(|l| serde_json::to_string(l).unwrap_or_default())
            .collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        jsonl::append_lines(&self.path, &refs, true)?;
        let _ = jsonl::trim_to_tail(&self.path, MAX_BYTES, MAX_BYTES / 2, None);
        Ok(())
    }

    /// Write down that `crewmate`'s task `task` is about to post a review of `repo#number`, the highest review id being
    /// `after`.
    pub(crate) fn intend(
        &self,
        crewmate: &str,
        task: &str,
        repo: &str,
        number: u64,
        after: u64,
        at: u64,
    ) -> io::Result<()> {
        let _held = LOCK.lock();
        let id = self
            .load()
            .iter()
            .filter_map(|l| match l {
                Line::Intent { id, .. } => Some(*id),
                Line::Review { .. } => None,
            })
            .max()
            .map_or(1, |m| m + 1);
        self.append(&[Line::Intent {
            id,
            crewmate: crewmate.to_string(),
            task: task.to_string(),
            repo: repo.to_ascii_lowercase(),
            number,
            after,
            at,
        }])
    }

    /// Give the reviews of `repo#number` that exist now (`reviews`, as GitHub lists them) to the crewmates whose calls
    /// made them. `login` is the account hostd acts as.
    pub(crate) fn settle(&self, repo: &str, number: u64, reviews: &[Value], login: &str, now: u64) {
        if login.is_empty() {
            return;
        }
        let repo = repo.to_ascii_lowercase();
        let _held = LOCK.lock();
        let lines = self.load();
        let mut given: HashSet<u64> = HashSet::new();
        let mut used: HashSet<u64> = HashSet::new();
        let mut intents: Vec<(u64, &str, u64)> = vec![];
        for l in &lines {
            match l {
                Line::Review { id, intent, .. } => {
                    given.insert(*id);
                    used.insert(*intent);
                }
                Line::Intent {
                    id,
                    crewmate,
                    repo: r,
                    number: n,
                    after,
                    at,
                    ..
                } if *r == repo
                    && *n == number
                    && now.saturating_sub(*at) <= INTENT_WINDOW_SECS =>
                {
                    intents.push((*id, crewmate.as_str(), *after));
                }
                Line::Intent { .. } => {}
            }
        }
        intents.retain(|(id, ..)| !used.contains(id));
        let mut candidates: Vec<&Value> = reviews
            .iter()
            .filter(|r| {
                r["user"]["login"]
                    .as_str()
                    .is_some_and(|u| u.eq_ignore_ascii_case(login))
                    && r["id"].as_u64().is_some_and(|id| !given.contains(&id))
                    && r["node_id"].as_str().is_some_and(|n| !n.is_empty())
            })
            .collect();
        candidates.sort_by_key(|r| r["id"].as_u64());
        let mut new = vec![];
        for r in candidates {
            let (id, node) = (
                r["id"].as_u64().unwrap_or_default(),
                r["node_id"].as_str().unwrap_or_default(),
            );
            let hint = hint_of(r["body"].as_str().unwrap_or_default());
            let eligible: Vec<&(u64, &str, u64)> = intents
                .iter()
                .filter(|(i, c, after)| {
                    id > *after && !used.contains(i) && hint.is_none_or(|h| h == *c)
                })
                .collect();
            let Some(&&(intent, crewmate, _)) = eligible.first() else {
                continue;
            };
            if eligible.iter().any(|(_, c, _)| *c != crewmate) {
                continue;
            }
            used.insert(intent);
            new.push(Line::Review {
                id,
                node_id: node.to_string(),
                crewmate: crewmate.to_string(),
                repo: repo.clone(),
                number,
                intent,
            });
        }
        if new.is_empty() {
            return;
        }
        if let Err(e) = self.append(&new) {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot record the reviews of {repo}#{number}: {e}");
        }
    }

    /// The reviews of `repo#number` hostd saw `crewmate` post: `(id, node id)`.
    pub(crate) fn of_crewmate(
        &self,
        crewmate: &str,
        repo: &str,
        number: u64,
    ) -> Vec<(u64, String)> {
        let repo = repo.to_ascii_lowercase();
        let _held = LOCK.lock();
        self.load()
            .into_iter()
            .filter_map(|l| match l {
                Line::Review {
                    id,
                    node_id,
                    crewmate: c,
                    repo: r,
                    number: n,
                    ..
                } if c == crewmate && r == repo && n == number => Some((id, node_id)),
                _ => None,
            })
            .collect()
    }
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Write down the reviews `call` posts, before it runs: one intent per pull request it names. A pull request whose reviews
/// cannot be read is not written down (nothing it posts counts as evidence).
pub(crate) async fn note(
    ledger: &Ledger,
    api: &dyn GithubApi,
    call: &Call<'_>,
    default_repo: Option<&str>,
    crewmate: &str,
    task: &str,
) {
    for (repo, number) in targets(call, default_repo) {
        let after = match read_reviews(api, &repo, number).await {
            Ok(reviews) => reviews
                .iter()
                .filter_map(|r| r["id"].as_u64())
                .max()
                .unwrap_or(0),
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: cannot read the reviews of {repo}#{number} for {crewmate}: {e}"
                );
                continue;
            }
        };
        if let Err(e) = ledger.intend(crewmate, task, &repo, number, after, now_secs()) {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot record that {crewmate} reviews {repo}#{number}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let tmp = tempfile::tempdir().unwrap();
        let l = Ledger {
            path: tmp.path().join("reviews.jsonl"),
        };
        (tmp, l)
    }

    fn review(id: u64, login: &str, body: &str) -> Value {
        json!({"id": id, "node_id": format!("PRR_{id}"), "user": {"login": login}, "body": body})
    }

    fn mine(l: &Ledger, crewmate: &str) -> Vec<u64> {
        l.of_crewmate(crewmate, "Acme/App", 7)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    #[test]
    fn a_review_two_crewmates_could_each_have_made_is_nobodys() {
        let (_t, l) = ledger();
        l.intend("ana", "t1", "acme/app", 7, 10, NOW).unwrap();
        l.intend("bob", "t2", "acme/app", 7, 10, NOW).unwrap();
        l.settle("acme/app", 7, &[review(11, "crew", "")], "crew", NOW);
        assert!(mine(&l, "ana").is_empty() && mine(&l, "bob").is_empty());
        // Each of the two reviews that come next has its own call to be matched with, but the first stays nobody's.
        l.settle(
            "acme/app",
            7,
            &[review(11, "crew", ""), review(12, "crew", "")],
            "crew",
            NOW,
        );
        assert!(mine(&l, "ana").is_empty() && mine(&l, "bob").is_empty());
    }

    #[test]
    fn a_review_is_given_once_to_the_one_call_that_covers_it() {
        let (_t, l) = ledger();
        l.intend("ana", "t1", "acme/app", 7, 10, NOW).unwrap();
        let both = [review(11, "crew", ""), review(12, "crew", "")];
        l.settle("acme/app", 7, &both, "crew", NOW);
        // One call, one review: the second is no call's.
        assert_eq!(mine(&l, "ana"), [11]);
        l.settle("acme/app", 7, &both, "crew", NOW);
        assert_eq!(mine(&l, "ana"), [11]);
        // An earlier review (id below the mark) was never this call's.
        l.intend("ana", "t1", "acme/app", 7, 12, NOW).unwrap();
        l.settle("acme/app", 7, &[review(9, "crew", "")], "crew", NOW);
        assert_eq!(mine(&l, "ana"), [11]);
    }

    #[test]
    fn only_the_account_hostd_acts_as_can_post_a_crewmates_review() {
        let (_t, l) = ledger();
        l.intend("ana", "t1", "acme/app", 7, 10, NOW).unwrap();
        let stranger = review(11, "stranger", "<!-- atlas-crew:reviewer=ana -->");
        l.settle("acme/app", 7, &[stranger], "crew", NOW);
        assert!(mine(&l, "ana").is_empty());
        // Without the login hostd acts as, nothing is anyone's.
        l.settle("acme/app", 7, &[review(12, "crew", "")], "", NOW);
        assert!(mine(&l, "ana").is_empty());
    }

    #[test]
    fn a_marker_naming_another_crewmate_does_not_make_a_review_hers_or_his() {
        let (_t, l) = ledger();
        l.intend("ana", "t1", "acme/app", 7, 10, NOW).unwrap();
        l.settle(
            "acme/app",
            7,
            &[review(11, "crew", "<!-- atlas-crew:reviewer=bob -->")],
            "crew",
            NOW,
        );
        assert!(mine(&l, "ana").is_empty() && mine(&l, "bob").is_empty());
    }

    #[test]
    fn a_review_long_after_the_call_is_not_the_calls() {
        let (_t, l) = ledger();
        l.intend("ana", "t1", "acme/app", 7, 10, NOW).unwrap();
        l.settle(
            "acme/app",
            7,
            &[review(11, "crew", "")],
            "crew",
            NOW + INTENT_WINDOW_SECS + 1,
        );
        assert!(mine(&l, "ana").is_empty());
    }

    #[test]
    fn the_record_survives_a_restart_and_is_per_pull_request() {
        let (t, l) = ledger();
        l.intend("ana", "t1", "acme/app", 7, 10, NOW).unwrap();
        l.settle("acme/app", 7, &[review(11, "crew", "")], "crew", NOW);
        let again = Ledger {
            path: t.path().join("reviews.jsonl"),
        };
        assert_eq!(mine(&again, "ana"), [11]);
        assert!(again.of_crewmate("ana", "acme/app", 8).is_empty());
        assert!(again.of_crewmate("ana", "other/app", 7).is_empty());
    }

    #[test]
    fn a_review_call_names_its_pull_request_or_it_is_not_noted() {
        let call = |cmd: &str| {
            let input = json!({ "command": cmd });
            targets(
                &Call {
                    tool: "Bash",
                    input: &input,
                    work_dir: None,
                    no_auto: false,
                },
                Some("acme/app"),
            )
        };
        let one = vec![("acme/app".to_string(), 7)];
        assert_eq!(call("gh pr review 7 --approve -b ok"), one);
        assert_eq!(call("gh pr review 7 -R acme/app --approve"), one);
        assert_eq!(
            call("gh pr review https://github.com/acme/app/pull/7 -a"),
            one
        );
        assert_eq!(
            call("gh api -X POST repos/acme/app/pulls/7/reviews -f event=APPROVE"),
            one
        );
        assert!(call("gh api repos/acme/app/pulls/7/reviews").is_empty());
        assert!(call("gh pr view 7").is_empty());
        assert!(call("gh pr review --approve").is_empty());
    }
}
