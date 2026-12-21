//! A hold that resolves on evidence (#1325): `conditions` on a `hold` rule that matches `builtin: ["pr_merge"]`.
//!
//! ```json
//! {
//!   "id": "merge-when-proven",
//!   "match": { "builtin": ["pr_merge"] },
//!   "effect": "hold",
//!   "conditions": {
//!     "checks": "required_green",
//!     "review": { "by_crewmate": "ana" },
//!     "labels": { "all_of": ["risk:low"] },
//!     "paths": { "none_of": ["migrations/**", "**/auth/**"] }
//!   }
//! }
//! ```
//!
//! When the call is made, hostd reads the pull request the command names from GitHub ([`GithubApi::rest_get`]) and checks
//! every condition the rule gives. All true: the hold becomes an allow for that call, and the audit says which conditions
//! passed. One false, or any read that fails: the call is held for a person as before, and the card names the condition
//! that did not hold. Nothing here denies a call and nothing here loosens a rule that is not a conditional hold.
//!
//! * `checks: "required_green"`: every check run of the head commit completed with `success`, `neutral` or `skipped`, the
//!   commit's legacy status (when it has one) is `success`, and every check the base branch requires is among them
//!   ([`crate::crew::github::checks::passed`], the same test `ci_passed` triggers use).
//! * `review: {by_crewmate: <id>}`: the latest review that hostd itself saw that crewmate post is `APPROVED` and was made on
//!   the head commit that is about to be merged (a push after it voids it). Every crewmate of a server writes to GitHub as
//!   the same login, so nothing in a review's text or author proves who wrote it (a marker in the body is a hint for
//!   people, never evidence, and a stranger's approval is not the crewmate's whatever it says): the evidence is
//!   [`crate::crew::reviewed`], the review ids hostd recorded when that crewmate's own `gh pr review` / `gh api` call ran. The
//!   crewmate that is merging never counts as its own reviewer. GitHub takes no approval from a pull request's author, and
//!   a crewmate's pull request is authored by the account every crewmate writes as, so such a pull request never passes
//!   this condition: the card says so.
//! * `labels: {all_of: [...]}`: the pull request has every one of these labels (names without regard to case).
//! * `paths: {none_of: [...]}`: no file the pull request changes (a rename counts both names) matches these globs. The
//!   globs are those of `match.paths`: `*` stays inside a folder, `**` crosses folders, a glob with no `/` is compared with
//!   the file name only.
//!
//! **Which calls can pass.** hostd must know exactly which pull request the call merges: `gh pr merge <number|url>` and
//! `gh api -X PUT repos/<owner>/<repo>/pulls/<n>/merge`, in one call that merges one pull request. A merge by branch name,
//! with no argument, `--auto` (it merges later, on evidence nobody read) or `--admin` (it skips what the conditions rely
//! on), a GraphQL mutation and `bun run pr:merge` are held: the card says why. A task whose prompt came from text a
//! stranger or an end user can write ([`Task::untrusted`](crate::crew::store::Task::untrusted)) never passes by conditions.
//!
//! The conditions are the owner's: a repository's own rules (`.atlas/crew.yaml`) cannot carry them, and a shipped hold other
//! than `default.pr-merge` (a destructive command next to the merge, for instance) is never lifted by them.

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::command::{Cmd, read_call};
use super::matching::{self, GhApi};
use super::rule::{Builtin, Effect, Rule};
use super::{Hit, project_key};
use crate::crew::approval::Call;
use crate::crew::github::GithubApi;
use crate::crew::github::checks::{self, RequiredCache};
use crate::crew::reviewed::{self, Ledger};

/// The id of the shipped hold the owner's conditional hold may lift.
pub(crate) const LIFTABLE: &str = "default.pr-merge";

/// Most globs and labels a rule carries, and the longest one.
const MAX_ITEMS: usize = 100;
const MAX_TEXT: usize = 256;
/// Pages read of a pull request's files and reviews (100 each): a pull request with more is not read to the end, so it holds.
const MAX_PAGES: usize = 30;
const PER_PAGE: usize = 100;

/// `checks`: the one thing it can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Checks {
    RequiredGreen,
}

/// `review`: whose approval the pull request needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Review {
    pub by_crewmate: String,
}

/// `labels`: what the pull request must carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Labels {
    pub all_of: Vec<String>,
}

/// `paths`: what the pull request must not touch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Paths {
    pub none_of: Vec<String>,
}

/// `conditions`: see the module docs. Every field given must hold (`and`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Conditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Labels>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Paths>,
}

impl Conditions {
    pub(crate) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// What a rule with conditions must be: a hold on a merge, with conditions that are well formed.
    pub(crate) fn check(&self, rule: &Rule) -> Result<(), String> {
        if self.is_empty() {
            return Ok(());
        }
        if rule.effect != Effect::Hold {
            return Err("conditions turn a hold into an allow: only a hold carries them".into());
        }
        if !rule.matcher.builtin.contains(&Builtin::PrMerge) {
            return Err(
                "conditions are read from a pull request: the rule must match builtin pr_merge"
                    .into(),
            );
        }
        let items = |name: &str, values: &[String]| {
            if values.is_empty()
                || values.len() > MAX_ITEMS
                || values
                    .iter()
                    .any(|v| v.trim().is_empty() || v.chars().count() > MAX_TEXT)
            {
                return Err(format!(
                    "conditions.{name} holds 1 to {MAX_ITEMS} values of 1 to {MAX_TEXT} characters"
                ));
            }
            Ok(())
        };
        if let Some(r) = &self.review
            && (r.by_crewmate.is_empty()
                || r.by_crewmate.chars().count() > 64
                || !r
                    .by_crewmate
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
        {
            return Err(
                "conditions.review.by_crewmate is a crewmate id (letters, digits and . _ -)".into(),
            );
        }
        if let Some(l) = &self.labels {
            items("labels.all_of", &l.all_of)?;
        }
        if let Some(p) = &self.paths {
            items("paths.none_of", &p.none_of)?;
            PathGlobs::new(&p.none_of)?;
        }
        Ok(())
    }

    /// The names of the conditions given, in the order they are read.
    fn names(&self) -> Vec<&'static str> {
        let mut out = vec![];
        if self.checks.is_some() {
            out.push("checks");
        }
        if self.review.is_some() {
            out.push("review");
        }
        if self.labels.is_some() {
            out.push("labels");
        }
        if self.paths.is_some() {
            out.push("paths");
        }
        out
    }
}

/// One conditional hold that matched the call, and what reading the pull request found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lift {
    /// The id of the rule.
    pub rule: String,
    pub conditions: Conditions,
    /// `None` until the pull request was read.
    pub evidence: Option<Evidence>,
}

/// Why one condition did not hold. A client words it from `code` and `args` in the user's language (the catalogs of the
/// desktop and the phone have one message per code); `why` is the English sentence for the audit and machine output, never
/// translated.
///
/// Codes: `task_untrusted`, `merge_admin`, `merge_auto`, `merge_graphql`, `merge_unreadable`, `pr_unreadable {reason}`,
/// `pr_no_head`, `pr_not_open {state}`, `pr_head_moved {said, head}`, `checks_not_green {failing}`, `checks_pending`,
/// `review_self {crewmate}`, `review_missing {crewmate}`, `review_by_author {crewmate}`, `review_not_approved {crewmate}`,
/// `review_on_old_head {crewmate, head}`, `label_missing {label}`, `path_changed {path}`, `path_changed_more {count}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub code: &'static str,
    pub args: Value,
    pub why: String,
}

fn failure(code: &'static str, args: Value, why: impl Into<String>) -> Failure {
    Failure {
        code,
        args,
        why: why.into(),
    }
}

/// A read of GitHub that failed: every condition that needed it is held with the cause GitHub (or hostd) gave.
fn unreadable(reason: String) -> Failure {
    let why = reason.clone();
    failure("pr_unreadable", json!({"reason": reason}), why)
}

/// What was found for one rule's conditions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Evidence {
    /// `owner/repo#number`, when the call named one.
    pub pr: Option<String>,
    /// The head commit the evidence is about.
    pub head: Option<String>,
    pub passed: Vec<&'static str>,
    /// The conditions that did not hold: `(name, why)`. A condition can fail for more than one reason (two labels missing).
    pub failed: Vec<(&'static str, Failure)>,
}

impl Lift {
    pub(crate) fn new(rule: &Rule) -> Self {
        Self {
            rule: rule.id.clone(),
            conditions: rule.conditions.clone(),
            evidence: None,
        }
    }

    /// `{rule, required, pr?, head?, passed?, failed?: [{condition, code, args, why}]}`: the card's and the audit's view. Without `passed` and `failed` the
    /// pull request has not been read (a dry run, a call no one has made yet).
    pub(crate) fn value(&self) -> Value {
        let mut v = json!({"rule": self.rule, "required": self.conditions});
        if let Some(e) = &self.evidence {
            v["passed"] = json!(e.passed);
            v["failed"] = json!(
                e.failed
                    .iter()
                    .map(|(c, f)| json!({"condition": c, "code": f.code, "args": f.args, "why": f.why}))
                    .collect::<Vec<_>>()
            );
            if let Some(pr) = &e.pr {
                v["pr"] = json!(pr);
            }
            if let Some(h) = &e.head {
                v["head"] = json!(h);
            }
        }
        v
    }
}

/// The pull request a merge call names.
#[derive(Debug, PartialEq, Eq)]
struct Target {
    repo: String,
    number: u64,
    /// `--match-head-commit` / `-f sha=`: the commit the caller says it merges.
    head: Option<String>,
}

pub(crate) fn is_repo(s: &str) -> bool {
    let mut parts = s.split('/');
    let ok = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    matches!((parts.next(), parts.next(), parts.next()), (Some(o), Some(r), None) if ok(o) && ok(r))
}

/// `owner/repo` of a GitHub URL's path.
pub(crate) fn url_target(url: &str) -> Option<(String, u64)> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut p = rest.trim_end_matches('/').split('/');
    let (owner, repo, kind, n) = (p.next()?, p.next()?, p.next()?, p.next()?);
    let repo = format!("{owner}/{repo}");
    (kind == "pull" && is_repo(&repo)).then_some(())?;
    Some((repo, n.parse().ok()?))
}

const ADMIN: &str = "--admin merges past the rules the conditions rely on: a person decides";
const AUTO: &str = "--auto merges later, when nobody has read the evidence: a person decides";
const GRAPHQL: &str = "a GraphQL merge cannot be read: a person decides";

/// The failure of a merge hostd cannot read: the three that a person can fix by changing the command have a code of their own.
fn merge_failure(why: String) -> Failure {
    let code = match why.as_str() {
        ADMIN => "merge_admin",
        AUTO => "merge_auto",
        GRAPHQL => "merge_graphql",
        _ => "merge_unreadable",
    };
    failure(code, json!({}), why)
}

/// The pull request `cmd` (a merge, [`matching::pr_merge`]) names, or why it cannot be read.
fn target(cmd: &Cmd, default_repo: Option<&str>) -> Result<Target, String> {
    let args: Vec<&str> = cmd.argv[1..].iter().map(String::as_str).collect();
    match args.as_slice() {
        ["pr", "merge", rest @ ..] => pr_merge_target(rest, default_repo),
        ["api", rest @ ..] => api_target(rest),
        _ => Err("this is not a merge hostd can read".into()),
    }
}

fn pr_merge_target(args: &[&str], default_repo: Option<&str>) -> Result<Target, String> {
    let mut repo: Option<String> = None;
    let mut head: Option<String> = None;
    let mut selector: Option<&str> = None;
    let mut it = args.iter().copied();
    while let Some(a) = it.next() {
        let value = |it: &mut std::iter::Copied<std::slice::Iter<'_, &str>>,
                     inline: Option<&str>| {
            inline
                .map(str::to_string)
                .or_else(|| it.next().map(str::to_string))
                .ok_or_else(|| format!("{a} has no value"))
        };
        if a == "--admin" {
            return Err(ADMIN.into());
        }
        if a == "--auto" {
            return Err(AUTO.into());
        }
        if let Some(long) = a.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            match name {
                "repo" => repo = Some(value(&mut it, inline)?),
                "match-head-commit" => head = Some(value(&mut it, inline)?),
                "body" | "body-file" | "subject" | "author-email" => {
                    value(&mut it, inline)?;
                }
                "squash" | "merge" | "rebase" | "delete-branch" | "disable-auto" => {}
                _ => return Err(format!("hostd does not read the flag --{name}")),
            }
        } else if a.starts_with('-') && a.len() > 1 {
            let flags: Vec<char> = a[1..].chars().collect();
            for (i, f) in flags.iter().enumerate() {
                match f {
                    's' | 'm' | 'r' | 'd' => {}
                    'R' | 'b' | 'F' | 't' | 'A' => {
                        let rest: String = flags[i + 1..].iter().collect();
                        let v = value(&mut it, (!rest.is_empty()).then_some(rest.as_str()))?;
                        if *f == 'R' {
                            repo = Some(v);
                        }
                        break;
                    }
                    _ => return Err(format!("hostd does not read the flag -{f}")),
                }
            }
        } else if selector.replace(a).is_some() {
            return Err("this merges more than one pull request".into());
        }
    }
    let selector = selector
        .ok_or("the merge names no pull request: use gh pr merge <number>, so hostd can read it")?;
    let (repo, number) = if let Some((url_repo, n)) = url_target(selector) {
        if repo.as_deref().is_some_and(|r| r != url_repo) {
            return Err("--repo and the pull request URL name different repositories".into());
        }
        (url_repo, n)
    } else if let Ok(n) = selector.parse::<u64>() {
        let repo = repo
            .or_else(|| default_repo.map(str::to_string))
            .ok_or("the merge names no repository and the crewmate's project is not on GitHub")?;
        (repo, n)
    } else {
        return Err(format!(
            "the merge names {selector:?}, not a pull request number or URL: use gh pr merge <number>"
        ));
    };
    if !is_repo(&repo) {
        return Err(format!("{repo:?} is not a GitHub repository (owner/repo)"));
    }
    Ok(Target { repo, number, head })
}

fn api_target(args: &[&str]) -> Result<Target, String> {
    let api = GhApi::read(args);
    if api.graphql {
        return Err(GRAPHQL.into());
    }
    if api.method.as_deref() != Some("PUT") {
        return Err("the merge call is not a PUT of pulls/<n>/merge".into());
    }
    let (repo, number) = api
        .merge_path()
        .ok_or("the call does not name repos/<owner>/<repo>/pulls/<number>/merge")?;
    if !is_repo(&repo) {
        return Err(format!("{repo:?} is not a GitHub repository (owner/repo)"));
    }
    Ok(Target {
        repo,
        number,
        head: api.param("sha").map(str::to_string),
    })
}

/// What `call` merges: exactly one pull request, named in a way hostd can read.
fn merge_of(call: &Call, default_repo: Option<&str>) -> Result<Target, Failure> {
    let reading = read_call(call);
    let mut merges = reading.cmds.iter().filter(|c| matching::pr_merge(c));
    let Some(merge) = merges.next() else {
        return Err(merge_failure(
            "this call is not a merge hostd can read the pull request of".into(),
        ));
    };
    if merges.next().is_some() {
        return Err(merge_failure(
            "this call merges more than one pull request".into(),
        ));
    }
    target(merge, default_repo).map_err(merge_failure)
}

/// The globs of `paths.none_of`, as `match.paths` reads them.
struct PathGlobs {
    whole: GlobSet,
    names: GlobSet,
}

impl PathGlobs {
    fn new(patterns: &[String]) -> Result<Self, String> {
        let build = |with_slash: bool| -> Result<GlobSet, String> {
            let mut b = GlobSetBuilder::new();
            for p in patterns.iter().filter(|p| p.contains('/') == with_slash) {
                let g: Glob = GlobBuilder::new(p)
                    .literal_separator(true)
                    .build()
                    .map_err(|e| format!("path {p:?} is not a glob: {}", e.kind()))?;
                b.add(g);
            }
            b.build().map_err(|e| e.to_string())
        };
        Ok(Self {
            whole: build(true)?,
            names: build(false)?,
        })
    }

    fn matches(&self, path: &str) -> bool {
        self.whole.is_match(path)
            || self
                .names
                .is_match(std::path::Path::new(path).file_name().unwrap_or_default())
    }
}

/// What reading GitHub gave for one pull request, read once however many conditions ask.
struct Reader<'a> {
    api: &'a dyn GithubApi,
    target: &'a Target,
    pr: Value,
    files: Option<Result<Vec<String>, String>>,
    reviews: Option<Result<Vec<Value>, String>>,
}

impl Reader<'_> {
    fn head(&self) -> &str {
        self.pr["head"]["sha"].as_str().unwrap_or_default()
    }

    async fn files(&mut self) -> Result<&[String], String> {
        if self.files.is_none() {
            let (api, t, total) = (
                self.api,
                self.target,
                self.pr["changed_files"].as_u64().unwrap_or(0) as usize,
            );
            self.files = Some(read_files(api, t, total).await);
        }
        self.files
            .as_ref()
            .unwrap()
            .as_ref()
            .map(Vec::as_slice)
            .map_err(Clone::clone)
    }

    async fn reviews(&mut self) -> Result<&[Value], String> {
        if self.reviews.is_none() {
            self.reviews =
                Some(reviewed::read_reviews(self.api, &self.target.repo, self.target.number).await);
        }
        self.reviews
            .as_ref()
            .unwrap()
            .as_ref()
            .map(Vec::as_slice)
            .map_err(Clone::clone)
    }
}

async fn read_files(api: &dyn GithubApi, t: &Target, total: usize) -> Result<Vec<String>, String> {
    let mut files = vec![];
    let mut listed = 0;
    for page in 1..=MAX_PAGES {
        let body = api
            .rest_get(
                &t.repo,
                &format!("pulls/{}/files?per_page={PER_PAGE}&page={page}", t.number),
            )
            .await?;
        let got = body
            .as_array()
            .ok_or("the files of the pull request are not a list")?;
        listed += got.len();
        for f in got {
            files.extend(f["filename"].as_str().map(str::to_string));
            files.extend(f["previous_filename"].as_str().map(str::to_string));
        }
        if got.len() < PER_PAGE {
            // A list shorter than the count GitHub gave is a list that was cut: never a pass.
            return if listed < total {
                Err(format!(
                    "GitHub listed {listed} of the {total} files the pull request changes"
                ))
            } else {
                Ok(files)
            };
        }
    }
    Err(format!(
        "the pull request changes more than {} files, more than hostd reads",
        MAX_PAGES * PER_PAGE
    ))
}

/// Whether the latest review that hostd recorded `crewmate` posting (`mine`: review ids) says something (an approval, a
/// request for changes, a dismissal) and is an approval of `head`.
fn approved_by(
    reviews: &[Value],
    mine: &[(u64, String)],
    crewmate: &str,
    head: &str,
    author_is_crew: bool,
) -> Result<(), Failure> {
    let who = json!({"crewmate": crewmate});
    let mut mine: Vec<&Value> = reviews
        .iter()
        .filter(|r| {
            r["id"].as_u64().is_some_and(|id| {
                mine.iter()
                    .any(|(i, node)| *i == id && r["node_id"].as_str() == Some(node))
            }) && matches!(
                r["state"].as_str(),
                Some("APPROVED" | "CHANGES_REQUESTED" | "DISMISSED")
            )
        })
        .collect();
    // GitHub ids grow with time.
    mine.sort_by_key(|r| r["id"].as_u64());
    let Some(last) = mine.last() else {
        return Err(if author_is_crew {
            failure(
                "review_by_author",
                who,
                format!(
                    "hostd has not seen {crewmate} approve this pull request, and it cannot: the pull request is by the account every crewmate writes as, and GitHub takes no approval from a pull request's author"
                ),
            )
        } else {
            failure(
                "review_missing",
                who,
                format!("hostd has not seen {crewmate} review this pull request"),
            )
        });
    };
    if last["state"] != "APPROVED" {
        return Err(failure(
            "review_not_approved",
            who,
            format!("the latest review of {crewmate} does not approve it"),
        ));
    }
    if last["commit_id"].as_str() != Some(head) {
        return Err(failure(
            "review_on_old_head",
            json!({"crewmate": crewmate, "head": short(head)}),
            format!(
                "{crewmate} approved an earlier commit than the head ({}): the pull request changed after the review",
                short(head)
            ),
        ));
    }
    Ok(())
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Evaluate every conditional hold of `hit` against the pull request `call` merges, for the crewmate `crewmate` (who is
/// making the call; it is never its own reviewer). Returns the hit as an allow when every condition of every rule holds,
/// else the hold with the conditions that failed in its reason and its evidence. `untrusted` (a task a stranger's or an end
/// user's text started or reached) never passes.
pub(crate) async fn evaluate(
    api: &dyn GithubApi,
    mut hit: Hit,
    call: &Call<'_>,
    default_repo: Option<&str>,
    crewmate: &str,
    untrusted: bool,
    ledger: &Ledger,
) -> Hit {
    let target = if untrusted {
        Err(failure(
            "task_untrusted",
            json!({}),
            "this task started from, or read, text a stranger or an end user can write: it never passes by conditions",
        ))
    } else {
        merge_of(call, default_repo)
    };
    let mut cache = RequiredCache::new();
    for lift in &mut hit.conditions {
        lift.evidence = Some(match &target {
            Err(why) => Evidence {
                failed: lift
                    .conditions
                    .names()
                    .into_iter()
                    .map(|c| (c, why.clone()))
                    .collect(),
                ..Evidence::default()
            },
            Ok(t) => judge(api, t, &lift.conditions, crewmate, ledger, &mut cache).await,
        });
    }
    hit.settle()
}

/// Read the pull request and test `conditions` on it.
async fn judge(
    api: &dyn GithubApi,
    t: &Target,
    conditions: &Conditions,
    crewmate: &str,
    ledger: &Ledger,
    cache: &mut RequiredCache,
) -> Evidence {
    let mut ev = Evidence {
        pr: Some(format!("{}#{}", t.repo, t.number)),
        ..Evidence::default()
    };
    let pr = match api.rest_get(&t.repo, &format!("pulls/{}", t.number)).await {
        Ok(pr) => pr,
        Err(e) => {
            let f = failure(
                "pr_unreadable",
                json!({"reason": e}),
                format!("GitHub did not answer for the pull request: {e}"),
            );
            ev.failed = conditions
                .names()
                .into_iter()
                .map(|c| (c, f.clone()))
                .collect();
            return ev;
        }
    };
    let mut r = Reader {
        api,
        target: t,
        pr,
        files: None,
        reviews: None,
    };
    let head = r.head().to_string();
    let author = r.pr["user"]["login"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    ev.head = (!head.is_empty()).then(|| head.clone());
    // Whatever the conditions say, the pull request must be one that can be merged as it was read.
    let state = r.pr["state"].as_str().unwrap_or_default().to_string();
    let base = r.pr["base"]["ref"].as_str().unwrap_or_default().to_string();
    let unusable = if head.is_empty() || base.is_empty() {
        Some(failure(
            "pr_no_head",
            json!({}),
            "GitHub's answer for the pull request has no head commit or base branch",
        ))
    } else if state != "open" {
        Some(failure(
            "pr_not_open",
            json!({"state": state}),
            format!("the pull request is {state}, not open"),
        ))
    } else {
        t.head.as_deref().filter(|said| *said != head).map(|said| {
            failure(
                "pr_head_moved",
                json!({"said": short(said), "head": short(&head)}),
                format!(
                    "the call merges {} but the head of the pull request is {}",
                    short(said),
                    short(&head)
                ),
            )
        })
    };
    if let Some(f) = unusable {
        ev.failed = conditions
            .names()
            .into_iter()
            .map(|c| (c, f.clone()))
            .collect();
        return ev;
    }
    let mut done = |name: &'static str, result: Result<(), Vec<Failure>>| match result {
        Ok(()) => ev.passed.push(name),
        Err(fs) => ev.failed.extend(fs.into_iter().map(|f| (name, f))),
    };
    if conditions.checks.is_some() {
        let result = checks_green(api, t, &head, &base, cache).await;
        done("checks", result.map_err(|f| vec![f]));
    }
    if let Some(review) = &conditions.review {
        let result = if review.by_crewmate == crewmate {
            Err(failure(
                "review_self",
                json!({"crewmate": crewmate}),
                format!(
                    "{crewmate} is the crewmate that is merging: it cannot be its own reviewer"
                ),
            ))
        } else {
            match api.login().await {
                Err(e) => Err(unreadable(format!(
                    "GitHub did not say which account hostd acts as: {e}"
                ))),
                Ok(login) => {
                    let author_is_crew = author.eq_ignore_ascii_case(&login);
                    match r.reviews().await {
                        Err(e) => Err(unreadable(e)),
                        Ok(reviews) => {
                            ledger.settle(&t.repo, t.number, reviews, &login, reviewed::now_secs());
                            let mine = ledger.of_crewmate(&review.by_crewmate, &t.repo, t.number);
                            approved_by(reviews, &mine, &review.by_crewmate, &head, author_is_crew)
                        }
                    }
                }
            }
        };
        done("review", result.map_err(|f| vec![f]));
    }
    if let Some(labels) = &conditions.labels {
        let have: Vec<String> = r.pr["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["name"].as_str())
            .map(str::to_lowercase)
            .collect();
        let missing: Vec<&str> = labels
            .all_of
            .iter()
            .filter(|l| !have.contains(&l.to_lowercase()))
            .map(String::as_str)
            .collect();
        done(
            "labels",
            if missing.is_empty() {
                Ok(())
            } else {
                Err(missing
                    .into_iter()
                    .map(|l| {
                        failure(
                            "label_missing",
                            json!({"label": l}),
                            format!("the pull request lacks the label {l}"),
                        )
                    })
                    .collect())
            },
        );
    }
    if let Some(paths) = &conditions.paths {
        let result = match (PathGlobs::new(&paths.none_of), r.files().await) {
            (Err(e), _) | (_, Err(e)) => Err(vec![unreadable(e)]),
            (Ok(globs), Ok(files)) => {
                let hit: Vec<&str> = files
                    .iter()
                    .map(String::as_str)
                    .filter(|f| globs.matches(f))
                    .collect();
                if hit.is_empty() {
                    Ok(())
                } else {
                    let mut out: Vec<Failure> = hit
                        .iter()
                        .take(3)
                        .map(|p| {
                            failure(
                                "path_changed",
                                json!({"path": p}),
                                format!("the pull request changes {p}"),
                            )
                        })
                        .collect();
                    if hit.len() > 3 {
                        let more = hit.len() - 3;
                        out.push(failure(
                            "path_changed_more",
                            json!({"count": more}),
                            format!("the pull request changes {more} more files that match"),
                        ));
                    }
                    Err(out)
                }
            }
        };
        done("paths", result);
    }
    ev
}

async fn checks_green(
    api: &dyn GithubApi,
    t: &Target,
    head: &str,
    base: &str,
    cache: &mut RequiredCache,
) -> Result<(), Failure> {
    let runs = checks::check_runs(api, &t.repo, head)
        .await
        .map_err(unreadable)?;
    match checks::passed(api, &t.repo, base, head, &runs, cache)
        .await
        .map_err(unreadable)?
    {
        Some(_) => Ok(()),
        None => {
            let failed = checks::failed(&runs);
            let names: Vec<&str> = failed
                .iter()
                .map(|run| run["name"].as_str().unwrap_or("of the head commit"))
                .collect();
            Err(match names.first() {
                Some(first) => failure(
                    "checks_not_green",
                    json!({"failing": names}),
                    format!("the check {first} failed"),
                ),
                None => failure(
                    "checks_pending",
                    json!({}),
                    "the checks of the head commit have not all passed yet",
                ),
            })
        }
    }
}

/// The repository the crewmate's project is, as `owner/repo`, when it is on github.com.
pub(crate) fn repo_of_project(url: &str) -> Option<String> {
    project_key(url)?
        .strip_prefix("github.com/")
        .map(str::to_string)
}
