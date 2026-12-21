//! The `filters` of a `Github` automation: rules on the issue or pull request an event is about, applied in
//! `github_events::decide` before a task is queued, so an event they refuse starts no model turn (#1061).
//!
//! A rule is `{field, op, value}`; every rule must pass. `value` is a list and its entries are alternatives (`any_of`,
//! `is_one_of`, `contains` and `starts_with` need one to match, `none_of` needs none to). Fields:
//!
//! | field         | ops                      | read from                                   |
//! |---------------|--------------------------|---------------------------------------------|
//! | `labels`      | `any_of`, `none_of`      | the issue or PR (`labels[].name`)           |
//! | `author`      | `is_one_of`, `none_of`   | its opener's login                          |
//! | `title`       | `contains`, `starts_with`| its title                                   |
//! | `draft`       | `is` (`true` / `false`)  | a PR's `draft`                              |
//! | `head_branch` | `starts_with`, `is_one_of`| a PR's head branch                         |
//! | `base_branch` | `is_one_of`, `starts_with`| the branch a PR merges into                |
//! | `workflow`    | `is_one_of`, `none_of`   | a `workflow_run`'s name or workflow file    |
//! | `conclusion`  | `is_one_of`, `none_of`   | a `workflow_run`'s conclusion               |
//! | `environment` | `is_one_of`, `none_of`   | a `deployment_status`'s environment         |
//! | `state`       | `is_one_of`, `none_of`   | a `deployment_status`'s state               |
//!
//! `head_branch` is also a run's branch and a deployment's ref.
//!
//! A rule about something the event's subject does not have (a branch of an issue, `draft` of an issue, the title of a
//! check that belongs to no PR) is not applied: `head_branch` narrows the pull request events of an automation that
//! also listens to issues. Labels, logins and titles compare without regard to case, branches exactly. A rule this
//! build does not know never passes.

use serde_json::Value;

use crate::crew::store::GithubFilter;

const FIELDS: &[(&str, &[&str])] = &[
    ("labels", &["any_of", "none_of"]),
    ("author", &["is_one_of", "none_of"]),
    ("title", &["contains", "starts_with"]),
    ("draft", &["is"]),
    ("head_branch", &["starts_with", "is_one_of"]),
    ("base_branch", &["is_one_of", "starts_with"]),
    ("workflow", &["is_one_of", "none_of"]),
    ("conclusion", &["is_one_of", "none_of"]),
    ("environment", &["is_one_of", "none_of"]),
    ("state", &["is_one_of", "none_of"]),
];

const MAX_RULES: usize = 20;
const MAX_VALUES: usize = 20;
const MAX_VALUE_LEN: usize = 200;

/// A refusal to save `filters`, in words for the person who wrote them.
pub(crate) fn validate(filters: &[GithubFilter]) -> Result<(), String> {
    if filters.len() > MAX_RULES {
        return Err(format!("github filters: at most {MAX_RULES} rules"));
    }
    for f in filters {
        let Some((_, ops)) = FIELDS.iter().find(|(name, _)| *name == f.field) else {
            let names: Vec<&str> = FIELDS.iter().map(|(n, _)| *n).collect();
            return Err(format!(
                "unknown github filter field: {} (use {})",
                f.field,
                names.join(", ")
            ));
        };
        if !ops.contains(&f.op.as_str()) {
            return Err(format!(
                "github filter {}: unknown op {} (use {})",
                f.field,
                f.op,
                ops.join(", ")
            ));
        }
        if f.value.is_empty() || f.value.len() > MAX_VALUES {
            return Err(format!(
                "github filter {}: needs 1 to {MAX_VALUES} values",
                f.field
            ));
        }
        if f.value
            .iter()
            .any(|v| v.trim().is_empty() || v.len() > MAX_VALUE_LEN)
        {
            return Err(format!(
                "github filter {}: a value must not be empty or longer than {MAX_VALUE_LEN} characters",
                f.field
            ));
        }
        if f.field == "draft" && !matches!(f.value.as_slice(), [v] if v == "true" || v == "false") {
            return Err("github filter draft: the value is true or false".into());
        }
    }
    Ok(())
}

/// What the rules are asked about: the issue or pull request an event is about, as far as the event says. `None` is
/// "not a thing this subject has", which a rule on it skips.
#[derive(Debug, Default)]
pub(crate) struct Subject {
    labels: Vec<String>,
    title: Option<String>,
    author: Option<String>,
    draft: Option<bool>,
    head: Option<String>,
    base: Option<String>,
    /// A workflow run's display name and file name: a rule on `workflow` passes when either matches.
    workflows: Vec<String>,
    conclusion: Option<String>,
    environment: Option<String>,
    state: Option<String>,
}

impl Subject {
    /// An issue or PR object (`issues/<n>`, `pulls/<n>` or an item of `pulls?state=open`): labels, title, opener, and
    /// for a PR whether it is a draft. A REST PR object also names both branches; an issue object does not.
    pub(crate) fn of(obj: &Value) -> Self {
        let name = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
        Self {
            labels: obj["labels"]
                .as_array()
                .into_iter()
                .flatten()
                // The REST API lists `{name}` objects; a delivery's label may be a bare string in older payloads.
                .filter_map(|l| name(&l["name"]).or_else(|| name(l)))
                .collect(),
            title: name(&obj["title"]),
            author: name(&obj["user"]["login"]),
            draft: obj["draft"].as_bool(),
            head: name(&obj["head"]["ref"]),
            base: name(&obj["base"]["ref"]),
            ..Self::default()
        }
    }

    /// A completed workflow run: its names, conclusion and branch.
    pub(crate) fn workflow_run(
        workflows: Vec<String>,
        conclusion: &str,
        branch: Option<&str>,
    ) -> Self {
        Self {
            workflows,
            conclusion: Some(conclusion.to_string()),
            head: branch.map(String::from),
            ..Self::default()
        }
    }

    /// A deployment status: environment, state and the ref that was deployed.
    pub(crate) fn deployment(
        environment: Option<&str>,
        state: &str,
        git_ref: Option<&str>,
    ) -> Self {
        Self {
            environment: environment.map(String::from),
            state: Some(state.to_string()),
            head: git_ref.map(String::from),
            ..Self::default()
        }
    }

    /// The branches as an event or a check run names them, for a subject whose object has none.
    pub(crate) fn branches(mut self, head: Option<&str>, base: Option<&str>) -> Self {
        self.head = head.map(String::from).or(self.head);
        self.base = base.map(String::from).or(self.base);
        self
    }
}

/// Whether `subject` passes every rule of `filters`.
pub(crate) fn passes(filters: &[GithubFilter], subject: &Subject) -> bool {
    filters.iter().all(|f| rule(f, subject))
}

fn rule(f: &GithubFilter, s: &Subject) -> bool {
    let (vals, op) = (&f.value, f.op.as_str());
    match f.field.as_str() {
        "labels" => {
            let hit = s
                .labels
                .iter()
                .any(|l| vals.iter().any(|v| v.eq_ignore_ascii_case(l)));
            match op {
                "any_of" => hit,
                "none_of" => !hit,
                _ => false,
            }
        }
        "author" => s.author.as_deref().is_none_or(|a| text(op, a, vals, true)),
        "title" => s.title.as_deref().is_none_or(|t| text(op, t, vals, true)),
        "head_branch" => s.head.as_deref().is_none_or(|b| text(op, b, vals, false)),
        "base_branch" => s.base.as_deref().is_none_or(|b| text(op, b, vals, false)),
        "workflow" => {
            s.workflows.is_empty() || {
                let hit = s
                    .workflows
                    .iter()
                    .any(|w| vals.iter().any(|v| v.eq_ignore_ascii_case(w)));
                match op {
                    "is_one_of" => hit,
                    "none_of" => !hit,
                    _ => false,
                }
            }
        }
        "conclusion" => s
            .conclusion
            .as_deref()
            .is_none_or(|c| text(op, c, vals, true)),
        "environment" => s
            .environment
            .as_deref()
            .is_none_or(|e| text(op, e, vals, true)),
        "state" => s.state.as_deref().is_none_or(|e| text(op, e, vals, true)),
        "draft" => {
            op == "is"
                && s.draft
                    .is_none_or(|d| vals.first().is_some_and(|v| (v == "true") == d))
        }
        _ => false,
    }
}

fn text(op: &str, subject: &str, vals: &[String], any_case: bool) -> bool {
    let fold = |s: &str| {
        if any_case {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    let subject = fold(subject);
    let mut vals = vals.iter().map(|v| fold(v));
    match op {
        "contains" => vals.any(|v| subject.contains(&v)),
        "starts_with" => vals.any(|v| subject.starts_with(&v)),
        "is_one_of" => vals.any(|v| subject == v),
        "none_of" => !vals.any(|v| subject == v),
        _ => false,
    }
}
