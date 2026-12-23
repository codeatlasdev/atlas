//! The plan windows `atlas crew status` prints (#1267): one line per engine account, from hostd's `crew_plan_usage`.

use atlas_i18n::t;
use serde_json::Value;

/// The readings in what `atlas hostd --crew-call crew_plan_usage` printed; `None` for a hostd that does not have the command.
pub fn readings(stdout: &str) -> Option<Vec<Value>> {
    let v: Value = serde_json::from_str(stdout.trim()).ok()?;
    v["readings"].as_array().cloned()
}

fn window_name(w: &Value) -> String {
    let name = w["name"].as_str().unwrap_or_default();
    let name = match name {
        "5h" => t!("cmd_crew_plan_window_5h"),
        "week" => t!("cmd_crew_plan_window_week"),
        "month" => t!("cmd_crew_plan_window_month"),
        other => other.to_string(),
    };
    match w["provider"].as_str() {
        Some(p) => format!("{p} {name}"),
        None => name,
    }
}

fn reset(at: u64) -> String {
    jiff::Timestamp::from_second(at as i64)
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%d/%m %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// One line per account. `now`: unix seconds, for the age of a stale reading.
pub fn lines(readings: &[Value], now: u64) -> Vec<String> {
    readings
        .iter()
        .map(|r| {
            let engine = r["engine"].as_str().unwrap_or_default();
            let who = match r["label"].as_str().filter(|l| !l.is_empty()) {
                Some(label) => format!("{engine} · {label}"),
                None => engine.to_string(),
            };
            let windows: Vec<String> = r["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|w| {
                    let pct = w["used_pct"].as_u64().unwrap_or(0);
                    let window = window_name(w);
                    match w["resets_at"].as_u64() {
                        Some(at) => t!(
                            "cmd_crew_plan_window_resets",
                            window = window,
                            pct = pct,
                            when = reset(at)
                        ),
                        None => t!("cmd_crew_plan_window", window = window, pct = pct),
                    }
                })
                .collect();
            if windows.is_empty() {
                return t!("cmd_crew_plan_none", account = who);
            }
            let line = format!("{who}: {}", windows.join(", "));
            match r["read_at"].as_u64().filter(|_| r["state"] == "stale") {
                Some(at) => t!(
                    "cmd_crew_plan_stale",
                    line = line,
                    minutes = now.saturating_sub(at) / 60
                ),
                None => line,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_per_account_with_no_number_where_there_is_none() {
        let reply = r#"{"readings":[
            {"engine":"claude","label":"Work","state":"stale","read_at":1000,"windows":[{"name":"week","used_pct":85}]},
            {"engine":"opencode","label":"","state":"not_available","reason":"unsupported","windows":[]}]}"#;
        let got = lines(&readings(reply).unwrap(), 1000 + 40 * 60);
        assert_eq!(got.len(), 2);
        assert!(
            got[0].starts_with("claude · Work: ")
                && got[0].contains("85%")
                && got[0].contains("40"),
            "{}",
            got[0]
        );
        assert!(
            got[1].contains("opencode") && !got[1].contains('%'),
            "{}",
            got[1]
        );
        assert!(readings("error: unknown command").is_none());
    }
}
