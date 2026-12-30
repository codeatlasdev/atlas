//! `atlas crew resources <ssh-target>`: the CPU, disk and heavy-job limits of a crew server, of one group or of one
//! crewmate, and what a crewmate has used (#710). It asks the running hostd through its client (`atlas hostd --crew-call`),
//! as the crew user, the same commands the desktop and the phone send.

use anyhow::{Context, Result, bail};
use atlas_host::crew::spawn::cgroup::human;
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::{SshPort, layout};
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct ResourcesArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// The crewmate (its id) whose limits and usage to show or change
    #[arg(long, value_name = "ID", global = true, conflicts_with = "group")]
    pub crewmate: Option<String>,
    /// The group (its id) whose limits to show or change; without --crewmate or --group, the server's
    #[arg(long, value_name = "ID", global = true)]
    pub group: Option<String>,
    /// Print the reply as JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub action: Option<Action>,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Change limits (what is not named stays as it is)
    Set(SetArgs),
}

#[derive(Debug, Args, Default)]
pub struct SetArgs {
    /// A CPU cap, in percent of one core (200 or 200% is two cores), at least 10
    #[arg(long, value_name = "PERCENT")]
    pub cpu: Option<String>,
    /// A disk read cap, bytes per second (50M, 1G), at least 1M
    #[arg(long, value_name = "SIZE")]
    pub io_read: Option<String>,
    /// A disk write cap, bytes per second (50M, 1G), at least 1M
    #[arg(long, value_name = "SIZE")]
    pub io_write: Option<String>,
    /// Minutes one heavy-queue job may hold a slot (1 to 1440), or `none` for no limit
    #[arg(long, value_name = "MINUTES")]
    pub heavy_minutes: Option<String>,
    /// Take a setting off (repeat): the next scope's applies again
    #[arg(long, value_name = "WHAT", value_parser = ["cpu", "io-read", "io-write", "heavy"])]
    pub off: Vec<String>,
}

/// Where a command acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Server,
    Group(String),
    Crewmate(String),
}

/// `200`, `200%` or `1.5` cores written as `150%`: percent of one core.
pub fn parse_percent(text: &str) -> Result<u32> {
    let t = text.trim().trim_end_matches('%');
    t.parse::<u32>()
        .with_context(|| t!("cmd_crew_resources_bad_percent", text = text))
}

/// `50M`, `1G`, `512K` or a plain number of bytes per second.
pub fn parse_size(text: &str) -> Result<u64> {
    let t = text.trim();
    let (num, mult) = match t.chars().last() {
        Some('K' | 'k') => (&t[..t.len() - 1], 1u64 << 10),
        Some('M' | 'm') => (&t[..t.len() - 1], 1 << 20),
        Some('G' | 'g') => (&t[..t.len() - 1], 1 << 30),
        _ => (t, 1),
    };
    num.trim()
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(mult))
        .with_context(|| t!("cmd_crew_resources_bad_size", text = text))
}

/// `none` is no limit (0), a number of minutes otherwise.
pub fn parse_minutes(text: &str) -> Result<i64> {
    if text.trim().eq_ignore_ascii_case("none") {
        return Ok(0);
    }
    text.trim()
        .parse::<i64>()
        .ok()
        .filter(|m| *m >= 1)
        .with_context(|| t!("cmd_crew_resources_bad_minutes", text = text))
}

/// The hostd command and its arguments for a change at `scope`. `Err` for nothing to change.
pub fn set_call(scope: &Scope, a: &SetArgs) -> Result<(&'static str, Value)> {
    let mut v = serde_json::Map::new();
    let (prefix, cmd) = match scope {
        Scope::Server => ("agent_", "crew_resources_set"),
        Scope::Group(id) => {
            v.insert("id".into(), json!(id));
            ("agent_", "group_update")
        }
        Scope::Crewmate(id) => {
            v.insert("id".into(), json!(id));
            ("", "crewmate_limits_set")
        }
    };
    let mut put = |k: &str, x: Value| {
        v.insert(format!("{prefix}{k}"), x);
    };
    if let Some(c) = &a.cpu {
        put("cpu_max_pct", json!(parse_percent(c)?));
    }
    if let Some(c) = &a.io_read {
        put("io_read_bps_max", json!(parse_size(c)?));
    }
    if let Some(c) = &a.io_write {
        put("io_write_bps_max", json!(parse_size(c)?));
    }
    if let Some(c) = &a.heavy_minutes {
        put("heavy_hold_minutes", json!(parse_minutes(c)?));
    }
    for what in &a.off {
        match what.as_str() {
            "cpu" => put("cpu_max_pct", json!(0)),
            "io-read" => put("io_read_bps_max", json!(0)),
            "io-write" => put("io_write_bps_max", json!(0)),
            "heavy" => put("heavy_hold_minutes", json!(-1)),
            other => bail!("{}", t!("cmd_crew_resources_bad_off", what = other)),
        }
    }
    let changes = v.keys().filter(|k| *k != "id").count();
    if changes == 0 {
        bail!("{}", t!("cmd_crew_resources_nothing_to_set"));
    }
    Ok((cmd, Value::Object(v)))
}

/// The hostd command that reads `scope`.
pub fn get_call(scope: &Scope) -> (&'static str, Value) {
    match scope {
        Scope::Server => ("crew_resources_get", json!({})),
        Scope::Group(_) => ("group_list", json!({})),
        Scope::Crewmate(id) => ("crewmate_resources", json!({"id": id})),
    }
}

fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The line that runs a hostd command on the server as the crew user.
pub fn script(cmd: &str, args: &Value) -> String {
    format!(
        "u=$({}); sudo -u \"$u\" {}/atlas hostd --crew-call {cmd} --crew-args {} --dir \"/var/lib/$u/.atlas\"",
        layout::WHICH_USER,
        layout::INSTALL_DIR,
        sq(&args.to_string())
    )
}

fn source_word(v: &Value) -> String {
    match v.as_str().unwrap_or("") {
        "crewmate" => t!("cmd_crew_resources_source_crewmate"),
        "group" => t!("cmd_crew_resources_source_group"),
        "server" => t!("cmd_crew_resources_source_server"),
        _ => t!("cmd_crew_resources_source_built_in"),
    }
}

/// A cap and where it comes from, or "no cap".
fn cap_value(setting: Option<&Value>, fmt: impl Fn(u64) -> String) -> String {
    match setting.and_then(|s| s["value"].as_u64().map(|v| (v, &s["source"]))) {
        Some((v, source)) => format!("{} ({})", fmt(v), source_word(source)),
        None => t!("cmd_crew_resources_no_cap"),
    }
}

fn unavailable(applies: &Value, what: &str) -> Option<String> {
    let c = &applies[what];
    (c["available"] == json!(false)).then(|| {
        t!(
            "cmd_crew_resources_unavailable",
            reason = c["reason"].as_str().unwrap_or("")
        )
    })
}

/// A crewmate's report, as lines.
pub fn crewmate_lines(v: &Value) -> Vec<String> {
    let l = &v["limits"];
    let pct = |n: u64| t!("cmd_crew_resources_percent", pct = n);
    let rate = |n: u64| t!("cmd_crew_resources_per_second", size = human(n));
    let mut out = vec![];
    let cpu =
        unavailable(&v["applies"], "cpu").unwrap_or_else(|| cap_value(l.get("cpu_max_pct"), pct));
    out.push(format!("{}: {cpu}", t!("cmd_crew_resources_cpu")));
    for (label, key) in [
        (t!("cmd_crew_resources_io_read"), "io_read_bps_max"),
        (t!("cmd_crew_resources_io_write"), "io_write_bps_max"),
    ] {
        let value = unavailable(&v["applies"], "io").unwrap_or_else(|| cap_value(l.get(key), rate));
        out.push(format!("{label}: {value}"));
    }
    let hold = &l["heavy_hold_minutes"];
    let minutes = match hold["value"].as_u64() {
        Some(0) | None => t!("cmd_crew_resources_no_limit"),
        Some(m) => t!("cmd_crew_resources_minutes", minutes = m),
    };
    out.push(format!(
        "{}: {minutes} ({})",
        t!("cmd_crew_resources_heavy"),
        source_word(&hold["source"])
    ));
    if let Some(m) = l.get("memory_max").and_then(|m| m["value"].as_u64()) {
        out.push(format!(
            "{}: {} ({})",
            t!("cmd_crew_resources_memory"),
            human(m),
            source_word(&l["memory_max"]["source"])
        ));
    }
    if let Some(m) = v["wall_minutes_per_task"].as_u64() {
        out.push(format!(
            "{}: {}",
            t!("cmd_crew_resources_wall"),
            t!("cmd_crew_resources_minutes", minutes = m)
        ));
    }
    if let Some(n) = v.get("now") {
        out.push(t!(
            "cmd_crew_resources_used",
            cpu = format!("{:.1}", n["cpu_usage_s"].as_f64().unwrap_or(0.0)),
            slowed = format!(
                "{:.0}",
                n["throttled_share"].as_f64().unwrap_or(0.0) * 100.0
            ),
            peak = human(n["memory_peak"].as_u64().unwrap_or(0)),
            read = human(n["io"].as_array().map_or(0, |d| {
                d.iter().filter_map(|x| x["read_bytes"].as_u64()).sum()
            })),
            written = human(n["io"].as_array().map_or(0, |d| {
                d.iter().filter_map(|x| x["write_bytes"].as_u64()).sum()
            }))
        ));
    }
    out
}

/// The server's report (`crew_resources_get`), as lines.
pub fn server_lines(v: &Value) -> Vec<String> {
    let d = &v["defaults"];
    let mut out = vec![];
    let one = |label: String, key: &str, fmt: &dyn Fn(u64) -> String| {
        format!(
            "{label}: {}",
            d[key]
                .as_u64()
                .map_or_else(|| t!("cmd_crew_resources_no_cap"), fmt)
        )
    };
    out.push(match unavailable(&v["applies"], "cpu") {
        Some(why) => format!("{}: {why}", t!("cmd_crew_resources_cpu")),
        None => one(t!("cmd_crew_resources_cpu"), "agent_cpu_max_pct", &|n| {
            t!("cmd_crew_resources_percent", pct = n)
        }),
    });
    for (label, key) in [
        (t!("cmd_crew_resources_io_read"), "agent_io_read_bps_max"),
        (t!("cmd_crew_resources_io_write"), "agent_io_write_bps_max"),
    ] {
        out.push(match unavailable(&v["applies"], "io") {
            Some(why) => format!("{label}: {why}"),
            None => one(label, key, &|n| {
                t!("cmd_crew_resources_per_second", size = human(n))
            }),
        });
    }
    let hold = d["agent_heavy_hold_minutes"]
        .as_u64()
        .unwrap_or(v["heavy_hold_minutes"]["value"].as_u64().unwrap_or(60));
    out.push(format!(
        "{}: {}",
        t!("cmd_crew_resources_heavy"),
        if hold == 0 {
            t!("cmd_crew_resources_no_limit")
        } else {
            t!("cmd_crew_resources_minutes", minutes = hold)
        }
    ));
    out
}

impl AtlasCommand for ResourcesArgs {
    async fn run(self) -> Result<()> {
        let scope = match (&self.crewmate, &self.group) {
            (Some(id), _) => Scope::Crewmate(id.clone()),
            (None, Some(id)) => Scope::Group(id.clone()),
            (None, None) => Scope::Server,
        };
        let (cmd, args) = match &self.action {
            Some(Action::Set(a)) => set_call(&scope, a)?,
            None => get_call(&scope),
        };
        let r = self.ssh.remote(&self.ssh_target);
        let o = r.exec(&script(cmd, &args)).await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!(
                "{}",
                t!(
                    "cmd_crew_resources_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let mut reply: Value = serde_json::from_str(o.stdout.trim())
            .with_context(|| t!("cmd_crew_resources_bad_reply"))?;
        // A group has no read command of its own: its listing has the group.
        if let (Scope::Group(id), None) = (&scope, &self.action) {
            reply = reply["groups"]
                .as_array()
                .and_then(|g| g.iter().find(|g| g["id"] == json!(id)))
                .cloned()
                .with_context(|| t!("cmd_crew_resources_no_group", id = id.as_str()))?;
        }
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        let lines = match (&scope, &self.action) {
            (Scope::Server, _) => server_lines(&reply),
            (Scope::Crewmate(_), None) => crewmate_lines(&reply),
            _ => {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                    t!("cmd_crew_resources_saved")
                );
                return Ok(());
            }
        };
        for l in lines {
            println!("{l}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_percentages_read_the_way_people_write_them() {
        assert_eq!(parse_percent("200").unwrap(), 200);
        assert_eq!(parse_percent(" 150% ").unwrap(), 150);
        assert!(parse_percent("two").is_err());
        assert_eq!(parse_size("50M").unwrap(), 50 << 20);
        assert_eq!(parse_size("1g").unwrap(), 1 << 30);
        assert_eq!(parse_size("512K").unwrap(), 512 << 10);
        assert_eq!(parse_size("1048576").unwrap(), 1 << 20);
        assert!(parse_size("fast").is_err());
        assert_eq!(parse_minutes("45").unwrap(), 45);
        assert_eq!(parse_minutes("None").unwrap(), 0);
        assert!(parse_minutes("0").is_err());
    }

    #[test]
    fn a_change_is_the_command_of_its_scope_with_that_scopes_key_names() {
        let a = SetArgs {
            cpu: Some("200%".into()),
            io_write: Some("50M".into()),
            heavy_minutes: Some("none".into()),
            off: vec!["io-read".into(), "heavy".into()],
            ..SetArgs::default()
        };
        let (cmd, v) = set_call(&Scope::Crewmate("abc".into()), &a).unwrap();
        assert_eq!(cmd, "crewmate_limits_set");
        // `--off heavy` is last, so it wins over `--heavy-minutes none`: it takes the setting off.
        assert_eq!(
            v,
            json!({"id": "abc", "cpu_max_pct": 200, "io_write_bps_max": 52428800,
                   "io_read_bps_max": 0, "heavy_hold_minutes": -1})
        );
        let (cmd, v) = set_call(&Scope::Group("g1".into()), &a).unwrap();
        assert_eq!(cmd, "group_update");
        assert_eq!(v["agent_cpu_max_pct"], 200);
        assert_eq!(v["id"], "g1");
        let (cmd, v) = set_call(&Scope::Server, &a).unwrap();
        assert_eq!(cmd, "crew_resources_set");
        assert!(v.get("id").is_none());
        assert_eq!(v["agent_io_read_bps_max"], 0);
    }

    #[test]
    fn nothing_to_change_is_refused_before_ssh() {
        assert!(set_call(&Scope::Server, &SetArgs::default()).is_err());
    }

    #[test]
    fn the_server_line_quotes_json_for_the_shell() {
        let s = script("crewmate_limits_set", &json!({"id": "it's"}));
        assert!(s.contains("--crew-call crewmate_limits_set"), "{s}");
        assert!(s.contains(r#"'{"id":"it'\''s"}'"#), "{s}");
    }
}
