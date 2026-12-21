//! The serde types of a policy file and the checks every rule passes before hostd stores or reads it.
//!
//! # File format
//!
//! ```json
//! {
//!   "version": 1,
//!   "rules": [
//!     {
//!       "id": "no-prod-deploy",
//!       "label": "Never deploy production",
//!       "match": { "argv_prefix": ["bun", "run", "deploy"] },
//!       "effect": "deny",
//!       "applies_to": { "origin": ["automatic", "delegated"], "engines": ["claude"] },
//!       "reason": "production is deployed by people"
//!     }
//!   ]
//! }
//! ```
//!
//! * `version`: `1`. A file with any other version is unreadable to this hostd (it fails closed, see the module
//!   docs of [`super`]), so a newer file never runs under a hostd that would misread it.
//! * `egress`: a crewmate's file only: what its processes may reach on the network (`ssh`, `deny_hosts`, `allow_ports`),
//!   documented in [`super::egress`].
//! * `capture_sandbox`: the crew's file only: `required` or `preferred` (the default). See [`CaptureSandbox`].
//! * `notify`: who hears what, read from the crew's file only (`crew.json`); the section is described in
//!   [`crate::crew::notify::policy`]. Left out, every default applies.
//! * `budget`: what a crewmate may spend, read from the crew's file and from a crewmate's (the narrower of each
//!   field wins); the section is described in [`crate::crew::budget`]. Left out, nothing is limited.
//! * `allow_unattended_engines`: `true` or left out (`false`). Read from the crew's file only: tasks that are not the
//!   owner's may run on an engine that cannot ask (`crew::runner::unattended`). `crew_policy_set` writes it.
//! * `delegation`: who may delegate to whom, read from the crew's file only; the section is described in
//!   [`super::delegation`]. Left out, every delegation waits for the owner.
//! * `id`: 1 to 64 characters of `A-Z a-z 0-9 . _ : -`, unique in its file. `default.` and `policy.` are
//!   hostd's own: shipped rules ([`super::defaults`]) and the rule that holds calls while a file is unreadable.
//! * `label`: a short name a person reads (optional). `reason`: what the agent is told when the rule denies a
//!   call and what the owner reads when it holds one (optional: a sentence naming the rule is used).
//! * `effect`: `deny` ends the call, `hold` asks a person, `allow` lets it run without the mode or a grant.
//! * `applies_to`: which tasks the rule is about. `origin` is one of [`Origin`] or a list; `engines` lists
//!   engine kinds (`claude`, `omp`, `codex`, `opencode`). A field left out means every one.
//! * `match`: what the call must be. Every field given must hold (`and`); a field with several values holds
//!   when any of them does (`or`). A rule with an empty `match` is about every call.
//!   * `tool`: the tool's name, a glob without regard to case (`Bash`, `mcp__atlas__*`).
//!   * `argv_prefix`: a command that starts with these words. The program is compared by its file name
//!     (`/usr/bin/git` is `git`); the other words are exact. Wrappers are read through first (see
//!     [`super::command`]): `sudo git push origin main` is the command `git push origin main`.
//!   * `command_words`: a command that holds all of these words, in any order and any place, exact: the
//!     program, its arguments and the words inside a quoted argument (`ssh host 'systemctl restart api'`
//!     holds `systemctl`).
//!   * `paths`: globs (`*` stays inside a folder, `**` crosses folders; a glob with no `/` is compared with the
//!     file name only). A path the call names: the edit tools' files, the words of a command that look like a
//!     path and the files it redirects to or from; relative paths are taken from the crewmate's work tree.
//!   * `hosts`: globs, without regard to case, for a host a command reaches: a URL, `user@host:path` (scp,
//!     rsync, git over ssh) and the host argument of `ssh`.
//!   * `builtin`: names of checks hostd implements (`destructive`, `protected_push`), see [`Builtin`].
//! * `class`: a label for the tool-call journal (`crew::journal`), not a decision: `external` says that a call this
//!   rule matches acts outside the work tree (a deploy script, an internal API), so after a crash the task is told
//!   to check it before repeating it (`"class": "external"` with `"match": {"argv_prefix": ["./ship.sh"]}`). It
//!   applies whatever the rule's `effect` is, to every task `applies_to` names, and can only raise what the
//!   built-in list says (`journal::classify`), never lower it. A file with a `class` is unreadable to a hostd older
//!   than this field, like any new key (it fails closed).
//!
//! * `conditions`: on a `hold` that matches `builtin: ["pr_merge"]`, evidence that turns the hold into an allow for one
//!   call: `checks`, `review`, `labels`, `paths` (see [`super::conditions`]). hostd reads the pull request when the call is
//!   made; any condition false, or any read failing, holds the call and the card names the condition. A file with
//!   `conditions` is unreadable to a hostd older than this field, like any new key (it fails closed).
//!
//! The wire name of the field `matcher` is `match`. Any key not listed here makes the file invalid.

use serde::{Deserialize, Deserializer, Serialize};

/// What a rule does to a call it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Effect {
    /// The call runs without asking, whatever the mode (unless a deny or hold matches it too).
    Allow,
    /// A person decides, whatever the mode.
    Hold,
    /// The call ends; the agent reads the rule's reason.
    Deny,
}

impl Effect {
    /// Higher is more restrictive: the most restrictive matching rule wins.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Effect::Allow => 1,
            Effect::Hold => 2,
            Effect::Deny => 3,
        }
    }
}

/// How the task that made a call was started: who stands behind its prompt. Stored on the task (`Task::started_by`),
/// so a rule can treat a nightly schedule differently from the owner typing a prompt.
///
/// The origin is decided where the task is made, from the connection or the trigger, never from anything the
/// task says about itself:
///
/// | origin      | the task was started by                                                                          |
/// |-------------|--------------------------------------------------------------------------------------------------|
/// | `owner`     | a person: `crewmate_task` from Desktop, a paired phone or a linked Telegram chat                 |
/// | `automatic` | something the owner configured: a schedule, an interval, a routine, a file or service trigger    |
/// | `delegated` | another crewmate: `crewmate_task` from a `crewmate:<id>` connection, a crewmate chain trigger    |
/// | `stranger`  | text a stranger can write: a GitHub event, a webhook body                                        |
///
/// `owner` is what a task with no stored origin is (every task written before the field existed). A task marked
/// `no_auto` is a `stranger` task whatever else it says. The run record (#684) extends this with the parent task
/// and the taint a task inherits; the origin of a derived task is the one its parent had unless the parent was
/// started by the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Owner,
    Automatic,
    Delegated,
    Stranger,
}

impl Origin {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Origin::Owner => "owner",
            Origin::Automatic => "automatic",
            Origin::Delegated => "delegated",
            Origin::Stranger => "stranger",
        }
    }
}

/// A check hostd implements, for what a pattern cannot say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Builtin {
    /// The call destroys data the way `approval::destructive` reads it (`rm -r`, a force push, `reset --hard`,
    /// `DROP TABLE` ...), through wrappers, `sh -c` and the package scripts it runs.
    Destructive,
    /// A `git push` to `main`, `master` or `release/*`, with `--force` (or a `+ref`), deleting such a branch,
    /// or with `--all` / `--mirror`. A push with no branch named goes to the branch that is checked out, which
    /// for a crewmate is its task branch: the rule does not follow it.
    ProtectedPush,
    /// A merge of a pull request by `gh`: `gh pr merge`, `gh api` with a method that is not GET (explicit, or implied
    /// by `-f`, `-F`, `--raw-field`, `--field`, `--input`) on `.../pulls/<n>/merge`, or a GraphQL
    /// `mergePullRequest` / `enablePullRequestAutoMerge`. Other `gh api` calls (comments, reads) do not match.
    PrMerge,
    /// A GraphQL `gh api` call whose query comes from a file or stdin (`-F query=@m.graphql`, `--input`): the
    /// matcher cannot read it, so it may be a merge. Meant to hold, for a person to decide.
    UnreadableGraphql,
    /// A command that starts a program which executes what it is given on stdin: a shell or interpreter with no
    /// script or `-c`/`-e` text, a database client with no query, `ssh host` with no remote command (`policy::stdin`).
    /// For the engines that have a tool that types into a running process behind their gate (`stdin_tool`).
    StdinInterpreter,
    /// A command that starts a coding agent (`codex`, `opencode`, `claude`, `omp`), by its program name or through
    /// `npx`, `bunx`, `pnpm dlx`... of its package (`policy::nested`).
    NestedEngine,
}

/// `match`: see the module docs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Match {
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub tool: Vec<String>,
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub command_words: Vec<String>,
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub argv_prefix: Vec<String>,
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub paths: Vec<String>,
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub hosts: Vec<String>,
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub builtin: Vec<Builtin>,
}

/// `applies_to`: see the module docs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppliesTo {
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub origin: Vec<Origin>,
    #[serde(
        default,
        deserialize_with = "list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub engines: Vec<String>,
}

/// One rule of a policy file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, rename = "match")]
    pub matcher: Match,
    pub effect: Effect,
    #[serde(default)]
    pub applies_to: AppliesTo,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// What the tool-call journal makes of a call this rule matches (see the module docs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<crate::crew::journal::Class>,
    /// Evidence that turns this `hold` into an allow for one call (`crew::policy::conditions`). The rule must match
    /// `builtin: ["pr_merge"]`; the owner's files only (a repository's rules cannot carry it).
    #[serde(
        default,
        skip_serializing_if = "super::conditions::Conditions::is_empty"
    )]
    pub conditions: super::conditions::Conditions,
}

/// A policy file: `{version, rules, egress?, capture_sandbox?, notify?, budget?, allow_unattended_engines?, grant_ttl_minutes?, delegation?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct File {
    #[serde(default = "current")]
    pub version: u32,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// What the crewmate may reach on the network (a crewmate's own file only, see [`super::egress`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<super::egress::Egress>,
    /// The crew's file only: `required` refuses a capture whose Chromium could not start in its own sandbox; `preferred`
    /// (or left out) lets it run without and says so in the audit (`capture_sandbox`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_sandbox: Option<CaptureSandbox>,
    /// Who hears what (`crew::notify`): read from the crew's file only. Absent: the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<crate::crew::notify::policy::Policy>,
    /// What the crew, or one crewmate, may spend (`crew::budget`): read from the crew's file and the crewmate's. Absent:
    /// no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Box<crate::crew::budget::Limits>>,
    /// Only read from the crew's file (`crew.json`): automatic, delegated and stranger tasks may run on an engine that
    /// cannot ask (`can_ask` false: its tool calls never reach the rules). Off when left out. See
    /// [`crate::crew::runner::unattended`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_unattended_engines: bool,
    /// How long "allow for this task" lasts, in minutes ([`GRANT_TTL_MIN`]..=[`GRANT_TTL_MAX`]); read from the crew's
    /// file only. Absent: [`crate::crew::approval_records::TTL_DEFAULT_MIN`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_ttl_minutes: Option<u32>,
    /// Who may delegate to whom (`crew::delegation`, [`super::delegation`]): read from the crew's file only. Absent: every
    /// delegation is held for the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<super::delegation::Delegation>,
}

/// How a held call waits (`approvals.json` beside the crew's policy file, never a key of it: a hostd from before this refuses a
/// policy file with a key it does not know, and every call would then wait for the owner): whether a held call may end the run and wait with nothing running, after how
/// long, and how long it waits at most.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Approvals {
    /// `suspend` (the default) or `live`: the old wait of at most 30 minutes with the agent running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    /// Seconds a held call waits with the agent running before the run ends (0 to [`SUSPEND_AFTER_MAX`]). Default
    /// [`SUSPEND_AFTER_DEFAULT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend_after_s: Option<u32>,
    /// Hours an unanswered suspended call waits before its task ends ([`EXPIRES_MIN`] to [`EXPIRES_MAX`]). Default
    /// [`EXPIRES_DEFAULT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_hours: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Hold {
    Suspend,
    Live,
}

pub(crate) const SUSPEND_AFTER_DEFAULT: u32 = 120;
pub(crate) const SUSPEND_AFTER_MAX: u32 = 1800;
pub(crate) const EXPIRES_DEFAULT: u32 = 72;
pub(crate) const EXPIRES_MIN: u32 = 1;
pub(crate) const EXPIRES_MAX: u32 = 336;

impl Approvals {
    pub(crate) fn check(&self) -> Result<(), String> {
        if let Some(n) = self.suspend_after_s
            && n > SUSPEND_AFTER_MAX
        {
            return Err(format!(
                "suspend_after_s is {n}: it is 0 to {SUSPEND_AFTER_MAX}"
            ));
        }
        if let Some(n) = self.expires_hours
            && !(EXPIRES_MIN..=EXPIRES_MAX).contains(&n)
        {
            return Err(format!(
                "expires_hours is {n}: it is {EXPIRES_MIN} to {EXPIRES_MAX}"
            ));
        }
        Ok(())
    }
}

/// What `approvals.json` says, with the defaults filled in (`PolicyStore::approvals`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ApprovalsCfg {
    /// A held call may end the run.
    pub suspend: bool,
    /// How long it waits with the agent running first.
    pub after: std::time::Duration,
    /// How long it waits at most once suspended.
    pub expires: std::time::Duration,
}

/// `capture_sandbox` of the crew's policy file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CaptureSandbox {
    Required,
    Preferred,
}

/// The shortest and longest time to live of a task grant, in minutes.
pub(crate) const GRANT_TTL_MIN: u32 = 1;
pub(crate) const GRANT_TTL_MAX: u32 = 24 * 60;

/// The format [`File::version`] this hostd reads and writes.
pub(crate) const VERSION: u32 = 1;

fn current() -> u32 {
    VERSION
}

/// Most rules in one file, and the longest text in one field: a policy is read on every tool call.
pub(crate) const MAX_RULES: usize = 500;
const MAX_TEXT: usize = 2000;
const MAX_ID: usize = 64;
/// The ids hostd keeps for its own rules.
pub(crate) const RESERVED_PREFIXES: [&str; 2] = ["default.", "policy."];

impl File {
    pub(crate) fn new(rules: Vec<Rule>) -> Self {
        Self {
            version: VERSION,
            rules,
            egress: None,
            capture_sandbox: None,
            notify: None,
            budget: None,
            allow_unattended_engines: false,
            grant_ttl_minutes: None,
            delegation: None,
        }
    }

    /// Parse and check a file's bytes: what hostd reads from disk.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let file: File = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        file.check(false)?;
        Ok(file)
    }

    /// Check a file. `owner` rules (`allow_reserved`) may use hostd's reserved ids: only hostd's own defaults do.
    pub(crate) fn check(&self, allow_reserved: bool) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "version {} is not one this hostd reads (it reads {VERSION})",
                self.version
            ));
        }
        if let Some(n) = self.grant_ttl_minutes
            && !(GRANT_TTL_MIN..=GRANT_TTL_MAX).contains(&n)
        {
            return Err(format!(
                "grant_ttl_minutes is {n}: it is {GRANT_TTL_MIN} to {GRANT_TTL_MAX}"
            ));
        }
        if self.rules.len() > MAX_RULES {
            return Err(format!("a file holds at most {MAX_RULES} rules"));
        }
        if let Some(e) = &self.egress {
            e.check()?;
        }
        let mut seen = std::collections::HashSet::new();
        for (i, r) in self.rules.iter().enumerate() {
            r.check(allow_reserved)
                .map_err(|e| format!("rule {} ({:?}): {e}", i + 1, r.id))?;
            if !seen.insert(r.id.as_str()) {
                return Err(format!("rule {}: the id {:?} is used twice", i + 1, r.id));
            }
        }
        if let Some(n) = &self.notify {
            n.check().map_err(|e| format!("notify: {e}"))?;
        }
        if let Some(b) = &self.budget {
            b.check().map_err(|e| format!("budget: {e}"))?;
        }
        if let Some(d) = &self.delegation {
            d.check().map_err(|e| format!("delegation: {e}"))?;
        }
        Ok(())
    }
}

impl Rule {
    fn check(&self, allow_reserved: bool) -> Result<(), String> {
        if self.id.is_empty() || self.id.chars().count() > MAX_ID {
            return Err(format!("an id has 1 to {MAX_ID} characters"));
        }
        if !self
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
        {
            return Err("an id is made of letters, digits and . _ : -".into());
        }
        if !allow_reserved && RESERVED_PREFIXES.iter().any(|p| self.id.starts_with(p)) {
            return Err(format!(
                "ids starting with {} belong to hostd",
                RESERVED_PREFIXES.join(" or ")
            ));
        }
        for text in [&self.label, &self.reason] {
            if text.chars().count() > MAX_TEXT {
                return Err(format!(
                    "a label or reason has at most {MAX_TEXT} characters"
                ));
            }
        }
        let m = &self.matcher;
        let lists = [
            ("tool", &m.tool),
            ("command_words", &m.command_words),
            ("argv_prefix", &m.argv_prefix),
            ("paths", &m.paths),
            ("hosts", &m.hosts),
            ("engines", &self.applies_to.engines),
        ];
        for (name, values) in lists {
            if values.len() > 100
                || values
                    .iter()
                    .any(|v| v.is_empty() || v.chars().count() > MAX_TEXT)
            {
                return Err(format!(
                    "{name} holds up to 100 values of 1 to {MAX_TEXT} characters"
                ));
            }
        }
        self.conditions
            .check(self)
            .map_err(|e| format!("conditions: {e}"))?;
        // Compiling is what proves a glob is one.
        super::matching::Compiled::new(self).map(|_| ())
    }
}

/// A field that takes one value or a list: always read as a list.
fn list<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        One(T),
        Many(Vec<T>),
    }
    Ok(match OneOrMany::<T>::deserialize(d)? {
        OneOrMany::One(v) => vec![v],
        OneOrMany::Many(v) => v,
    })
}
