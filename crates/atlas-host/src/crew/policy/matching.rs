//! Does a rule match a call: the rule compiled (its globs), the call read once ([`Subject`]), and the order
//! rules decide in.

use std::cell::OnceCell;
use std::path::Path;

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};

use super::command::{Cmd, Reading, hosts_of, program_name, read_call};
use super::rule::{AppliesTo, Builtin, Effect, Origin, Rule};
use crate::crew::approval::{self, Call};

/// Who made the call: what `applies_to` is compared with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Context<'a> {
    pub origin: Origin,
    /// The engine kind of the crewmate (`claude`, `omp`, `codex`, `opencode`), else its agent.
    pub engine: &'a str,
}

/// A rule with its globs built. Building proves every glob of the rule is one (`Rule::check`).
pub(crate) struct Compiled<'r> {
    rule: &'r Rule,
    tool: Option<GlobSet>,
    /// Globs with a `/`, compared with the whole path.
    paths: Option<GlobSet>,
    /// Globs with no `/`, compared with the file name.
    names: Option<GlobSet>,
    hosts: Option<GlobSet>,
}

fn set<'a>(
    patterns: impl IntoIterator<Item = &'a String>,
    what: &str,
    build: impl Fn(&str) -> Result<Glob, globset::Error>,
) -> Result<Option<GlobSet>, String> {
    let mut b = GlobSetBuilder::new();
    let mut any = false;
    for p in patterns {
        b.add(build(p).map_err(|e| format!("{what} {p:?} is not a glob: {}", e.kind()))?);
        any = true;
    }
    if !any {
        return Ok(None);
    }
    b.build().map(Some).map_err(|e| e.to_string())
}

impl<'r> Compiled<'r> {
    pub(crate) fn new(rule: &'r Rule) -> Result<Self, String> {
        let m = &rule.matcher;
        let insensitive = |p: &str| GlobBuilder::new(p).case_insensitive(true).build();
        let path = |p: &str| GlobBuilder::new(p).literal_separator(true).build();
        Ok(Self {
            rule,
            tool: set(&m.tool, "tool", insensitive)?,
            paths: set(m.paths.iter().filter(|p| p.contains('/')), "path", path)?,
            names: set(m.paths.iter().filter(|p| !p.contains('/')), "path", path)?,
            hosts: set(&m.hosts, "host", insensitive)?,
        })
    }

    /// Whether the rule is about tasks like this one.
    fn applies(&self, ctx: &Context) -> bool {
        let AppliesTo { origin, engines } = &self.rule.applies_to;
        (origin.is_empty() || origin.contains(&ctx.origin))
            && (engines.is_empty() || engines.iter().any(|e| e.eq_ignore_ascii_case(ctx.engine)))
    }

    /// Whether `subject` is what `match` describes: every field given holds.
    fn matches(&self, subject: &Subject) -> bool {
        let m = &self.rule.matcher;
        if let Some(tool) = &self.tool
            && !tool.is_match(subject.call.tool)
        {
            return false;
        }
        if (self.paths.is_some() || self.names.is_some()) && !subject.names_a_path(self) {
            return false;
        }
        if m.builtin.contains(&Builtin::Destructive) && !subject.destructive() {
            return false;
        }
        let per_command =
            !(m.argv_prefix.is_empty() && m.command_words.is_empty() && m.hosts.is_empty())
                || m.builtin.contains(&Builtin::ProtectedPush)
                || m.builtin.contains(&Builtin::PrMerge)
                || m.builtin.contains(&Builtin::UnreadableGraphql)
                || m.builtin.contains(&Builtin::StdinInterpreter)
                || m.builtin.contains(&Builtin::NestedEngine);
        !per_command
            || subject
                .reading()
                .cmds
                .iter()
                .any(|c| self.command_matches(c))
    }

    fn command_matches(&self, cmd: &Cmd) -> bool {
        let m = &self.rule.matcher;
        if !m.argv_prefix.is_empty() {
            let p = &m.argv_prefix;
            let ok = cmd.argv.len() >= p.len()
                && cmd.program() == program_name(&p[0])
                && cmd.argv[1..p.len()] == p[1..];
            if !ok {
                return false;
            }
        }
        if !m.command_words.is_empty() {
            let program = cmd.program();
            let words: Vec<&str> = cmd.words().collect();
            if !m
                .command_words
                .iter()
                .all(|w| words.contains(&w.as_str()) || program == program_name(w))
            {
                return false;
            }
        }
        if let Some(hosts) = &self.hosts
            && !hosts_of(cmd).iter().any(|h| hosts.is_match(h))
        {
            return false;
        }
        (!m.builtin.contains(&Builtin::ProtectedPush) || protected_push(cmd))
            && (!m.builtin.contains(&Builtin::PrMerge) || pr_merge(cmd))
            && (!m.builtin.contains(&Builtin::UnreadableGraphql) || unreadable_graphql(cmd))
            && (!m.builtin.contains(&Builtin::StdinInterpreter) || super::stdin::matches(cmd))
            && (!m.builtin.contains(&Builtin::NestedEngine) || super::nested::matches(cmd))
    }
}

/// A call, read for matching: the commands it runs and the paths it names, computed the first time a rule needs
/// them (most calls never meet a rule that does).
pub(crate) struct Subject<'a> {
    call: &'a Call<'a>,
    reading: OnceCell<Reading>,
    paths: OnceCell<Vec<String>>,
}

impl<'a> Subject<'a> {
    pub(crate) fn new(call: &'a Call<'a>) -> Self {
        Self {
            call,
            reading: OnceCell::new(),
            paths: OnceCell::new(),
        }
    }

    pub(crate) fn reading(&self) -> &Reading {
        self.reading.get_or_init(|| read_call(self.call))
    }

    /// `approval::destructive`, and the same read of each command behind its wrappers and of the scripts run.
    fn destructive(&self) -> bool {
        approval::destructive(self.call) || {
            let r = self.reading();
            // A `cd` anywhere in the call: a relative path is not the work tree's any more (`approval::destructive_line`).
            let work = self.call.work_dir.filter(|_| {
                !r.cmds
                    .iter()
                    .any(|c| matches!(c.program().as_str(), "cd" | "pushd"))
            });
            r.cmds
                .iter()
                .any(|c| approval::destructive_command(&c.argv.join(" "), work))
                || r.scripts
                    .iter()
                    .any(|s| approval::destructive_line(s, self.call.work_dir))
        }
    }

    /// Every path the call names, as written, absolute and relative to the work tree.
    fn paths(&self) -> &[String] {
        self.paths.get_or_init(|| {
            let mut raw = approval::paths_of(self.call.input);
            for c in &self.reading().cmds {
                raw.extend(c.redirects.iter().cloned());
                for w in c.argv.iter().skip(1) {
                    // `--out=build/x` names `build/x`.
                    let w = w
                        .split_once('=')
                        .filter(|_| w.starts_with('-'))
                        .map_or(w.as_str(), |(_, v)| v);
                    if !w.starts_with('-') {
                        raw.push(w.to_string());
                    }
                }
            }
            let mut out = Vec::with_capacity(raw.len() * 2);
            for p in raw {
                if let Some(work) = self.call.work_dir
                    && !p.starts_with('~')
                    && !p.contains("://")
                {
                    let abs = approval::resolve(work, &p);
                    if let Ok(rel) = abs.strip_prefix(work) {
                        out.push(rel.to_string_lossy().into_owned());
                    }
                    out.push(abs.to_string_lossy().into_owned());
                }
                out.push(p);
            }
            out
        })
    }

    fn names_a_path(&self, rule: &Compiled) -> bool {
        self.paths().iter().any(|p| {
            rule.paths.as_ref().is_some_and(|s| s.is_match(p))
                || rule
                    .names
                    .as_ref()
                    .is_some_and(|s| s.is_match(Path::new(p).file_name().unwrap_or_default()))
        })
    }
}

/// A `git push` that reaches `main`, `master` or `release/*`, forces, or pushes every branch (`Builtin::ProtectedPush`).
fn protected_push(cmd: &Cmd) -> bool {
    if cmd.program() != "git" || cmd.argv.get(1).map(String::as_str) != Some("push") {
        return false;
    }
    let (mut forced, mut everything) = (false, false);
    let mut positional: Vec<&str> = vec![];
    let mut args = cmd.argv[2..].iter().map(String::as_str);
    while let Some(a) = args.next() {
        if a == "--" {
            positional.extend(args.by_ref());
        } else if let Some(long) = a.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            match name {
                "force" | "force-with-lease" | "force-if-includes" => forced = true,
                "all" | "mirror" => everything = true,
                // These take their value as the next word.
                "repo" | "receive-pack" | "exec" | "push-option" if !long.contains('=') => {
                    args.next();
                }
                _ => {}
            }
        } else if a.starts_with('-') && a.len() > 1 {
            forced |= a.contains('f');
            if a == "-o" {
                args.next();
            }
        } else {
            positional.push(a);
        }
    }
    // The first word is the remote; the rest name what is pushed (`src:dst`, `+src`, a branch).
    let refspecs = positional.get(1..).unwrap_or_default();
    forced
        || everything
        // The arguments come from a pipe: what is pushed is not in the command.
        || (cmd.fed && refspecs.is_empty())
        || refspecs.iter().any(|r| {
            let dst = r.rsplit_once(':').map_or(*r, |(_, d)| d);
            let dst = dst.strip_prefix("refs/heads/").unwrap_or(dst);
            r.starts_with('+') || matches!(dst, "main" | "master") || dst.starts_with("release/")
        })
}

/// What `gh api` is asked, read from its words.
#[derive(Default)]
pub(crate) struct GhApi {
    /// `-X`, `--method`: the method as written, upper case.
    pub(crate) method: Option<String>,
    /// `-f`, `-F`, `--field`, `--raw-field` (separate, attached, or `=`): `key=value`.
    params: Vec<String>,
    /// `--input`: the body is a file or stdin.
    pub(crate) input: bool,
    /// The endpoint words, query string and fragment cut, with no scheme or host.
    paths: Vec<String>,
    pub(crate) graphql: bool,
}

impl GhApi {
    pub(crate) fn read(args: &[&str]) -> Self {
        let mut api = GhApi {
            graphql: args.first() == Some(&"graphql"),
            ..Self::default()
        };
        let mut it = args.iter().copied();
        while let Some(a) = it.next() {
            if let Some(m) = a.strip_prefix("--method=") {
                api.method = Some(m.to_ascii_uppercase());
            } else if a == "--method" || a == "-X" {
                api.method = it.next().map(str::to_ascii_uppercase);
            } else if let Some(m) = a.strip_prefix("-X").filter(|m| !m.is_empty()) {
                api.method = Some(m.to_ascii_uppercase());
            } else if a == "--input" || a.starts_with("--input=") {
                api.input = true;
                if a == "--input" {
                    it.next();
                }
            } else if matches!(a, "-f" | "-F" | "--field" | "--raw-field") {
                api.params.extend(it.next().map(str::to_string));
            } else if let Some(kv) = ["--field=", "--raw-field="]
                .iter()
                .find_map(|p| a.strip_prefix(p))
            {
                api.params.push(kv.to_string());
            } else if !a.starts_with("--")
                && let Some(kv) = a.strip_prefix("-f").or_else(|| a.strip_prefix("-F"))
            {
                // pflag: `-fkey=value`.
                api.params.push(kv.to_string());
            } else if !a.starts_with('-') {
                api.paths.push(endpoint(a));
            }
        }
        api
    }

    /// gh sends POST as soon as it has a body, and GET otherwise; an explicit method wins.
    pub(crate) fn sends(&self) -> bool {
        match &self.method {
            Some(m) => m != "GET",
            None => self.input || !self.params.is_empty() || self.graphql,
        }
    }

    /// `owner/repo` and the number of the pull request an endpoint `repos/<owner>/<repo>/pulls/<n>/merge` names.
    pub(crate) fn merge_path(&self) -> Option<(String, u64)> {
        self.pulls_path("merge")
    }

    /// `owner/repo` and the number of the pull request an endpoint `repos/<owner>/<repo>/pulls/<n>/<leaf>` names.
    pub(crate) fn pulls_path(&self, leaf: &str) -> Option<(String, u64)> {
        self.paths.iter().find_map(|p| {
            let segs: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
            match segs.as_slice() {
                ["repos", owner, repo, "pulls", n, l] if *l == leaf => {
                    Some((format!("{owner}/{repo}"), n.parse().ok()?))
                }
                _ => None,
            }
        })
    }

    /// The value of a `-f`/`-F` field.
    pub(crate) fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find_map(|p| p.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
    }

    /// The query of a GraphQL call, when it is given inline.
    pub(crate) fn query(&self) -> Option<&str> {
        self.params.iter().find_map(|p| p.strip_prefix("query="))
    }
}

/// An endpoint as `gh api` takes it, cut to its path: no scheme and host, no `?query`, no `#fragment`.
fn endpoint(a: &str) -> String {
    let a = a.split(['?', '#']).next().unwrap_or(a);
    let a = a
        .split_once("://")
        .map_or(a, |(_, rest)| rest.split_once('/').map_or("", |(_, p)| p));
    a.to_string()
}

/// A merge of a pull request by `gh` (`Builtin::PrMerge`).
pub(crate) fn pr_merge(cmd: &Cmd) -> bool {
    if cmd.program() != "gh" {
        return false;
    }
    let args: Vec<&str> = cmd.argv[1..].iter().map(String::as_str).collect();
    match args.as_slice() {
        ["pr", "merge", ..] => true,
        ["api", rest @ ..] => {
            let api = GhApi::read(rest);
            let mutation = api.query().is_some_and(|q| {
                let q = q.to_ascii_lowercase();
                q.contains("mergepullrequest") || q.contains("enablepullrequestautomerge")
            });
            let path_merges = api.paths.iter().any(|p| {
                let segs: Vec<&str> = p.split('/').collect();
                segs.windows(3)
                    .any(|w| w[0] == "pulls" && !w[1].is_empty() && w[2] == "merge")
            });
            api.sends() && (mutation || path_merges)
        }
        _ => false,
    }
}

/// A GraphQL `gh api` call that sends a body the matcher cannot read: the query comes from a file or stdin
/// (`-F query=@m.graphql`, `-f query=@-`, `--input`), so it may carry a merge (`Builtin::UnreadableGraphql`).
fn unreadable_graphql(cmd: &Cmd) -> bool {
    if cmd.program() != "gh" || cmd.argv.get(1).map(String::as_str) != Some("api") {
        return false;
    }
    let args: Vec<&str> = cmd.argv[2..].iter().map(String::as_str).collect();
    let api = GhApi::read(&args);
    api.graphql && api.sends() && (api.input || api.query().is_some_and(|q| q.starts_with('@')))
}

/// The rule of `rules` that decides: the most restrictive of those that apply and match, the first one on a tie.
/// `rules` come in the order they are reported (`scope` names where each one is from).
///
/// One exception to "most restrictive": a shipped `hold` (scope `default`: `default.destructive`, `default.pr-merge`, ...)
/// gives way to an `allow` the owner wrote (crew, project, team or crewmate file) when no rule of the owner's holds or
/// denies the same call (#1296). The owner's `deny` and `hold` rules and the shipped `deny` rules never give way.
pub(crate) fn best<'r>(
    rules: impl IntoIterator<Item = (&'static str, &'r Rule)>,
    ctx: &Context,
    call: &Call,
) -> Result<Option<Found<'r>>, String> {
    let rules: Vec<_> = rules.into_iter().collect();
    let subject = Subject::new(call);
    let found = most_restrictive(rules.iter().copied(), ctx, &subject)?;
    let plain = |(scope, rule)| Found {
        scope,
        rule,
        lifts: vec![],
    };
    if let Some((_, held)) = found
        && held.effect == Effect::Hold
    {
        if let Some(lifts) = conditional_holds(&rules, ctx, &subject)? {
            let (scope, rule) = lifts[0];
            return Ok(Some(Found {
                scope,
                rule,
                lifts: lifts.into_iter().map(|(_, r)| r).collect(),
            }));
        }
        if let (DEFAULT, _) = found.unwrap()
            && let Some(owned @ (_, r)) = most_restrictive(
                rules.iter().copied().filter(|(scope, _)| *scope != DEFAULT),
                ctx,
                &subject,
            )?
            && r.effect == Effect::Allow
        {
            return Ok(Some(plain(owned)));
        }
    }
    Ok(found.map(plain))
}

/// What [`best`] found: the rule that decides, and for a hold that conditions may lift, every conditional hold that holds
/// the call (`lifts`, the first of them is `rule`): the call runs only when the conditions of all of them hold.
pub(crate) struct Found<'r> {
    pub scope: &'static str,
    pub rule: &'r Rule,
    pub lifts: Vec<&'r Rule>,
}

/// The owner's conditional holds that hold the call, when nothing else holds it but `default.pr-merge`: every other hold that
/// matches (an unconditional one of the owner's or the repository's, another shipped one such as `default.destructive`) means
/// the conditions cannot lift it. `None`: no conditional hold, or one that something else stands next to.
fn conditional_holds<'r>(
    rules: &[(&'static str, &'r Rule)],
    ctx: &Context,
    subject: &Subject,
) -> Result<Option<Vec<(&'static str, &'r Rule)>>, String> {
    let mut lifts = vec![];
    for &(scope, rule) in rules {
        if rule.effect != Effect::Hold {
            continue;
        }
        let compiled = Compiled::new(rule)?;
        if !(compiled.applies(ctx) && compiled.matches(subject)) {
            continue;
        }
        if scope == DEFAULT {
            if rule.id != super::conditions::LIFTABLE {
                return Ok(None);
            }
        } else if scope != "repo" && !rule.conditions.is_empty() {
            lifts.push((scope, rule));
        } else {
            return Ok(None);
        }
    }
    Ok((!lifts.is_empty()).then_some(lifts))
}

/// The scope of the rules hostd ships (`policy::defaults`).
const DEFAULT: &str = "default";

fn most_restrictive<'r>(
    rules: impl IntoIterator<Item = (&'static str, &'r Rule)>,
    ctx: &Context,
    subject: &Subject,
) -> Result<Option<(&'static str, &'r Rule)>, String> {
    let mut best: Option<(&'static str, &Rule)> = None;
    for (scope, rule) in rules {
        if best.is_some_and(|(_, b)| b.effect.rank() >= rule.effect.rank()) {
            continue;
        }
        let compiled = Compiled::new(rule)?;
        if compiled.applies(ctx) && compiled.matches(subject) {
            best = Some((scope, rule));
        }
    }
    Ok(best)
}

/// The class the rules of `rules` that apply and match give the call (`Rule::class`): the highest. `None` when no
/// rule labels it.
pub(crate) fn labelled<'r>(
    rules: impl IntoIterator<Item = &'r Rule>,
    ctx: &Context,
    call: &Call,
) -> Result<Option<crate::crew::journal::Class>, String> {
    let subject = Subject::new(call);
    let mut best = None;
    for rule in rules {
        let Some(class) = rule.class else { continue };
        if best.is_some_and(|b| b >= class) {
            continue;
        }
        let compiled = Compiled::new(rule)?;
        if compiled.applies(ctx) && compiled.matches(&subject) {
            best = Some(class);
        }
    }
    Ok(best)
}

impl Effect {
    #[allow(dead_code)]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Effect::Allow => "allow",
            Effect::Hold => "hold",
            Effect::Deny => "deny",
        }
    }
}
