//! Policy as data in front of the permission mode (#681, ADR 0001).
//!
//! A permission mode (`ask`, `edits`, `bypass`) says how much a crewmate may do on its own; it cannot say "never
//! `bun run deploy` in ac". Rules hostd enforces can. They live in files hostd owns, next to the crew store and
//! apart from `crew.json` and `crewmate.json` (a rolled-back hostd rewrites those and drops fields it does not
//! know):
//!
//! ```text
//! <hostd dir>/crew/policy/crew.json                     every crewmate of the server
//! <hostd dir>/crew/policy/projects/<project key>.json   crewmates on one repository
//! <hostd dir>/crew/policy/teams/<team id>.json          the members of one team (`crew::store::org`, #698)
//! <hostd dir>/crew/policy/crewmates/<crewmate id>.json  one crewmate
//! ```
//!
//! The project key is the repository's normalized URL without its scheme (`github.com/codeatlasdev/ac`, see
//! [`project_key`]); in a file name `/` is written `%2F`. Files are written by hostd alone, 0600, in 0700
//! folders ([`PolicyStore::save`]): a crewmate's user can neither read nor change them, and the commands that
//! write them (`crew_policy_set`) refuse a connection that names itself `crewmate:<id>`. The format of a file and
//! of a rule is documented in [`rule`].
//!
//! # Evaluation
//!
//! [`approval::classify_under`](crate::crew::approval::classify_under) decides a call in this order, and the
//! first step that has an answer wins:
//!
//! 1. the **rails** (calls that write a protected path, tasks started by strangers' text): no rule loosens them;
//! 2. **deny** rules: the call ends and the agent reads the rule's reason;
//! 3. **hold** rules: a person decides, and "allow for this task" does not skip the rule;
//! 4. **allow** rules: the call runs, whatever the mode;
//! 5. the crewmate's **mode**;
//! 6. the task's **grants**;
//! 7. a **person**.
//!
//! Steps 2 to 4 are [`PolicyStore::verdict`]: the rules that apply to the task ([`Origin`], engine) and match the
//! call are collected from hostd's shipped [`defaults`], then `crew.json`, then the project file, then the
//! team file (when the crewmate is in a team, `rules` and `budget` only), then the crewmate file, then the repository's own rules ([`crate::crew::profile`], `repo`, held in memory for the task
//! that read them); **the most restrictive matching rule wins** (deny, then hold, then allow), the first of them
//! in that order on a tie. So a file can add restrictions anywhere and loosen only what no deny or hold names. One
//! exception: an `allow` the owner wrote (crew, project, team or crewmate file) lifts a shipped `hold` (`default.destructive`,
//! `default.pr-merge`, ...) when none of the owner's own rules holds or denies the call (#1296); a shipped `deny` never gives
//! way. **In Bypass** (`crew::bypass`) nothing waits for a person: only a `deny` of a file (the owner's, the repository's, a
//! delegating crewmate's) ends a call, and the rails, every hold and the shipped defaults do not. The repository's rules are deny and hold only: an allow there
//! never reaches this list.
//!
//! With no policy files only the shipped defaults exist, and they are about tasks the owner did not start by
//! hand, so a crewmate the owner drives behaves exactly as it did before policy.
//!
//! **Fail closed.** A file that exists and cannot be used (unreadable, not JSON, an unknown field or version, a rule
//! that does not check, larger than 256 KiB) holds every call it could have allowed: the verdict is a hold by the
//! rule `policy.unreadable`, after the deny and hold rules that still read. `crew_policy_get` reports the error and
//! a valid `crew_policy_set` repairs the file. A file of a project the crewmate is not on is not read. A crewmate whose
//! place cannot be read (its `org.json`, its group membership or its team's file, `CrewStore::try_team_of`) holds the same
//! way: the rules of the team it may be in might apply. A team's file is never deleted by hostd (team ids are not reused,
//! so the file left binds nobody and the owner's rules stay on disk).
//!
//! # For the next items
//!
//! * [`PolicyStore`]`::verdict(&Who, &Call) -> Option<`[`Hit`]`>` is the whole engine: A2 (profiles) writes
//!   project files with [`PolicyStore::save`]; A3 (origins) sets `Task::started_by` where a task is made and
//!   adds `applies_to`-style rules; A5 (approval records) stores [`Hit::event`] with the approval; D2 (the
//!   journal) classifies a call with [`PolicyStore::verdict`] plus [`matching::Subject`]'s read of the commands.
//! * A new kind of check is a [`rule::Builtin`] (hostd's code, named in a file); a new match field is a field of
//!   [`rule::Match`] and a clause of `matching::Compiled::matches`. Both stay additive: a file with a field an
//!   older hostd does not know fails closed there.
//! * The audit of a decision carries `rule` (the id) and, for a call a rule decided alone, `source: "policy"`;
//!   a held call answered by a person keeps `source: "person"` and the `rule` that held it.

pub(crate) mod command;
pub(crate) mod conditions;
pub(crate) mod defaults;
pub(crate) mod delegation;
pub(crate) mod egress;
pub(crate) mod matching;
pub(crate) mod nested;
pub(crate) mod rule;
pub(crate) mod stdin;
#[cfg(test)]
mod tests;

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::crew::approval::Call;
use crate::crew::store::groups::normalize_repo_url;
pub use rule::Origin;
pub(crate) use rule::{Effect, Rule};

/// The id of the hold hostd makes for a call when a policy file cannot be used.
pub(crate) const UNREADABLE: &str = "policy.unreadable";

/// The folder of the policy files under the crew store (`<hostd dir>/crew/`): it is not a crewmate.
pub(crate) const DIR: &str = "policy";
/// The longest policy file hostd reads.
const MAX_FILE: u64 = 256 * 1024;

/// Which file: the crew's, one project's (by [`project_key`]), one team's (by id) or one crewmate's (by id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scope {
    Crew,
    Project(String),
    Team(String),
    Crewmate(String),
}

impl Scope {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Scope::Crew => "crew",
            Scope::Project(_) => "project",
            Scope::Team(_) => "team",
            Scope::Crewmate(_) => "crewmate",
        }
    }

    pub(crate) fn id(&self) -> Option<&str> {
        match self {
            Scope::Crew => None,
            Scope::Project(k) | Scope::Team(k) | Scope::Crewmate(k) => Some(k),
        }
    }
}

/// The key of a project: its repository URL, normalized, without the scheme (`github.com/codeatlasdev/ac`).
/// `None` for a URL that names no repository. GitHub names are not case sensitive, so a `github.com` key is lower
/// case: `CodeAtlasDev/AC` and `codeatlasdev/ac` are one project, and one file.
pub(crate) fn project_key(url: &str) -> Option<String> {
    let https = crate::crew::project::ssh_to_https(url.trim());
    let normalized = normalize_repo_url(&https).ok()?;
    let key = normalized.split_once("://")?.1;
    Some(if key.starts_with("github.com/") {
        key.to_ascii_lowercase()
    } else {
        key.to_string()
    })
}

/// What a call is judged for.
pub(crate) struct Who<'a> {
    pub origin: Origin,
    /// The engine kind of the crewmate, else its agent.
    pub engine: &'a str,
    pub crewmate: &'a str,
    /// [`project_key`] of the crewmate's Git project.
    pub project: Option<&'a str>,
    /// The task the call belongs to: the repository's own rules ([`PolicyStore::set_repo_rules`]) are the task's.
    pub task: Option<&'a str>,
}

/// The rule that decided a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub id: String,
    pub label: String,
    pub reason: String,
    pub effect: Effect,
    /// `default`, `crew`, `project`, `team`, `crewmate`, `repo` (the repository's `.atlas/crew.yaml`), `policy` for hostd's
    /// own rule about an unreadable file, `parent`: a rule of a crewmate that delegated the task (`crew::delegation`), or `task`: a
    /// read-only task's own flag (`crew::read_only`).
    pub scope: &'static str,
    /// The conditional holds (`conditions`, [`conditions`]) that stand between this call and an allow: set by the verdict,
    /// settled by [`conditions::evaluate`] when the call is made. Empty for every other hit.
    pub conditions: Vec<conditions::Lift>,
}

/// The rule of `rules` that decides `call` for a task of `origin` on `engine`, as a hit of the parent (a delegation's
/// inherited restrictions). A rule that cannot be compiled holds the call.
pub(crate) fn verdict_over(
    rules: &[Rule],
    origin: Origin,
    engine: &str,
    call: &Call,
) -> Option<Hit> {
    let ctx = matching::Context { origin, engine };
    match matching::best(rules.iter().map(|r| ("parent", r)), &ctx, call) {
        Ok(found) => found.map(Hit::found),
        Err(e) => Some(Hit::unreadable(&[e])),
    }
}

impl Hit {
    pub(crate) fn of(scope: &'static str, r: &Rule) -> Self {
        Self {
            id: r.id.clone(),
            label: r.label.clone(),
            reason: if r.reason.is_empty() {
                format!("the policy rule {} forbids this call", r.id)
            } else {
                r.reason.clone()
            },
            effect: r.effect,
            scope,
            conditions: vec![],
        }
    }

    /// The hit for what [`matching::best`] found: a conditional hold carries the conditions of every rule that holds the call.
    fn found(f: matching::Found<'_>) -> Self {
        let mut hit = Self::of(f.scope, f.rule);
        hit.conditions = f.lifts.iter().map(|r| conditions::Lift::new(r)).collect();
        hit
    }

    /// Whether conditions still stand between this hold and an allow (their evidence has not been read).
    pub(crate) fn pending_conditions(&self) -> bool {
        self.effect == Effect::Hold && self.conditions.iter().any(|l| l.evidence.is_none())
    }

    /// After [`conditions::evaluate`] read the evidence of every conditional rule: an allow when none failed (the rule that
    /// lifted the hold is the one the audit names), else the hold: the rule's own reason is untouched, and each condition
    /// that did not hold is in the evidence of [`Self::event`] with a `code` and `args` a client words in the user's language.
    pub(crate) fn settle(mut self) -> Self {
        if self.failed_conditions().next().is_none() {
            self.effect = Effect::Allow;
        }
        self
    }

    /// Every condition that did not hold, with the rule it belongs to.
    fn failed_conditions(
        &self,
    ) -> impl Iterator<Item = (&str, &'static str, &conditions::Failure)> {
        self.conditions.iter().flat_map(|l| {
            l.evidence
                .iter()
                .flat_map(move |e| e.failed.iter().map(move |(c, f)| (l.rule.as_str(), *c, f)))
        })
    }

    /// The reason in English for what reads text, not fields (the agent, a log): the rule's reason, then each condition that
    /// did not hold. A card never shows this: it words the conditions from their codes.
    pub(crate) fn reason_in_english(&self) -> String {
        let many = self.conditions.len() > 1;
        let failed: Vec<String> = self
            .failed_conditions()
            .map(|(rule, c, f)| {
                if many {
                    format!("{c} of {rule} ({})", f.why)
                } else {
                    format!("{c} ({})", f.why)
                }
            })
            .collect();
        if failed.is_empty() {
            return self.reason.clone();
        }
        let reason = self.reason.trim_end();
        let stop = if reason.ends_with(['.', '!', '?']) {
            ""
        } else {
            "."
        };
        format!("{reason}{stop} Conditions not met: {}.", failed.join("; "))
    }

    pub(crate) fn unreadable(why: &[String]) -> Self {
        Self {
            id: UNREADABLE.into(),
            label: "A policy file cannot be read".into(),
            reason: format!(
                "a policy file cannot be read ({}); every call waits for the owner until crew_policy_set writes it again",
                why.join("; ")
            ),
            effect: Effect::Hold,
            scope: "policy",
            conditions: vec![],
        }
    }

    /// `{id, label, reason, scope}`: what a client and the audit read of the rule.
    ///
    /// A conditional hold adds `conditions`: for each rule what it requires and, once the pull request was read, what passed
    /// and what failed, so the card names the condition that did not hold.
    pub(crate) fn event(&self) -> Value {
        let mut event =
            json!({"id": self.id, "label": self.label, "reason": self.reason, "scope": self.scope});
        if let Some(c) = self.conditions_value() {
            event["conditions"] = c;
        }
        event
    }

    /// `[{rule, required, passed?, failed?, pr?, head?}]` for the conditional holds of the call, `None` for any other hit.
    pub(crate) fn conditions_value(&self) -> Option<Value> {
        (!self.conditions.is_empty()).then(|| {
            Value::Array(
                self.conditions
                    .iter()
                    .map(conditions::Lift::value)
                    .collect(),
            )
        })
    }

    /// What the agent reads when the rule denies its call.
    pub(crate) fn feedback(&self) -> String {
        let name = if self.label.is_empty() {
            self.id.clone()
        } else {
            format!("{} \u{2014} {}", self.id, self.label)
        };
        let inherited = if self.scope == "parent" {
            " It is a rule of a crewmate that delegated this task to you: it binds you too."
        } else {
            ""
        };
        format!(
            "blocked by the server's policy (rule {name}): {}.{inherited} This is a rule, not a glitch: do not retry the same call; find another way or ask the user.",
            self.reason_in_english().trim_end_matches('.')
        )
    }
}

/// A policy file as it is on disk.
#[allow(clippy::large_enum_variant)] // one value per file read, matched and dropped: boxing the file would touch every reader
pub(crate) enum Loaded {
    Missing,
    Ok(rule::File),
    /// Exists, cannot be used: why.
    Unreadable(String),
}

/// A policy file that exists, for `crew_policy_get`.
pub(crate) struct Listed {
    pub scope: Scope,
    pub error: Option<String>,
}

/// The policy files of a hostd dir, and the rules the repositories of running tasks add.
pub(crate) struct PolicyStore {
    root: PathBuf,
    /// Where a crewmate's team is read from (`CrewStore::team_of`): the same files the crew store owns.
    store: crate::crew::store::CrewStore,
    /// What each running task's repository adds (`.atlas/crew.yaml`, deny and hold only), by task id: read when
    /// the task starts (`crate::crew::profile`), dropped when it ends. Never written to disk: the repository
    /// is read again at the next task.
    repo: parking_lot::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<Rule>>>>,
    /// Held by whoever reads a file and writes it back ([`PolicyStore::write_lock`]).
    write: parking_lot::Mutex<()>,
}

impl PolicyStore {
    pub(crate) fn new(hostd_dir: &Path) -> Self {
        Self {
            root: hostd_dir.join("crew").join(DIR),
            store: crate::crew::store::CrewStore::new(hostd_dir),
            repo: Default::default(),
            write: Default::default(),
        }
    }

    /// Held across load, edit and save by every writer of a policy file: two owner clients (or the desktop and the phone's
    /// relay) that write at once would otherwise each save what it loaded, and the second save would drop the first's
    /// change, a deny rule among them. [`PolicyStore::save`] does not take it: the caller holds it for the whole edit.
    pub(crate) fn write_lock(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.write.lock()
    }

    /// The rules `task`'s repository adds, until [`PolicyStore::forget_repo_rules`] (an empty list forgets them).
    pub(crate) fn set_repo_rules(&self, task: &str, rules: Vec<Rule>) {
        let mut map = self.repo.lock();
        if rules.is_empty() {
            map.remove(task);
        } else {
            map.insert(task.to_string(), std::sync::Arc::new(rules));
        }
    }

    /// Whether the rules of `task`'s repository are in force.
    #[cfg(all(test, unix))]
    pub(crate) fn has_repo_rules(&self, task: &str) -> bool {
        self.repo.lock().contains_key(task)
    }

    /// `task` ended: its repository's rules go with it.
    pub(crate) fn forget_repo_rules(&self, task: &str) {
        self.repo.lock().remove(task);
    }

    fn path(&self, scope: &Scope) -> PathBuf {
        match scope {
            Scope::Crew => self.root.join("crew.json"),
            Scope::Project(key) => self.root.join("projects").join(format!(
                "{}.json",
                key.replace('%', "%25").replace('/', "%2F")
            )),
            Scope::Team(id) => self.root.join("teams").join(format!("{id}.json")),
            Scope::Crewmate(id) => self.root.join("crewmates").join(format!("{id}.json")),
        }
    }

    /// Read one file.
    pub(crate) fn load(&self, scope: &Scope) -> Loaded {
        let path = self.path(scope);
        let file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
            Err(e) => return Loaded::Unreadable(format!("{}: {e}", path.display())),
        };
        let mut bytes = vec![];
        if let Err(e) = file.take(MAX_FILE + 1).read_to_end(&mut bytes) {
            return Loaded::Unreadable(format!("{}: {e}", path.display()));
        }
        if bytes.len() as u64 > MAX_FILE {
            return Loaded::Unreadable(format!(
                "{}: larger than {} KiB",
                path.display(),
                MAX_FILE / 1024
            ));
        }
        match rule::File::parse(&bytes) {
            Ok(f) => Loaded::Ok(f),
            Err(e) => Loaded::Unreadable(format!("{}: {e}", path.display())),
        }
    }

    /// Replace a file with `file` (already checked by the caller), owner-only, atomically. The folders are made
    /// 0700 on Unix: a crewmate's user cannot read or write the policy that binds it.
    pub(crate) fn save(&self, scope: &Scope, file: &rule::File) -> std::io::Result<()> {
        let path = self.path(scope);
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        let data = serde_json::to_vec_pretty(file)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::paths::write_private(&path, &data)
    }

    /// The `egress` section of crewmate `id`'s own file: `Ok(None)` when it has none (no file, or a file without it), an
    /// error when the file exists and cannot be used.
    pub(crate) fn egress_of(&self, id: &str) -> Result<Option<egress::Egress>, String> {
        match self.load(&Scope::Crewmate(id.to_string())) {
            Loaded::Missing => Ok(None),
            Loaded::Ok(f) => Ok(f.egress),
            Loaded::Unreadable(e) => Err(e),
        }
    }

    /// Whether the crew's policy says a capture must run in Chromium's own sandbox. A crew file that cannot be read says
    /// yes: the owner's wish is unknown and the sandbox is the safe answer.
    pub(crate) fn capture_sandbox_required(&self) -> bool {
        match self.load(&Scope::Crew) {
            Loaded::Missing => false,
            Loaded::Ok(f) => f.capture_sandbox == Some(rule::CaptureSandbox::Required),
            Loaded::Unreadable(_) => true,
        }
    }

    /// Who hears what: the `notify` section of the crew's file with its defaults filled in. A file that is missing,
    /// has no section, or cannot be read says the defaults (a notification is never held back by a policy file that
    /// is broken: `crew_policy_get` reports the error, and calls wait for the owner under `policy.unreadable`).
    pub(crate) fn notify_settings(&self) -> crate::crew::notify::policy::Settings {
        match self.load(&Scope::Crew) {
            Loaded::Ok(f) => {
                crate::crew::notify::policy::Settings::of(f.notify.unwrap_or_default())
            }
            Loaded::Missing | Loaded::Unreadable(_) => Default::default(),
        }
    }

    /// What may be spent: the `budget` section of the crew's file and of the crewmate's, the narrower of each field
    /// (`crew::budget`). A file that is missing, has no section or cannot be read limits nothing (`crew_policy_get`
    /// reports the error, and calls wait for the owner under `policy.unreadable`).
    pub(crate) fn budget(&self, crewmate_id: &str) -> crate::crew::budget::Limits {
        let section = |scope: Scope| match self.load(&scope) {
            Loaded::Ok(f) => f.budget.map(|b| *b).unwrap_or_default(),
            Loaded::Missing | Loaded::Unreadable(_) => Default::default(),
        };
        let crew = section(Scope::Crew);
        // A crewmate id is checked like the verdict does: it names a file.
        if crate::crew::store::groups::valid_id(crewmate_id) {
            // A team that cannot be read limits nothing here: its members' calls wait under `policy.unreadable` (`files_for`).
            let team = match self.store.try_team_of(crewmate_id) {
                Ok(Some(t)) => section(Scope::Team(t)),
                _ => Default::default(),
            };
            crew.tightest(&team)
                .tightest(&section(Scope::Crewmate(crewmate_id.to_string())))
        } else {
            crew
        }
    }

    /// Whether the crew's file lets tasks that are not the owner's run on an engine that cannot ask
    /// (`allow_unattended_engines`). A file that cannot be read says no: the refusal is the closed side.
    pub(crate) fn allow_unattended_engines(&self) -> bool {
        matches!(self.load(&Scope::Crew), Loaded::Ok(f) if f.allow_unattended_engines)
    }

    /// Who may delegate to whom: the `delegation` section of the crew's file (`delegation`), empty when the file is missing
    /// or has none. A file that exists and cannot be used is an `Err`, and the caller holds the delegation: the closed side.
    pub(crate) fn delegation(&self) -> Result<delegation::Delegation, String> {
        match self.load(&Scope::Crew) {
            Loaded::Ok(f) => Ok(f.delegation.unwrap_or_default()),
            Loaded::Missing => Ok(Default::default()),
            Loaded::Unreadable(e) => Err(e),
        }
    }

    /// `crewmate_id` was deleted: the delegation rules that name it go, and their ids are returned. A file that cannot be
    /// read is left as it is (the owner repairs it with `crew_policy_set`).
    pub(crate) fn forget_crewmate_in_delegation(
        &self,
        crewmate_id: &str,
    ) -> std::io::Result<Vec<String>> {
        let _write = self.write_lock();
        let Loaded::Ok(mut file) = self.load(&Scope::Crew) else {
            return Ok(vec![]);
        };
        let Some(section) = file.delegation.as_mut() else {
            return Ok(vec![]);
        };
        let removed: Vec<String> = section
            .rules
            .iter()
            .filter(|p| p.from == crewmate_id || p.to == crewmate_id)
            .map(|p| p.id.clone())
            .collect();
        if removed.is_empty() {
            return Ok(removed);
        }
        section
            .rules
            .retain(|p| p.from != crewmate_id && p.to != crewmate_id);
        if section.is_empty() {
            file.delegation = None;
        }
        self.save(&Scope::Crew, &file)?;
        Ok(removed)
    }

    /// The files that exist, with what is wrong with each one that cannot be read.
    pub(crate) fn list(&self) -> Vec<Listed> {
        let mut out = vec![];
        let mut add = |scope: Scope| {
            if let Loaded::Unreadable(e) = self.load(&scope) {
                out.push(Listed {
                    scope,
                    error: Some(e),
                });
            } else if !matches!(self.load(&scope), Loaded::Missing) {
                out.push(Listed { scope, error: None });
            }
        };
        add(Scope::Crew);
        for (sub, make) in [
            (
                "projects",
                (|k| Scope::Project(unescape(&k))) as fn(String) -> Scope,
            ),
            ("teams", Scope::Team),
            ("crewmates", Scope::Crewmate),
        ] {
            // tree-access: hostd's own policy folders under the hostd dir
            let Ok(rd) = std::fs::read_dir(self.root.join(sub)) else {
                continue;
            };
            let mut names: Vec<String> = rd
                .filter_map(|e| {
                    e.ok()?
                        .file_name()
                        .to_str()?
                        .strip_suffix(".json")
                        .map(String::from)
                })
                .collect();
            names.sort();
            for n in names {
                add(make(n));
            }
        }
        out
    }

    /// How long a task grant lasts: `grant_ttl_minutes` of the crew's file, else 30 minutes. A file that cannot be
    /// read gives the default (its rules fail closed; the time to live is not worth failing a call over).
    pub(crate) fn grant_ttl(&self) -> std::time::Duration {
        let minutes = match self.load(&Scope::Crew) {
            Loaded::Ok(f) => f.grant_ttl_minutes,
            _ => None,
        }
        .unwrap_or(crate::crew::approval_records::TTL_DEFAULT_MIN);
        std::time::Duration::from_secs(u64::from(minutes) * 60)
    }

    fn approvals_path(&self) -> PathBuf {
        self.root.join("approvals.json")
    }

    /// The owner's `approvals.json` (how a held call waits): `None` when there is none or it cannot be read. It is a file of
    /// its own, not a section of `crew.json`: a hostd from before it refuses a policy file with a key it does not know (every
    /// call would wait for the owner, whatever the mode) and never opens this one.
    pub(crate) fn load_approvals(&self) -> Option<rule::Approvals> {
        let bytes = std::fs::read(self.approvals_path()).ok()?;
        let a: rule::Approvals = serde_json::from_slice(&bytes).ok()?;
        a.check().ok()?;
        Some(a)
    }

    /// Replace `approvals.json` (already checked); the defaults remove the file.
    pub(crate) fn save_approvals(&self, a: &rule::Approvals) -> std::io::Result<()> {
        let path = self.approvals_path();
        if *a == rule::Approvals::default() {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        private_dir(&self.root)?;
        let data = serde_json::to_vec_pretty(a)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        crate::paths::write_private(&path, &data)
    }

    /// How a held call waits, from `approvals.json`: the defaults when it says nothing or cannot be read.
    pub(crate) fn approvals(&self) -> rule::ApprovalsCfg {
        let a = self.load_approvals().unwrap_or_default();
        rule::ApprovalsCfg {
            suspend: a.hold != Some(rule::Hold::Live),
            after: std::time::Duration::from_secs(u64::from(
                a.suspend_after_s.unwrap_or(rule::SUSPEND_AFTER_DEFAULT),
            )),
            expires: std::time::Duration::from_secs(
                u64::from(a.expires_hours.unwrap_or(rule::EXPIRES_DEFAULT)) * 3600,
            ),
        }
    }

    /// The files that apply to `who`, and what is wrong with the ones that cannot be used.
    fn files_for(&self, who: &Who) -> (Vec<(&'static str, rule::File)>, Vec<String>) {
        let mut scopes = vec![(Scope::Crew, "crew")];
        let mut broken = vec![];
        if let Some(k) = who.project {
            scopes.push((Scope::Project(k.to_string()), "project"));
        }
        // A pane key is the agent's own text: an id that is not one names no file.
        if crate::crew::store::groups::valid_id(who.crewmate) {
            // Only the team the crewmate is in now: a file of a team it left, or of one that is gone, binds nobody. Where
            // the crewmate's place cannot be read, its team's rules might apply: the calls wait like for a policy file
            // that cannot be read.
            match self.store.try_team_of(who.crewmate) {
                Ok(Some(team)) => scopes.push((Scope::Team(team), "team")),
                Ok(None) => {}
                Err(e) => broken.push(e),
            }
            scopes.push((Scope::Crewmate(who.crewmate.to_string()), "crewmate"));
        }
        let mut files = vec![];
        for (scope, name) in scopes {
            match self.load(&scope) {
                Loaded::Missing => {}
                Loaded::Ok(f) => files.push((name, f)),
                Loaded::Unreadable(e) => broken.push(e),
            }
        }
        (files, broken)
    }

    /// The class the rules label `call` with, for the tool-call journal (`Rule::class`). A file that cannot be read
    /// labels nothing (the verdict is where an unreadable file holds calls).
    pub(crate) fn label(&self, who: &Who, call: &Call) -> Option<crate::crew::journal::Class> {
        let (files, _) = self.files_for(who);
        let repo = who.task.and_then(|t| self.repo.lock().get(t).cloned());
        let rules = defaults::DEFAULTS
            .iter()
            .chain(files.iter().flat_map(|(_, f)| f.rules.iter()))
            .chain(repo.iter().flat_map(|rules| rules.iter()));
        let ctx = matching::Context {
            origin: who.origin,
            engine: who.engine,
        };
        matching::labelled(rules, &ctx, call).ok().flatten()
    }

    /// The `deny` and `hold` rules that bind a call of `who` beyond the shipped defaults: the crew's, the project's and the
    /// crewmate's files and the repository's own. A delegation copies them into the child (`run.inherited`), so what binds
    /// it is what bound its parent when it was made. `Err`: a file cannot be used, and the copy would be missing rules.
    pub(crate) fn restrictions(&self, who: &Who) -> Result<Vec<Rule>, String> {
        let (files, broken) = self.files_for(who);
        if !broken.is_empty() {
            return Err(broken.join("; "));
        }
        let repo = who.task.and_then(|t| self.repo.lock().get(t).cloned());
        Ok(files
            .iter()
            .flat_map(|(_, f)| f.rules.iter())
            .chain(repo.iter().flat_map(|rules| rules.iter()))
            .filter(|r| r.effect != Effect::Allow)
            .cloned()
            .collect())
    }

    /// The rule that decides `call`, if one does: see the module docs. `None`: no rule has a say, and the
    /// mode, the grants and a person decide as they did before policy.
    pub(crate) fn verdict(&self, who: &Who, call: &Call) -> Option<Hit> {
        self.judge(who, |rules| rules.verdict(call, true))
    }

    /// The rule that decides `call` when the shipped [`defaults`] have no say (Bypass, `crew::bypass`), and the one that
    /// decides with them ([`Self::verdict`]). Both from one read of the files.
    pub(crate) fn verdicts(&self, who: &Who, call: &Call) -> (Option<Hit>, Option<Hit>) {
        self.judge(who, |rules| {
            (rules.verdict(call, false), rules.verdict(call, true))
        })
    }

    fn judge<T>(&self, who: &Who, decide: impl FnOnce(&Rules) -> T) -> T {
        let (files, broken) = self.files_for(who);
        let repo = who.task.and_then(|t| self.repo.lock().get(t).cloned());
        decide(&Rules {
            files: &files,
            repo: repo.as_deref().map_or(&[], Vec::as_slice),
            broken: &broken,
            ctx: matching::Context {
                origin: who.origin,
                engine: who.engine,
            },
        })
    }
}

/// The rules that bind one task, as its files and its repository say now.
struct Rules<'a> {
    files: &'a [(&'static str, rule::File)],
    repo: &'a [Rule],
    broken: &'a [String],
    ctx: matching::Context<'a>,
}

impl Rules<'_> {
    fn verdict(&self, call: &Call, shipped: bool) -> Option<Hit> {
        let defaults: &[Rule] = if shipped { &defaults::DEFAULTS } else { &[] };
        let rules = defaults
            .iter()
            .map(|r| ("default", r))
            .chain(
                self.files
                    .iter()
                    .flat_map(|(name, f)| f.rules.iter().map(move |r| (*name, r))),
            )
            .chain(self.repo.iter().map(|r| ("repo", r)));
        let (hit, wrong) = match matching::best(rules, &self.ctx, call) {
            Ok(found) => (found.map(Hit::found), None),
            Err(e) => (None, Some(e)),
        };
        match hit {
            // Without the shipped rules this is Bypass, where a hold lets the call through as an allow does.
            Some(h) if h.effect == Effect::Deny || (shipped && h.effect == Effect::Hold) => Some(h),
            // A file that cannot be used may have held what an allow lets through.
            _ if wrong.is_some() || !self.broken.is_empty() => {
                let why: Vec<String> = self.broken.iter().cloned().chain(wrong).collect();
                Some(Hit::unreadable(&why))
            }
            hit => hit,
        }
    }
}

/// `dir` and its parents, made 0700 where they did not exist. The guarantee that a crewmate cannot read or change
/// the policy is Unix's: crewmates run as their own users only there (`store.isolated`, `spawn::layout` are Unix-only),
/// so on Windows the folder's per-user ACL is all there is and no further lockdown is needed or made.
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        // tree-access: hostd's own policy folders under the hostd dir
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        // tree-access: hostd's own policy folders under the hostd dir
        std::fs::create_dir_all(dir)
    }
}

/// A file name's `%2F` and `%25` back to `/` and `%`.
fn unescape(name: &str) -> String {
    name.replace("%2F", "/").replace("%25", "%")
}
