//! `atlas setup` — wire atlas into an AI agent harness.
//!
//! Each harness is one module that turns an [`Env`] into a [`plan::Plan`]
//! (dry-run output == apply behaviour) and applies it. Only OMP exists today;
//! adding a harness means a sibling module + a `Harness` variant + a clap
//! subcommand, with the plan/apply/rendering machinery shared.

mod claude_code;
mod codex;
mod codex_toml;
mod hooks_json;
mod json_merge;
mod omp;
mod opencode;
mod plan;
mod shared;

use std::io::{BufRead, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand, ValueEnum};

use super::AtlasCommand;
use atlas_look::{Mark, Out};
use plan::{Plan, SkillsTarget};

/// A command inside a message, in the colour of what a person can type.
fn command(s: &str) -> String {
    Out::stdout().accent(s)
}

/// The globe and what this screen is, at the top of `atlas setup`.
fn header(subtitle: &str) {
    let out = Out::stdout();
    print!("{}", out.logo(&[out.strong("Atlas"), out.dim(subtitle)]));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scope {
    /// The agent's user config (~/.omp/agent, ~/.claude, ~/.codex) — every project
    User,
    /// <project>/ — only the project containing atlas.yaml
    Project,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Print what is installed and what a setup would change, as JSON
    #[arg(long)]
    pub json: bool,
    /// Ask about each agent found here that is not set up, and set it up on yes; without a terminal, only list them
    #[arg(long)]
    pub offer: bool,
    #[command(subcommand)]
    pub harness: Option<Harness>,
}

#[derive(Debug, Subcommand)]
pub enum Harness {
    /// Set up OMP (oh-my-pi): one plugin with the MCP server, hook, subagent and skills
    Omp(HarnessArgs),
    /// Set up Claude Code: MCP server entry, skills, and hooks
    #[command(name = "claude-code")]
    ClaudeCode(HarnessArgs),
    /// Set up Codex: MCP server entry and hooks (skills are shared with OMP)
    Codex(HarnessArgs),
    /// Set up OpenCode: a global plugin for status events and remote permission approval
    #[command(name = "opencode")]
    OpenCode(HarnessArgs),
}

#[derive(Debug, Args)]
pub struct HarnessArgs {
    /// Where to write the MCP entry and hooks
    #[arg(long, value_enum, default_value = "user")]
    pub scope: Scope,
    /// Perform the changes (default is a dry-run that only prints the plan)
    #[arg(long)]
    pub apply: bool,
    /// Replace an `atlas` MCP entry / hook file that atlas did not create
    #[arg(long)]
    pub force: bool,
    /// Remove only atlas-owned artifacts
    #[arg(long)]
    pub uninstall: bool,
    /// Exit 0 when atlas is set up for this agent, 1 when not, 2 when its hooks are installed
    /// but differ from this atlas's (another atlas version wrote them; `atlas update` refreshes
    /// them); writes and prints nothing (Atlas Desktop and Mobile ask this)
    #[arg(long, conflicts_with_all = ["uninstall", "apply", "refresh"])]
    pub check: bool,
    /// Used by `atlas update`: re-apply quietly, only if atlas was already set up
    #[arg(long, hide = true, conflicts_with_all = ["uninstall", "apply"])]
    pub refresh: bool,
    /// Only print the plan, the default
    #[arg(long, conflicts_with_all = ["apply", "refresh", "check"])]
    pub dry_run: bool,
    /// Print the plan as JSON; writes nothing
    #[arg(long, conflicts_with_all = ["apply", "refresh", "check"])]
    pub json: bool,
}

/// The agents `atlas setup` knows, in detection order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Omp,
    ClaudeCode,
    Codex,
    OpenCode,
}

impl Agent {
    const ALL: [Agent; 4] = [Agent::Omp, Agent::ClaudeCode, Agent::Codex, Agent::OpenCode];

    /// The built-in agent's id in `data/agents.json`: its name, binary, label and hooks come from there.
    fn id(self) -> &'static str {
        match self {
            Agent::Omp => "omp",
            Agent::ClaudeCode => "claude",
            Agent::Codex => "codex",
            Agent::OpenCode => "opencode",
        }
    }

    fn def(self) -> &'static atlas_core::agents::AgentDef {
        atlas_core::agents::get(self.id()).expect("every setup agent is in data/agents.json")
    }

    /// Subcommand name (`atlas setup <name>`).
    fn name(self) -> &'static str {
        &self.def().setup
    }

    /// Executable looked up on `PATH`.
    fn binary(self) -> &'static str {
        &self.def().bin
    }

    fn title(self) -> &'static str {
        &self.def().label
    }

    /// Where this agent's user-scope config lives, for the scope banner.
    fn user_dir(self, env: &Env) -> &Path {
        match self {
            Agent::Omp => &env.agent_dir,
            Agent::ClaudeCode => &env.claude_dir,
            Agent::Codex => &env.codex_home,
            Agent::OpenCode => &env.opencode_config_dir,
        }
    }

    fn project_dir_name(self) -> String {
        match self {
            Agent::Omp => ".omp/".into(),
            Agent::ClaudeCode => ".mcp.json + .claude/".into(),
            Agent::Codex => ".codex/".into(),
            Agent::OpenCode => t!("cmd_setup_project_user_only"),
        }
    }

    fn next_steps(self) -> Vec<String> {
        let status_hint = t!("cmd_setup_steps_status_hint");
        match self {
            Agent::Omp => vec![
                t!(
                    "cmd_setup_steps_omp_restart",
                    command = command("/reload-plugins")
                ),
                t!(
                    "cmd_setup_steps_omp_verify",
                    mcp = command("/mcp list"),
                    plugins = command("omp plugin list")
                ),
                status_hint,
            ],
            Agent::ClaudeCode => vec![
                t!("cmd_setup_steps_claude_restart"),
                t!(
                    "cmd_setup_steps_claude_verify",
                    command = command("claude mcp get atlas"),
                    slash = command("/mcp")
                ),
                status_hint,
            ],
            Agent::Codex => vec![
                t!("cmd_setup_steps_codex_restart", command = command("/hooks")),
                t!(
                    "cmd_setup_steps_codex_verify",
                    command = command("codex mcp get atlas"),
                    slash = command("/mcp")
                ),
                status_hint,
            ],
            Agent::OpenCode => vec![
                t!("cmd_setup_steps_opencode_restart"),
                t!("cmd_setup_steps_opencode_verify"),
                t!("cmd_setup_steps_opencode_crew"),
            ],
        }
    }

    fn removal_hint(self) -> String {
        t!("cmd_setup_removal_restart", label = self.title())
    }

    fn resolve(self, env: &Env, scope: Scope, root: Option<&Path>) -> Result<AgentPaths> {
        Ok(match self {
            Agent::Omp => AgentPaths::Omp(omp::Paths::resolve(env, scope, root)?),
            Agent::ClaudeCode => {
                AgentPaths::ClaudeCode(claude_code::Paths::resolve(env, scope, root)?)
            }
            Agent::Codex => AgentPaths::Codex(codex::Paths::resolve(env, scope, root)?),
            Agent::OpenCode => AgentPaths::OpenCode(opencode::Paths::resolve(env, scope, root)?),
        })
    }
}

/// Resolved artifact locations for one agent and scope.
enum AgentPaths {
    Omp(omp::Paths),
    ClaudeCode(claude_code::Paths),
    Codex(codex::Paths),
    OpenCode(opencode::Paths),
}

impl AgentPaths {
    fn skills(&self) -> &SkillsTarget {
        match self {
            AgentPaths::Omp(p) => &p.skills,
            AgentPaths::ClaudeCode(p) => &p.skills,
            AgentPaths::Codex(p) => &p.skills,
            AgentPaths::OpenCode(p) => &p.skills,
        }
    }

    fn plan_install(&self, scope: Scope, force: bool, command: &str) -> Result<Plan> {
        match self {
            AgentPaths::Omp(p) => omp::plan_install(p, scope, force, command),
            AgentPaths::ClaudeCode(p) => claude_code::plan_install(p, scope, force, command),
            AgentPaths::Codex(p) => codex::plan_install(p, scope, force, command),
            AgentPaths::OpenCode(p) => {
                if force {
                    opencode::plan_install_force(p)
                } else {
                    opencode::plan_install(p, scope, force, command)
                }
            }
        }
    }

    fn plan_uninstall(&self, env: &Env, force: bool) -> Result<Plan> {
        match self {
            AgentPaths::Omp(p) => omp::plan_uninstall(env, p, force),
            AgentPaths::ClaudeCode(p) => claude_code::plan_uninstall(p, force),
            AgentPaths::Codex(p) => codex::plan_uninstall(env, p, force),
            AgentPaths::OpenCode(p) => opencode::plan_uninstall(p, force),
        }
    }

    /// Has a previous `atlas setup <agent> --apply` put hooks here? (`atlas update` gate.)
    fn hooks_installed(&self) -> bool {
        match self {
            AgentPaths::Omp(p) => omp::installed(p),
            AgentPaths::ClaudeCode(p) => claude_code::hooks_installed(p),
            AgentPaths::Codex(p) => codex::hooks_installed(p),
            AgentPaths::OpenCode(p) => opencode::installed(p),
        }
    }

    /// Where the refresh message points.
    fn hook_path(&self) -> &Path {
        match self {
            AgentPaths::Omp(p) => &p.plugin_dir,
            AgentPaths::ClaudeCode(p) => &p.settings,
            AgentPaths::Codex(p) => &p.hooks,
            AgentPaths::OpenCode(p) => &p.plugin_file,
        }
    }
}

/// Everything the harness code reads from the machine. Injectable for tests.
#[derive(Debug, Clone)]
pub struct Env {
    pub home: PathBuf,
    /// OMP agent dir: `$PI_CODING_AGENT_DIR`, else `~/.omp/agent`.
    pub agent_dir: PathBuf,
    /// Claude Code config dir: `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub claude_dir: PathBuf,
    /// Claude Code user-scope MCP file: `$CLAUDE_CONFIG_DIR/.claude.json` when that variable is
    /// set, else `~/.claude.json` (note: *not* inside `~/.claude`).
    pub claude_json: PathBuf,
    /// Codex home: `$CODEX_HOME`, else `~/.codex`.
    pub codex_home: PathBuf,
    /// OpenCode config dir: `$XDG_CONFIG_HOME/opencode`, else `~/.config/opencode`.
    pub opencode_config_dir: PathBuf,
    pub cwd: PathBuf,
    pub atlas_on_path: bool,
    /// The `omp` binary on `PATH`, when present.
    pub omp_bin: Option<PathBuf>,
}

fn dir_from_env(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(atlas_core::util::expand_tilde(&d.to_string_lossy())))
}

impl Env {
    pub fn from_process() -> Result<Self> {
        let home = atlas_core::paths::home_dir();
        let agent_dir =
            dir_from_env("PI_CODING_AGENT_DIR").unwrap_or_else(|| home.join(".omp").join("agent"));
        let claude_cfg = dir_from_env("CLAUDE_CONFIG_DIR");
        let claude_dir = claude_cfg.clone().unwrap_or_else(|| home.join(".claude"));
        let claude_json = match &claude_cfg {
            Some(d) => d.join(".claude.json"),
            None => home.join(".claude.json"),
        };
        let codex_home = dir_from_env("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        Ok(Self {
            home: home.clone(),
            agent_dir,
            claude_dir,
            claude_json,
            codex_home,
            opencode_config_dir: dir_from_env("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home.join(".config"))
                .join("opencode"),
            cwd: std::env::current_dir().context(t!("cmd_setup_cwd_unreadable"))?,
            atlas_on_path: which("atlas").is_some(),
            omp_bin: which("omp"),
        })
    }
}

#[cfg(test)]
impl Env {
    /// Hermetic environment rooted in `tmp`.
    pub fn for_test(tmp: &Path) -> Self {
        Self {
            home: tmp.join("home"),
            agent_dir: tmp.join("agent"),
            claude_dir: tmp.join("claude"),
            claude_json: tmp.join("claude/.claude.json"),
            codex_home: tmp.join("codex"),
            opencode_config_dir: tmp.join("config/opencode"),
            cwd: tmp.join("proj"),
            atlas_on_path: true,
            omp_bin: None,
        }
    }
}

/// Unwrap the text of a `Create`/`Update` merge outcome.
#[cfg(test)]
pub fn merge_text(o: plan::MergeOutcome) -> String {
    match o {
        plan::MergeOutcome::Create(t) | plan::MergeOutcome::Update(t) => t,
        other => panic!("expected write, got {other:?}"),
    }
}

pub use atlas_core::paths::which;

impl AtlasCommand for SetupArgs {
    async fn run(self) -> Result<()> {
        let json = self.json;
        let (agent, mut args) = match self.harness {
            None if self.offer
                && !json
                && std::io::stdin().is_terminal()
                && std::io::stdout().is_terminal() =>
            {
                return offer();
            }
            None => return detect(json),
            Some(Harness::Omp(args)) => (Agent::Omp, args),
            Some(Harness::ClaudeCode(args)) => (Agent::ClaudeCode, args),
            Some(Harness::Codex(args)) => (Agent::Codex, args),
            Some(Harness::OpenCode(args)) => (Agent::OpenCode, args),
        };
        args.json |= json;
        run_agent(agent, args)
    }
}

/// A skills directory an agent reads, and the manifest recording what Atlas installed there.
pub struct SkillsDir {
    /// Stable id in `--json` output.
    pub id: &'static str,
    pub dir: PathBuf,
    pub manifest: PathBuf,
}

/// Every user-wide place Atlas installs skills.
pub fn skills_dirs(env: &Env) -> [SkillsDir; 3] {
    let dir = |id, t: SkillsTarget| SkillsDir {
        id,
        dir: t.dir,
        manifest: t.manifest,
    };
    [
        dir("shared", shared::shared_skills_target(env)),
        dir("claude-code", shared::claude_skills_target(env)),
        dir("omp-plugin", shared::plugin_skills_target(env)),
    ]
}

/// Every known agent: where its binary is, and what setting it up would change.
fn scan(env: &Env) -> Vec<(Agent, Option<PathBuf>, Option<Result<Plan>>)> {
    Agent::ALL
        .into_iter()
        .map(|agent| {
            let found = which(agent.binary());
            let plan = found.as_ref().map(|_| {
                agent
                    .resolve(env, Scope::User, None)
                    .and_then(|paths| paths.plan_install(Scope::User, false, "atlas"))
            });
            (agent, found, plan)
        })
        .collect()
}

fn state(plan: &Result<Plan>) -> &'static str {
    match plan {
        Ok(p) if p.has_conflict() || (p.has_kept() && !p.has_changes()) => "attention",
        Ok(p) if p.has_changes() => "outdated",
        Ok(_) => "up_to_date",
        Err(_) => "error",
    }
}

/// `atlas setup --offer` in a terminal: ask about each agent that is here and not set up.
fn offer() -> Result<()> {
    let found: Vec<_> = scan(&Env::from_process()?)
        .into_iter()
        .filter_map(|(agent, _, plan)| plan.map(|plan| (agent, state(&plan))))
        .collect();
    if found.is_empty() {
        println!(
            "  {}",
            t!(
                "cmd_setup_detect_none",
                command = command("atlas setup <agent> --apply")
            )
        );
    }
    let missing: Vec<_> = found
        .into_iter()
        .filter(|(_, state)| *state == "outdated")
        .map(|(agent, _)| agent)
        .collect();
    ask(&missing, &mut std::io::stdin().lock(), |agent| {
        run_agent(
            agent,
            HarnessArgs {
                scope: Scope::User,
                apply: true,
                force: false,
                uninstall: false,
                check: false,
                refresh: false,
                dry_run: false,
                json: false,
            },
        )
    })
}

/// One yes or no per agent. Anything but yes, end of input included, applies nothing; a setup that
/// fails is reported and the next agent is still asked about.
fn ask(
    agents: &[Agent],
    answers: &mut impl BufRead,
    mut apply: impl FnMut(Agent) -> Result<()>,
) -> Result<()> {
    for &agent in agents {
        print!("  {} ", t!("cmd_setup_offer_ask", label = agent.title()));
        std::io::stdout().flush()?;
        let mut answer = String::new();
        answers.read_line(&mut answer)?;
        if super::hostd_reconcile::is_yes(&answer)
            && let Err(e) = apply(agent)
        {
            eprintln!(
                "  {} {e:#}",
                atlas_look::Out::stderr().mark(atlas_look::Mark::Failed)
            );
        }
    }
    Ok(())
}

/// `atlas setup` with no harness: report what is installed and what to run.
fn detect(json: bool) -> Result<()> {
    let env = Env::from_process()?;
    let mut leftovers = Vec::new();
    for target in skills_dirs(&env) {
        for l in atlas_skills::retired::leftovers(&target.dir, &target.manifest)? {
            leftovers.push((target.id, l));
        }
    }
    let plans = scan(&env);

    if json {
        let agents: Vec<_> = plans
            .iter()
            .map(|(agent, _, plan)| {
                let mut v = match plan {
                    Some(Ok(p)) => p.to_json(),
                    Some(Err(e)) => serde_json::json!({ "error": format!("{e:#}") }),
                    None => serde_json::json!({}),
                };
                v["agent"] = agent.name().into();
                v["found"] = plan.is_some().into();
                v["state"] = plan.as_ref().map_or("not_found", state).into();
                v
            })
            .collect();
        let leftovers: Vec<_> = leftovers
            .iter()
            .map(|(target, l)| {
                serde_json::json!({
                    "target": target, "name": l.name, "path": l.path, "removable": l.removable,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({ "agents": agents, "leftovers": leftovers })
        );
        return Ok(());
    }

    let out = Out::stdout();
    header(&t!("cmd_setup_detect_title"));
    println!();
    let mut rows = Vec::new();
    let mut next = Vec::new();
    for (agent, binary, plan) in &plans {
        let (mark, words, path) = match (binary, plan) {
            (Some(p), Some(plan)) => {
                let (mark, words) = match (state(plan), plan) {
                    ("attention", _) => (Mark::Needs, t!("cmd_setup_state_attention")),
                    ("outdated", _) => (Mark::Needs, t!("cmd_setup_state_outdated")),
                    (_, Err(e)) => (
                        Mark::Failed,
                        t!("cmd_setup_state_error", error = format!("{e:#}")),
                    ),
                    _ => (Mark::Done, t!("cmd_setup_state_ok")),
                };
                if mark != Mark::Done {
                    next.push(*agent);
                }
                (mark, words, atlas_look::tilde(p))
            }
            _ => (Mark::Off, t!("cmd_setup_detect_not_found"), String::new()),
        };
        rows.push([
            format!("{} {}", out.mark(mark), out.strong(agent.name())),
            words,
            out.dim(&path),
        ]);
    }
    for line in out.columns(2, &rows) {
        println!("{line}");
    }
    if !leftovers.is_empty() {
        println!();
        println!("  {}", t!("cmd_setup_leftovers_title"));
        for (_, l) in &leftovers {
            let note = if l.removable {
                t!(
                    "cmd_setup_leftovers_removable",
                    command = command("atlas skills install")
                )
            } else {
                t!("cmd_setup_leftover_kept")
            };
            println!("    {}  {note}", atlas_look::tilde(&l.path));
        }
    }
    if plans.iter().all(|(_, _, plan)| plan.is_none()) {
        println!();
        println!(
            "  {}",
            t!(
                "cmd_setup_detect_none",
                command = command("atlas setup <agent> --apply")
            )
        );
    } else if !next.is_empty() {
        println!();
        // One command to copy per agent, then how to look before writing.
        for agent in next {
            let install = format!("atlas setup {} --apply", agent.name());
            println!("{}", out.next(&install, &t!("cmd_setup_detect_install")));
        }
        let preview = out.next("atlas setup <agent>", &t!("cmd_setup_detect_preview"));
        println!("{preview}");
    }
    Ok(())
}

/// `--check`'s exit code: 0 set up, 1 not set up, 2 set up by a different atlas.
fn check_code(hooks_installed: bool, differs: bool) -> i32 {
    match (differs, hooks_installed) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    }
}

fn run_agent(agent: Agent, args: HarnessArgs) -> Result<()> {
    let env = Env::from_process()?;
    let project_root = atlas_config::find_root(&env.cwd);
    let project_root = project_root.map(|r| r.canonicalize().unwrap_or(r));

    if args.refresh {
        return refresh_agent(agent, &env, project_root.as_deref());
    }

    if args.scope == Scope::Project && project_root.is_none() {
        bail!(t!(
            "cmd_setup_scope_project_missing",
            dir = env.cwd.display().to_string()
        ));
    }
    let paths = agent.resolve(&env, args.scope, project_root.as_deref())?;

    let mut warnings = Vec::new();
    let (mut plan, title) = if args.uninstall {
        (
            paths.plan_uninstall(&env, args.force)?,
            t!("cmd_setup_title_uninstall", label = agent.title()),
        )
    } else {
        let command = shared::resolve_command(&env, &mut warnings)?;
        (
            paths.plan_install(args.scope, args.force, &command)?,
            t!("cmd_setup_title_install", label = agent.title()),
        )
    };
    plan.warnings.splice(0..0, warnings);
    if args.check {
        std::process::exit(check_code(
            paths.hooks_installed(),
            plan.has_changes() || plan.has_conflict(),
        ));
    }

    if args.json {
        let mut v = plan.to_json();
        v["agent"] = agent.name().into();
        v["scope"] = match args.scope {
            Scope::User => "user",
            Scope::Project => "project",
        }
        .into();
        println!("{v}");
        return Ok(());
    }

    let scope_label = match args.scope {
        Scope::User => t!(
            "cmd_setup_scope_user",
            dir = agent.user_dir(&env).display().to_string()
        ),
        Scope::Project => t!(
            "cmd_setup_scope_project",
            root = project_root
                .as_deref()
                .unwrap_or(&env.cwd)
                .display()
                .to_string(),
            what = agent.project_dir_name()
        ),
    };
    header(&title);
    println!(
        "  {}",
        Out::stdout().dim(&t!("cmd_setup_scope_banner", scope = scope_label))
    );
    println!();

    if !args.apply {
        print!("{}", plan.render(false));
        println!();
        finish_dry_run(agent, &plan, args.uninstall);
        return Ok(());
    }

    if plan.has_conflict() {
        print!("{}", plan.render(false));
        println!();
        bail!(t!("cmd_setup_conflicts_refused"));
    }
    if !plan.has_changes() {
        print!("{}", plan.render(true));
        println!();
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            if plan.has_kept() {
                t!("cmd_setup_kept_note")
            } else if args.uninstall {
                t!("cmd_setup_applied_nothing_to_remove")
            } else {
                t!("cmd_setup_action_up_to_date")
            }
        );
        return Ok(());
    }
    plan::apply(&plan, paths.skills())?;
    print!("{}", plan.render(true));
    println!();
    if args.uninstall {
        println!("  {}", agent.removal_hint());
    } else {
        println!("  {}", t!("cmd_setup_next_steps"));
        for (i, step) in agent.next_steps().iter().enumerate() {
            println!("    {}. {step}", i + 1);
        }
    }
    Ok(())
}

fn finish_dry_run(agent: Agent, plan: &Plan, uninstall: bool) {
    let flag = if uninstall {
        "--uninstall --apply"
    } else {
        "--apply"
    };
    if plan.has_conflict() {
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
            t!("cmd_setup_dry_conflicts")
        );
    } else if plan.has_changes() {
        println!(
            "  {}",
            t!(
                "cmd_setup_dry_run",
                command = command(&format!("atlas setup {} {flag}", agent.name()))
            )
        );
    } else if plan.has_kept() {
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Needs),
            t!("cmd_setup_kept_note")
        );
    } else if uninstall {
        println!("  {}", t!("cmd_setup_dry_nothing_to_remove"));
    } else {
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!("cmd_setup_dry_up_to_date")
        );
    }
}

/// The agents set up here whose files are not what this atlas writes (`atlas doctor`).
pub(crate) fn outdated() -> Vec<&'static str> {
    let Ok(env) = Env::from_process() else {
        return Vec::new();
    };
    Agent::ALL
        .into_iter()
        .filter(|agent| {
            let Ok(paths) = agent.resolve(&env, Scope::User, None) else {
                return false;
            };
            let command = shared::resolve_command(&env, &mut Vec::new());
            paths.hooks_installed()
                && command
                    .and_then(|c| paths.plan_install(Scope::User, false, &c))
                    .is_ok_and(|plan| plan.has_changes())
        })
        .map(Agent::name)
        .collect()
}

/// `atlas update` hook: refresh what a previous `atlas setup <agent> --apply` created, at user
/// scope and (when run inside an atlas project) at project scope. Silent when nothing was
/// set up; never touches foreign entries.
fn refresh_agent(agent: Agent, env: &Env, project_root: Option<&Path>) -> Result<()> {
    let mut scopes = vec![(Scope::User, None)];
    // OpenCode plugins are global: it has no project scope.
    if let Some(root) = project_root.filter(|_| agent != Agent::OpenCode) {
        scopes.push((Scope::Project, Some(root)));
    }
    for (scope, root) in scopes {
        let paths = agent.resolve(env, scope, root)?;
        if !paths.hooks_installed() {
            continue;
        }
        let mut warnings = Vec::new();
        let command = shared::resolve_command(env, &mut warnings)?;
        let mut plan = paths.plan_install(scope, false, &command)?;
        // Refresh only rewrites; never fail the update on foreign entries.
        plan.items.retain(|i| i.action != plan::Action::Conflict);
        if plan.has_changes() {
            plan::apply(&plan, paths.skills())?;
            println!(
                "{}",
                Out::stdout().said(
                    Mark::Done,
                    &t!(
                        "cmd_setup_refreshed",
                        label = agent.title(),
                        path = atlas_look::tilde(paths.hook_path())
                    )
                )
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn only_a_yes_sets_an_agent_up_and_a_failure_does_not_stop_the_questions() {
        let mut applied = Vec::new();
        let mut answers = std::io::Cursor::new("y\n\nmaybe\n");
        ask(&Agent::ALL, &mut answers, |agent| {
            applied.push(agent);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            applied,
            [Agent::Omp],
            "empty, unclear and end of input are no"
        );

        let mut tried = Vec::new();
        ask(
            &Agent::ALL,
            &mut std::io::Cursor::new("y\nsim\nn\nyes\n"),
            |agent| {
                tried.push(agent);
                bail!("disk full")
            },
        )
        .unwrap();
        assert_eq!(tried, [Agent::Omp, Agent::ClaudeCode, Agent::OpenCode]);
    }

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        setup: SetupArgs,
    }

    // The registry (`data/agents.json`) says every built-in agent has hooks installed by `atlas setup <setup>`;
    // hostd's integrations check, Atlas Desktop's prompt and the crew install all run that exact command. A
    // built-in added to the registry without a harness here (or a harness without an entry) turns this red.
    #[test]
    fn every_built_in_agent_has_a_setup_command_with_check_and_no_harness_is_unlisted() {
        for def in atlas_core::agents::all() {
            let cli =
                Cli::try_parse_from(["atlas", def.setup.as_str(), "--check"]).unwrap_or_else(|e| {
                    panic!("`atlas setup {} --check` does not parse: {e}", def.setup)
                });
            let ok = match cli.setup.harness {
                Some(Harness::Omp(a)) => (Agent::Omp, a.check),
                Some(Harness::ClaudeCode(a)) => (Agent::ClaudeCode, a.check),
                Some(Harness::Codex(a)) => (Agent::Codex, a.check),
                Some(Harness::OpenCode(a)) => (Agent::OpenCode, a.check),
                None => panic!("{}: no harness", def.setup),
            };
            assert!(ok.1, "{}: --check", def.setup);
            assert_eq!(
                ok.0.id(),
                def.id,
                "{}: harness maps to its registry entry",
                def.setup
            );
        }
        let covered: Vec<&str> = Agent::ALL.iter().map(|a| a.id()).collect();
        let registry: Vec<&str> = atlas_core::agents::all()
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(
            covered, registry,
            "Agent::ALL is the registry, in its order"
        );
    }
}
