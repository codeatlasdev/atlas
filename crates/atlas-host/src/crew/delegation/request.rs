//! The arguments of `delegate`, checked. The agent wrote them: every one is bounded, and none is trusted.

use serde_json::Value;

/// The longest objective and context, in characters: a task's prompt is at most 20 000 and carries both.
const MAX_OBJECTIVE: usize = 8_000;
const MAX_CONTEXT: usize = 8_000;
const MAX_TO: usize = 200;
const MAX_PATHS: usize = 20;
const MAX_PATH: usize = 300;
/// The longest wall limit a budget may ask: a day.
const MAX_WALL_MINUTES: u64 = 24 * 60;

/// What `delegate` was asked.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Request {
    /// The recipient: a crewmate id, or its name.
    pub to: String,
    pub objective: String,
    pub context: Option<String>,
    pub paths: Vec<String>,
    pub wait: bool,
    /// The task may only look (`Task::read_only`). A read-only parent's child is read-only whatever this says.
    pub read_only: bool,
    pub budget: Cap,
}

/// The `budget` argument: what the agent says the child may spend at most. A field left out asks for the parent's remainder.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Cap {
    pub tokens: Option<u64>,
    pub usd: Option<f64>,
    pub wall_minutes: Option<u32>,
}

impl Request {
    /// Read `args` (`{to, objective, context?, paths?, wait?, read_only?, budget?}`): the first thing wrong is the error the agent
    /// reads.
    pub(super) fn parse(args: &Value) -> Result<Self, String> {
        let text = |key: &str, max: usize, required: bool| -> Result<Option<String>, String> {
            match &args[key] {
                Value::Null if !required => Ok(None),
                Value::String(s) if !s.trim().is_empty() => {
                    if s.chars().count() > max {
                        return Err(format!("delegate: {key} is at most {max} characters"));
                    }
                    Ok(Some(s.trim().to_string()))
                }
                Value::String(_) | Value::Null if required => {
                    Err(format!("delegate: {key} must not be empty"))
                }
                Value::String(_) => Ok(None),
                _ => Err(format!("delegate: {key} must be a string")),
            }
        };
        let to = text("to", MAX_TO, true)?.unwrap_or_default();
        let objective = text("objective", MAX_OBJECTIVE, true)?.unwrap_or_default();
        let context = text("context", MAX_CONTEXT, false)?;
        let paths = match &args["paths"] {
            Value::Null => vec![],
            Value::Array(list) => {
                if list.len() > MAX_PATHS {
                    return Err(format!("delegate: paths holds at most {MAX_PATHS} paths"));
                }
                list.iter()
                    .map(|p| match p.as_str() {
                        Some(s)
                            if !s.trim().is_empty()
                                && s.chars().count() <= MAX_PATH
                                && !s.chars().any(char::is_control) =>
                        {
                            Ok(s.trim().to_string())
                        }
                        _ => Err(format!(
                            "delegate: a path is 1 to {MAX_PATH} characters on one line"
                        )),
                    })
                    .collect::<Result<_, _>>()?
            }
            _ => return Err("delegate: paths must be a list of strings".into()),
        };
        let wait = match &args["wait"] {
            Value::Null => false,
            Value::Bool(b) => *b,
            _ => return Err("delegate: wait must be true or false".into()),
        };
        let read_only = match &args["read_only"] {
            Value::Null => false,
            Value::Bool(b) => *b,
            _ => return Err("delegate: read_only must be true or false".into()),
        };
        Ok(Self {
            to,
            objective,
            context,
            paths,
            wait,
            read_only,
            budget: Cap::parse(&args["budget"])?,
        })
    }
}

impl Cap {
    fn parse(v: &Value) -> Result<Self, String> {
        let obj = match v {
            Value::Null => return Ok(Self::default()),
            Value::Object(o) => o,
            _ => return Err("delegate: budget must be an object".into()),
        };
        let mut cap = Cap::default();
        for (k, val) in obj {
            match k.as_str() {
                "tokens" => {
                    cap.tokens = Some(
                        val.as_u64()
                            .filter(|n| *n >= 1)
                            .ok_or("delegate: budget.tokens is a whole number of at least 1")?,
                    )
                }
                "usd" => {
                    cap.usd = Some(
                        val.as_f64()
                            .filter(|n| n.is_finite() && *n > 0.0)
                            .ok_or("delegate: budget.usd is a number above 0")?,
                    )
                }
                "wall_minutes" => {
                    cap.wall_minutes = Some(
                        val.as_u64()
                            .filter(|n| (1..=MAX_WALL_MINUTES).contains(n))
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or("delegate: budget.wall_minutes is 1 to 1440")?,
                    )
                }
                other => {
                    return Err(format!(
                        "delegate: budget has tokens, usd and wall_minutes, not {other:?}"
                    ));
                }
            }
        }
        Ok(cap)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_the_agent_wrote_is_bounded_and_the_first_fault_is_named() {
        let ok = Request::parse(
            &json!({"to": " Reviewer ", "objective": "review PR 7", "wait": true,
            "paths": ["src/a.rs"], "budget": {"tokens": 5000, "usd": 0.5, "wall_minutes": 10}}),
        )
        .unwrap();
        assert_eq!(ok.to, "Reviewer");
        assert!(ok.wait);
        assert_eq!(
            ok.budget,
            Cap {
                tokens: Some(5000),
                usd: Some(0.5),
                wall_minutes: Some(10)
            }
        );
        for (args, fault) in [
            (json!({"objective": "x"}), "to must not be empty"),
            (
                json!({"to": "a", "objective": "  "}),
                "objective must not be empty",
            ),
            (
                json!({"to": "a", "objective": 3}),
                "objective must be a string",
            ),
            (
                json!({"to": "a", "objective": "x".repeat(MAX_OBJECTIVE + 1)}),
                "objective is at most",
            ),
            (
                json!({"to": "a", "objective": "x", "wait": "yes"}),
                "wait must be true or false",
            ),
            (
                json!({"to": "a", "objective": "x", "paths": "a"}),
                "paths must be a list",
            ),
            (
                json!({"to": "a", "objective": "x", "paths": ["a\nb"]}),
                "one line",
            ),
            (
                json!({"to": "a", "objective": "x", "budget": {"tokens": 0}}),
                "budget.tokens",
            ),
            (
                json!({"to": "a", "objective": "x", "budget": {"usd": -1}}),
                "budget.usd",
            ),
            (
                json!({"to": "a", "objective": "x", "budget": {"wall_minutes": 1441}}),
                "budget.wall_minutes",
            ),
            (
                json!({"to": "a", "objective": "x", "budget": {"cpu": 1}}),
                "not \"cpu\"",
            ),
        ] {
            let e = Request::parse(&args).unwrap_err();
            assert!(e.contains(fault), "{args}: {e}");
        }
        let many: Vec<String> = (0..=MAX_PATHS).map(|i| format!("p{i}")).collect();
        assert!(
            Request::parse(&json!({"to": "a", "objective": "x", "paths": many}))
                .unwrap_err()
                .contains("at most 20")
        );
    }
}
