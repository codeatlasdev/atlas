//! The engine settings of a crewmate (#1064): what it may be set to, and the argv each engine takes it as.
//!
//! An engine keeps what it was started with in its session, so a setting that only reaches a new session never reaches a
//! crewmate that resumes one (measured on omp 19.7: a level stored in a session beats the config overlay, and an overlay's
//! `defaultThinkingLevel` is not read at all). Every turn therefore applies the setting itself, to the session it runs in:
//! omp through its RPC (`set_thinking_level`, `set_model`, answered before the prompt is sent, and read back from
//! `get_state`), claude and codex through flags of the run, which they take per run and a resumed session included.
//! opencode has no reasoning level of hostd's to set (its model variant is part of the model name).

use std::collections::BTreeMap;

pub use crate::crew::store::Observed;
use crate::crew::store::{EngineConfig, EngineSettings};

/// The omp model roles an owner can point at a model.
pub(crate) const OMP_ROLES: [&str; 3] = ["smol", "slow", "plan"];

/// The reasoning levels `kind` takes, in the engine's own words; none: nothing to set.
/// - omp: `--thinking` / `set_thinking_level` (`auto` lets omp pick the effort per turn);
/// - claude: `--effort`, which has no `off`;
/// - codex: `model_reasoning_effort`.
pub(crate) fn thinking_levels(kind: &str) -> &'static [&'static str] {
    match kind {
        "omp" => &[
            "off", "minimal", "low", "medium", "high", "xhigh", "max", "auto",
        ],
        "claude" => &["low", "medium", "high", "xhigh", "max"],
        "codex" => &["minimal", "low", "medium", "high", "xhigh"],
        _ => &[],
    }
}

/// Smallest and largest compaction threshold hostd takes: below it omp compacts every round (a summary of its own
/// costs more than it frees, measured in #923), above it the model's window is no limit.
pub(crate) const COMPACTION_RANGE: std::ops::RangeInclusive<u64> = 10_000..=10_000_000;

const MAX_VALUE: usize = 200;

/// A model name or role value is a word of the engine's CLI: not blank, not a flag, not a line.
fn word(field: &str, v: &str) -> Result<(), String> {
    if v.trim().is_empty()
        || v.len() > MAX_VALUE
        || v.starts_with('-')
        || v.chars().any(char::is_control)
    {
        return Err(format!(
            "{field} must be a model name of at most {MAX_VALUE} characters, not starting with '-'"
        ));
    }
    Ok(())
}

/// Whether `engine` can be given what it holds, said for a person. The same check for `crewmate_create`,
/// `crewmate_update` and a group's defaults.
pub(crate) fn check(engine: &EngineConfig) -> Result<(), String> {
    let kind = engine.kind.as_str();
    let s = &engine.settings;
    if let Some(m) = &engine.model
        && matches!(kind, "omp" | "claude")
    {
        word("model", m)?;
    }
    if let Some(level) = &s.thinking {
        let levels = thinking_levels(kind);
        if levels.is_empty() {
            return Err(format!("{kind} has no thinking level to set"));
        }
        if !levels.contains(&level.as_str()) {
            return Err(format!(
                "thinking level '{level}' is not one of {kind}'s: {}",
                levels.join(", ")
            ));
        }
    }
    if !s.model_roles.is_empty() {
        if kind != "omp" {
            return Err(format!("{kind} has no model roles"));
        }
        for (role, model) in &s.model_roles {
            if !OMP_ROLES.contains(&role.as_str()) {
                return Err(format!(
                    "model role '{role}' is not one of omp's: {}",
                    OMP_ROLES.join(", ")
                ));
            }
            word(&format!("model role {role}"), model)?;
        }
    }
    if let Some(n) = s.compaction_threshold_tokens {
        if kind != "omp" {
            return Err(format!("{kind} has no compaction threshold"));
        }
        if !COMPACTION_RANGE.contains(&n) {
            return Err(format!(
                "compaction_threshold_tokens must be between {} and {}",
                COMPACTION_RANGE.start(),
                COMPACTION_RANGE.end()
            ));
        }
    }
    Ok(())
}

/// What omp is started with for `engine`: its model, its model roles. Flags with `=`, so a value is never read as another flag.
pub(crate) fn omp_args(engine: &EngineConfig) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(m) = &engine.model {
        v.push(format!("--model={m}"));
    }
    if let Some(t) = &engine.settings.thinking {
        v.push(format!("--thinking={t}"));
    }
    v.extend(role_args(&engine.settings.model_roles));
    v
}

/// `--smol=…`, `--slow=…`, `--plan=…`.
pub(crate) fn role_args(roles: &BTreeMap<String, String>) -> Vec<String> {
    roles.iter().map(|(r, m)| format!("--{r}={m}")).collect()
}

/// The omp `--config` overlay lines of `settings`, appended to hostd's own.
pub(crate) fn omp_overlay(settings: &EngineSettings) -> String {
    settings
        .compaction_threshold_tokens
        .map_or(String::new(), |n| {
            format!("compaction:\n  thresholdTokens: {n}\n")
        })
}

/// claude's flags: `--model` and `--effort`, for a new session and a resumed one alike (claude takes both per run).
pub(crate) fn claude_args(engine: &EngineConfig) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(m) = &engine.model {
        v.push(format!("--model={m}"));
    }
    if let Some(t) = &engine.settings.thinking {
        v.push(format!("--effort={t}"));
    }
    v
}

/// codex's `-c` override of the reasoning effort (a TOML string), for a new thread and a resumed one alike.
pub(crate) fn codex_args(engine: &EngineConfig) -> Vec<String> {
    engine
        .settings
        .thinking
        .iter()
        .flat_map(|t| ["-c".to_string(), format!("model_reasoning_effort=\"{t}\"")])
        .collect()
}

/// The note for the task when the engine runs a level other than the one set (`wanted`), or none when it is what was set.
pub(crate) fn clamped_note(engine: &str, wanted: &str, seen: &Observed) -> Option<String> {
    let got = seen.thinking.as_deref()?;
    (got != wanted && wanted != "auto").then(|| {
        format!(
            "{engine} runs this at thinking level '{got}', not the '{wanted}' set for this crewmate (its model does not take it)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(kind: &str, f: impl FnOnce(&mut EngineConfig)) -> EngineConfig {
        let mut e = EngineConfig {
            kind: kind.into(),
            provider: None,
            base_url: None,
            model: None,
            settings: Default::default(),
        };
        f(&mut e);
        e
    }

    #[test]
    fn each_engine_takes_only_its_own_words() {
        let ok = |k, l: &str| check(&engine(k, |e| e.settings.thinking = Some(l.into())));
        assert!(ok("omp", "off").is_ok());
        assert!(ok("claude", "max").is_ok());
        assert!(ok("codex", "minimal").is_ok());
        // claude has no off, codex no max, opencode nothing to set, and nobody takes a made-up word.
        assert!(ok("claude", "off").unwrap_err().contains("low, medium"));
        assert!(ok("codex", "max").is_err());
        assert!(
            ok("opencode", "low")
                .unwrap_err()
                .contains("no thinking level")
        );
        assert!(ok("omp", "ludicrous").is_err());
    }

    #[test]
    fn roles_and_compaction_are_omps_and_bounded() {
        let roles = |k, role: &str, m: &str| {
            check(&engine(k, |e| {
                e.settings.model_roles.insert(role.into(), m.into());
            }))
        };
        assert!(roles("omp", "smol", "anthropic/claude-haiku-4-5").is_ok());
        assert!(roles("omp", "genius", "x").is_err());
        assert!(roles("omp", "smol", "--auto-approve").is_err());
        assert!(roles("claude", "smol", "x").is_err());
        let tokens = |k, n| {
            check(&engine(k, |e| {
                e.settings.compaction_threshold_tokens = Some(n)
            }))
        };
        assert!(tokens("omp", 70_000).is_ok());
        assert!(tokens("omp", 5).is_err());
        assert!(tokens("codex", 70_000).is_err());
    }

    #[test]
    fn a_model_that_is_a_flag_is_refused_for_the_engines_that_take_it_as_one() {
        assert!(
            check(&engine("claude", |e| e.model =
                Some("--dangerously-skip-permissions".into())))
            .is_err()
        );
        assert!(check(&engine("omp", |e| e.model = Some("sonnet".into()))).is_ok());
    }

    #[test]
    fn the_argv_of_each_engine_carries_the_setting() {
        let full = engine("omp", |e| {
            e.model = Some("anthropic/claude-sonnet-4-5".into());
            e.settings.thinking = Some("low".into());
            e.settings.model_roles.insert("smol".into(), "m1".into());
            e.settings.compaction_threshold_tokens = Some(70_000);
        });
        assert_eq!(
            omp_args(&full),
            [
                "--model=anthropic/claude-sonnet-4-5",
                "--thinking=low",
                "--smol=m1"
            ]
        );
        assert_eq!(
            omp_overlay(&full.settings),
            "compaction:\n  thresholdTokens: 70000\n"
        );
        let c = engine("claude", |e| {
            e.model = Some("opus".into());
            e.settings.thinking = Some("high".into());
        });
        assert_eq!(claude_args(&c), ["--model=opus", "--effort=high"]);
        let x = engine("codex", |e| e.settings.thinking = Some("minimal".into()));
        assert_eq!(codex_args(&x), ["-c", "model_reasoning_effort=\"minimal\""]);
        assert!(codex_args(&engine("codex", |_| {})).is_empty());
    }

    #[test]
    fn a_clamped_level_is_said_and_an_honoured_one_is_not() {
        let seen = |l: &str| Observed {
            thinking: Some(l.into()),
            model: None,
        };
        assert!(clamped_note("omp", "xhigh", &seen("high")).is_some());
        assert!(clamped_note("omp", "high", &seen("high")).is_none());
        assert!(clamped_note("omp", "auto", &seen("medium")).is_none());
    }
}
