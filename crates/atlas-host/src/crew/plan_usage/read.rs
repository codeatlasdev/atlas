//! What each engine exposes of its plan windows, and how hostd asks. None of these starts a model turn, so reading
//! never spends the plan, and none prints a credential. Confirmed on the engines installed on 2026-12-22 (the recorded
//! answers are in `testdata/`, made from their real output):
//!
//! | engine | version | source |
//! |---|---|---|
//! | claude | 2.1.340 | the `get_usage` control request of `-p --input-format stream-json` (what its `/usage` screen reads) |
//! | codex | 0.179.0 | `account/rateLimits/read` of `codex app-server` (its `generate-json-schema` names the shape) |
//! | omp | 19.8.10 | `omp usage --json` (every provider omp is signed in to; `packages/ai/src/usage.ts` is the shape) |
//! | opencode | 2.0.16 | none: `opencode stats` counts tokens and has no plan window, so it is "not available" |

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One window of a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Window {
    /// `5h`, `week`, `month`, else `<hours>h`.
    pub name: String,
    pub window_mins: u64,
    /// Whole percent of the window used, as the engine says it.
    pub used_pct: u32,
    /// Unix seconds; absent when the engine does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
    /// The provider, for an engine signed in to several (omp).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// Why there is no number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    /// The engine is not on this server.
    NotInstalled,
    SignedOut,
    /// This sign-in has no plan windows (an API key, a plan the engine reports no limit of).
    NoPlan,
    /// The engine has no readable source.
    Unsupported,
    /// The answer is not in the shape this hostd reads.
    Unreadable,
    /// The engine could not be run or did not answer: the last good value still stands, as stale.
    Failed,
}

/// A read that gave no numbers; `why` goes to hostd's log, never to a client.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Miss {
    pub reason: Reason,
    pub why: String,
}

pub(crate) type Reading = Result<Vec<Window>, Miss>;

fn miss(reason: Reason, why: impl Into<String>) -> Miss {
    Miss {
        reason,
        why: why.into(),
    }
}

/// The argv and the stdin lines that ask `engine`; `None`: it has no source.
pub(crate) fn request(engine: &str) -> Option<(&'static [&'static str], String)> {
    let lines = |v: &[Value]| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    match engine {
        "claude" => Some((
            &[
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--no-session-persistence",
                "--strict-mcp-config",
                "--setting-sources",
                "",
            ],
            lines(&[json!({"type": "control_request", "request_id": "usage",
                           "request": {"subtype": "get_usage", "skip_behaviors": true}})]),
        )),
        "codex" => Some((
            &["app-server"],
            lines(&[
                json!({"id": 1, "method": "initialize",
                       "params": {"clientInfo": {"name": "atlas", "title": "Atlas", "version": env!("CARGO_PKG_VERSION")}}}),
                json!({"method": "initialized"}),
                json!({"id": 2, "method": "account/rateLimits/read"}),
            ]),
        )),
        "omp" => Some((&["usage", "--json", "--no-extensions"], String::new())),
        _ => None,
    }
}

/// Whether `line` is the answer [`parse`] waits for (omp prints one document and exits, so it is read to the end).
pub(crate) fn answers(engine: &str, line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    match engine {
        "claude" => v["type"] == "control_response" && v["response"]["request_id"] == "usage",
        "codex" => v["id"] == 2,
        _ => false,
    }
}

/// The windows in what `engine` printed.
pub(crate) fn parse(engine: &str, out: &str) -> Reading {
    match engine {
        "claude" => claude(out),
        "codex" => codex(out),
        "omp" => omp(out),
        _ => Err(miss(
            Reason::Unsupported,
            format!("{engine} has no readable source"),
        )),
    }
}

fn answer(engine: &str, out: &str) -> Result<Value, Miss> {
    out.lines()
        .find(|l| answers(engine, l))
        .and_then(|l| serde_json::from_str(l).ok())
        .ok_or_else(|| {
            miss(
                Reason::Failed,
                format!("{engine} ended without answering the usage request"),
            )
        })
}

fn window(mins: u64, used: f64, resets_at: Option<u64>, provider: Option<&str>) -> Window {
    let name = match mins {
        300 => "5h".to_string(),
        10_080 => "week".to_string(),
        43_200 => "month".to_string(),
        m => format!("{}h", m / 60),
    };
    Window {
        name,
        window_mins: mins,
        used_pct: used.round().max(0.0) as u32,
        resets_at,
        provider: provider.map(str::to_string),
    }
}

fn claude(out: &str) -> Reading {
    let v = answer("claude", out)?;
    let r = &v["response"];
    if r["subtype"] != "success" {
        return Err(miss(
            Reason::Unsupported,
            format!("claude refused get_usage: {}", r["error"]),
        ));
    }
    let body = &r["response"];
    match body["rate_limits_available"].as_bool() {
        Some(false) => {
            return Err(miss(Reason::NoPlan, "claude: rate_limits_available=false"));
        }
        Some(true) => {}
        None => {
            return Err(miss(
                Reason::Unreadable,
                "claude: no rate_limits_available in the answer",
            ));
        }
    }
    let limits = &body["rate_limits"];
    if limits.is_null() {
        return Err(miss(
            Reason::Failed,
            "claude: the limits could not be fetched",
        ));
    }
    let mut windows = vec![];
    for (field, mins) in [("five_hour", 300), ("seven_day", 10_080)] {
        let w = &limits[field];
        if w.is_null() {
            continue;
        }
        let Some(used) = w["utilization"].as_f64() else {
            return Err(miss(
                Reason::Unreadable,
                format!("claude: {field}.utilization is not a number"),
            ));
        };
        let resets = w["resets_at"]
            .as_str()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .map(|t| t.as_second().max(0) as u64);
        windows.push(window(mins, used, resets, None));
    }
    if windows.is_empty() {
        return Err(miss(
            Reason::Unreadable,
            "claude: rate_limits has neither five_hour nor seven_day",
        ));
    }
    Ok(windows)
}

/// When codex's used-up windows open again, in unix seconds: the latest of them, and nothing when no window of the
/// snapshot (`rateLimits`) is full or says when.
pub(crate) fn codex_reset(limits: &Value) -> Option<u64> {
    ["primary", "secondary"]
        .iter()
        .map(|field| &limits[*field])
        .filter(|w| w["usedPercent"].as_f64().is_some_and(|used| used >= 100.0))
        .filter_map(|w| w["resetsAt"].as_u64())
        .max()
}

fn codex(out: &str) -> Reading {
    let v = answer("codex", out)?;
    if let Some(e) = v.get("error") {
        let text = e["message"].as_str().unwrap_or_default();
        let reason = if text.contains("authentication required") {
            Reason::SignedOut
        } else {
            Reason::Failed
        };
        return Err(miss(reason, format!("codex: {text}")));
    }
    let limits = &v["result"]["rateLimits"];
    if !limits.is_object() {
        return Err(miss(
            Reason::Unreadable,
            "codex: no rateLimits in the answer",
        ));
    }
    let mut windows = vec![];
    for field in ["primary", "secondary"] {
        let w = &limits[field];
        if w.is_null() {
            continue;
        }
        let (Some(used), Some(mins)) =
            (w["usedPercent"].as_f64(), w["windowDurationMins"].as_u64())
        else {
            return Err(miss(
                Reason::Unreadable,
                format!("codex: {field} has no usedPercent or windowDurationMins"),
            ));
        };
        windows.push(window(mins, used, w["resetsAt"].as_u64(), None));
    }
    if windows.is_empty() {
        return Err(miss(Reason::NoPlan, "codex: the plan has no window"));
    }
    Ok(windows)
}

/// Only the windows every request counts against: a window of one model tier (`scope.tier`) is left out.
fn omp(out: &str) -> Reading {
    // Through the spawn helper stderr shares the stream, so the document starts at its own line.
    let start = out
        .find("\n{")
        .map(|i| i + 1)
        .or_else(|| out.starts_with('{').then_some(0))
        .ok_or_else(|| miss(Reason::Failed, "omp usage printed no JSON"))?;
    let v: Value = serde_json::Deserializer::from_str(&out[start..])
        .into_iter()
        .next()
        .and_then(Result::ok)
        .ok_or_else(|| {
            miss(
                Reason::Unreadable,
                "omp usage printed JSON that does not parse",
            )
        })?;
    let Some(reports) = v["reports"].as_array() else {
        return Err(miss(Reason::Unreadable, "omp usage: no `reports`"));
    };
    let mut windows = vec![];
    for report in reports {
        let provider = report["provider"].as_str();
        for l in report["limits"].as_array().into_iter().flatten() {
            if !l["scope"]["tier"].is_null() {
                continue;
            }
            let (Some(used), Some(ms)) = (
                l["amount"]["usedFraction"].as_f64(),
                l["window"]["durationMs"].as_u64(),
            ) else {
                continue;
            };
            let resets = l["window"]["resetsAt"].as_u64().map(|ms| ms / 1000);
            windows.push(window(ms / 60_000, used * 100.0, resets, provider));
        }
    }
    if windows.is_empty() {
        // Never "signed out" from here: `omp usage` knows only the OAuth logins that have a plan (a disabled one stays
        // listed for ever), while omp may run on an API key or a proxy. Whether it is signed in is the sign-in check's.
        return Err(miss(
            Reason::NoPlan,
            "omp: no provider reports a plan window",
        ));
    }
    Ok(windows)
}
