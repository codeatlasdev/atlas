//! `agents:` — what an AI agent may do through the control socket (MCP control tools).
//!
//! ```yaml
//! agents:
//!   control: deny                 # every control tool, unless the tool has its own entry
//!   restart_service:              # per tool: allow | deny | { allow: [...] } | { deny: [...] }
//!     allow: [worker]             # only these services
//!   run_action: { deny: [Wipe DB] }
//!   up: deny                      # `atlas_up` (start the stack); also allow | deny only
//!   reload: allow                 # `atlas_reload` (re-read atlas.yaml); allow | deny only
//!   chat: deny                    # `atlas_chat_send`/`queue`/`stop`; allow | deny only
//! ```
//!
//! Absent `agents:` = everything allowed (how atlas behaved before the policy existed).
//! Precedence: the tool's own entry, then `control:`, then allow. The policy only ever
//! applies to callers that identify as agents; the developer (TUI, desktop, CLI) is never
//! restricted by it. `wait_ready` only reads, so it has no entry.

use schemars::JsonSchema;
use serde::Deserialize;

/// The control tools a policy can restrict (the control-socket command names).
pub const POLICY_TOOLS: [&str; 7] = [
    "restart_service",
    "stop_service",
    "start_service",
    "run_action",
    "up",
    "reload",
    "chat",
];

/// The policy entry of `atlas_share`, the one tool that is denied to agents unless allowed.
pub const SHARE: &str = "share";

/// Allow or deny, for a whole tool.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Allow,
    Deny,
}

/// How much the agent guard (`atlas hook`) refuses.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GuardLevel {
    /// Only what would lose somebody's work.
    Default,
    /// Also: writes outside one's own worktree, protected branches, merging.
    Strict,
}

/// One tool's rule: a bare `allow`/`deny`, or the same with a list of targets
/// (services for the service tools, action keys or labels for `run_action`).
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(untagged)]
pub enum Rule {
    Mode(Mode),
    /// `{ allow: [a, b] }`: only these targets are allowed, every other one is denied.
    Allow(AllowList),
    /// `{ deny: [a, b] }`: these targets are denied, every other one is allowed.
    Deny(DenyList),
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AllowList {
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DenyList {
    pub deny: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AgentsPolicy {
    /// Default for every control tool without its own entry: `allow` (default) or `deny`.
    pub control: Option<Mode>,
    pub restart_service: Option<Rule>,
    pub stop_service: Option<Rule>,
    pub start_service: Option<Rule>,
    pub run_action: Option<Rule>,
    /// `atlas_up`: start this project's stack in the background. `allow` (default) or `deny`.
    pub up: Option<Mode>,
    /// `atlas_reload`: re-read `atlas.yaml` and restart the services whose block changed.
    /// `allow` (default) or `deny`.
    pub reload: Option<Mode>,
    /// `atlas_chat_send`, `atlas_chat_queue` (changing it) and `atlas_chat_stop`: drive the project chats. `allow`
    /// (default) or `deny`. No entry lets an agent answer a permission request: there is no tool for it.
    pub chat: Option<Mode>,
    /// `atlas_share`: open a public URL to a service (#882). **Denied unless allowed here** (`allow`, or
    /// `{ allow: [web] }`): a share puts the service on the internet, so `control:` does not open it.
    pub share: Option<Rule>,
    /// What the agent guard refuses of the agent's own tools: `default` (only what would lose somebody's work) or
    /// `strict` (also writes outside one's own worktree, protected branches and merging).
    pub guard: Option<GuardLevel>,
    /// Send the agent back when a turn that edited files ends with a check failing or not proven. On when the
    /// project declares checks (`affected`); `false` turns it off.
    pub stop_gate: Option<bool>,
}

/// Outcome of [`AgentsPolicy::decide`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    /// Agent-readable reason, already worded as the tool error.
    Denied(String),
}

impl AgentsPolicy {
    fn rule(&self, tool: &str) -> Option<&Rule> {
        match tool {
            "restart_service" => self.restart_service.as_ref(),
            "stop_service" => self.stop_service.as_ref(),
            "start_service" => self.start_service.as_ref(),
            "run_action" => self.run_action.as_ref(),
            "share" => self.share.as_ref(),
            _ => None,
        }
    }

    /// May an agent run `tool` (a control command) on `target`, as the agent wrote it?
    /// `aliases` are other names of the same thing (an action's key and label), so a list
    /// naming either one matches whichever the agent used.
    pub fn decide(&self, tool: &str, target: &str, aliases: &[&str]) -> Verdict {
        // Whole-stack tools: a mode, no targets.
        if let Some(mode) = match tool {
            "up" => Some(self.up),
            "reload" => Some(self.reload),
            "chat" => Some(self.chat),
            _ => None,
        } {
            let allowed = match mode {
                Some(m) => m == Mode::Allow,
                None => self.control != Some(Mode::Deny),
            };
            return if allowed {
                Verdict::Allowed
            } else {
                Verdict::Denied(format!(
                    "this project's atlas.yaml denies agents {tool}: ask the developer to run it, \
                     or to allow it under `agents:` in atlas.yaml"
                ))
            };
        }
        let names = || std::iter::once(target).chain(aliases.iter().copied());
        let listed = |list: &[String]| {
            names().any(|n| list.iter().any(|l| l == n || l.eq_ignore_ascii_case(n)))
        };
        let allowed = match self.rule(tool) {
            Some(Rule::Mode(m)) => *m == Mode::Allow,
            Some(Rule::Allow(a)) => listed(&a.allow),
            Some(Rule::Deny(d)) => !listed(&d.deny),
            // A public share is opt-in: no entry is a no, whatever `control:` says.
            None if tool == SHARE => false,
            None => self.control != Some(Mode::Deny),
        };
        if allowed {
            return Verdict::Allowed;
        }
        Verdict::Denied(format!(
            "this project's atlas.yaml denies agents {tool} on {target}: ask the developer to \
             run it, or to allow it under `agents:` in atlas.yaml"
        ))
    }

    /// True when the policy restricts nothing (the default).
    pub fn is_open(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(yaml: &str) -> AgentsPolicy {
        serde_norway::from_str(yaml).unwrap()
    }

    fn allowed(p: &AgentsPolicy, tool: &str, target: &str) -> bool {
        p.decide(tool, target, &[]) == Verdict::Allowed
    }

    #[test]
    fn absent_policy_allows_every_tool() {
        let p = AgentsPolicy::default();
        assert!(p.is_open());
        for t in POLICY_TOOLS {
            assert!(allowed(&p, t, "api"), "{t}");
        }
    }

    #[test]
    fn control_deny_is_the_one_line_read_only_switch() {
        let p = policy("control: deny");
        for t in POLICY_TOOLS {
            assert!(!allowed(&p, t, "api"), "{t}");
        }
        assert!(allowed(&policy("control: allow"), "restart_service", "api"));
    }

    #[test]
    fn the_tools_own_entry_beats_control() {
        let p = policy("control: deny\nrestart_service: allow");
        assert!(allowed(&p, "restart_service", "api"));
        assert!(!allowed(&p, "stop_service", "api"));
        let p = policy("control: allow\nrun_action: deny");
        assert!(!allowed(&p, "run_action", "m"));
        assert!(allowed(&p, "restart_service", "api"));
    }

    #[test]
    fn allow_list_admits_only_the_listed_services() {
        let p = policy("control: deny\nrestart_service: { allow: [worker] }");
        assert!(allowed(&p, "restart_service", "worker"));
        assert!(!allowed(&p, "restart_service", "api"));
        assert!(
            !allowed(&p, "start_service", "worker"),
            "other tools stay denied"
        );
    }

    #[test]
    fn deny_list_blocks_only_the_listed_services() {
        let p = policy("stop_service: { deny: [db] }");
        assert!(!allowed(&p, "stop_service", "db"));
        assert!(allowed(&p, "stop_service", "api"));
        assert!(allowed(&p, "restart_service", "db"), "a list is per tool");
    }

    #[test]
    fn an_empty_allow_list_denies_everything_and_an_empty_deny_list_nothing() {
        let p = policy("restart_service: { allow: [] }\nstop_service: { deny: [] }");
        assert!(!allowed(&p, "restart_service", "api"));
        assert!(allowed(&p, "stop_service", "api"));
    }

    #[test]
    fn action_lists_match_the_key_or_the_label_whichever_the_agent_used() {
        let p = policy("run_action: { allow: [Migrate, x] }");
        // The agent said "m"; the resolved action is {key m, label Migrate}.
        assert_eq!(
            p.decide("run_action", "m", &["m", "Migrate"]),
            Verdict::Allowed
        );
        assert_eq!(
            p.decide("run_action", "migrate", &["m", "Migrate"]),
            Verdict::Allowed
        );
        assert!(matches!(
            p.decide("run_action", "w", &["w", "Wipe DB"]),
            Verdict::Denied(_)
        ));
        let p = policy("run_action: { deny: [Wipe DB] }");
        assert!(matches!(
            p.decide("run_action", "w", &["w", "Wipe DB"]),
            Verdict::Denied(_)
        ));
        assert_eq!(
            p.decide("run_action", "m", &["m", "Migrate"]),
            Verdict::Allowed
        );
    }

    #[test]
    fn up_and_reload_are_modes_that_fall_back_to_control() {
        let p = policy("up: deny");
        assert!(!allowed(&p, "up", "stack"));
        assert!(allowed(&p, "reload", "atlas.yaml"), "own entry per tool");
        let p = policy("control: deny\nreload: allow");
        assert!(!allowed(&p, "up", "stack"));
        assert!(allowed(&p, "reload", "atlas.yaml"));
        let Verdict::Denied(msg) = policy("control: deny").decide("up", "stack", &[]) else {
            panic!("expected a denial");
        };
        assert!(msg.contains("atlas.yaml denies agents up:"), "{msg}");
        assert!(msg.contains("ask the developer"), "{msg}");
        // A list makes no sense for a whole-stack tool: refuse it instead of guessing.
        assert!(serde_norway::from_str::<AgentsPolicy>("up: { allow: [api] }").is_err());
    }

    #[test]
    fn denial_names_tool_target_and_what_to_do() {
        let Verdict::Denied(msg) = policy("control: deny").decide("restart_service", "api", &[])
        else {
            panic!("expected a denial");
        };
        assert!(
            msg.contains("atlas.yaml denies agents restart_service on api"),
            "{msg}"
        );
        assert!(msg.contains("ask the developer"), "{msg}");
    }

    #[test]
    fn unknown_keys_and_bad_values_are_errors_not_silent_allow_all() {
        // A typo must never leave the project open while looking restricted.
        assert!(serde_norway::from_str::<AgentsPolicy>("restart_servce: deny").is_err());
        assert!(serde_norway::from_str::<AgentsPolicy>("control: maybe").is_err());
        assert!(serde_norway::from_str::<AgentsPolicy>("restart_service: { alow: [a] }").is_err());
    }

    #[test]
    fn project_config_parses_agents_and_defaults_to_open() {
        let cfg: crate::ProjectConfig = serde_norway::from_str(
            "name: p\nservices: { api: { command: x } }\nagents: { control: deny }",
        )
        .unwrap();
        assert_eq!(cfg.agents.control, Some(Mode::Deny));
        let cfg: crate::ProjectConfig =
            serde_norway::from_str("name: p\nservices: { api: { command: x } }").unwrap();
        assert!(cfg.agents.is_open());
    }

    // #882: a share puts a service on the internet, so an agent needs it allowed by name or by tool; `control: allow`
    // or no policy at all is not enough.
    #[test]
    fn share_is_denied_to_agents_unless_the_project_allows_it() {
        assert!(!allowed(&AgentsPolicy::default(), SHARE, "web"));
        assert!(!allowed(&policy("control: allow"), SHARE, "web"));
        assert!(allowed(&policy("share: allow"), SHARE, "web"));
        let only_web = policy("share: { allow: [web] }");
        assert!(allowed(&only_web, SHARE, "web"));
        assert!(!allowed(&only_web, SHARE, "admin"));
    }
}
