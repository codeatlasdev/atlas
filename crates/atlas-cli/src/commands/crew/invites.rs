//! `atlas crew invite <ssh-target> …` and `atlas crew invites <ssh-target> …`: invite a person to a crew server with a link
//! (#1313). They ask the running hostd through its client (`atlas hostd --crew-call`), as the crew user, the same commands the
//! desktop and the phone send (`invite_create`, `invite_list`, `invite_renew`, `invite_revoke`); the crew user is the owner.
//! `--json` prints hostd's reply untouched, with the token and the link in it: the one time they exist.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::Args;
use serde_json::{Value, json};

use super::SshPort;
use super::members::{ability_word, projects_word, put_reach, role_word};
use super::resources::script;
use crate::commands::AtlasCommand;

/// The longest an invite lasts (hostd refuses more): 7 days.
const MAX_SECONDS: u64 = 7 * 24 * 3600;
const MIN_SECONDS: u64 = 60;

#[derive(Debug, Args)]
pub struct InviteArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// What they may do: `operator` starts and cancels tasks and answers cards, `viewer` only reads
    #[arg(long, default_value = "operator", value_parser = ["operator", "viewer"])]
    pub role: String,
    /// Invite them to this project only (a group's name or id), with --role in it: they never see another one. Repeat it
    /// for more; without it they see the whole server
    #[arg(long = "project", value_name = "PROJECT")]
    pub projects: Vec<String>,
    /// Their name: what the join sheet fills in as their display name
    #[arg(long)]
    pub name: Option<String>,
    /// A note they read when they join (up to 280 characters)
    #[arg(long)]
    pub note: Option<String>,
    /// How long the invite works: a number and `m`, `h` or `d` (1 minute to 7 days)
    #[arg(long, default_value = "24h", value_parser = parse_expiry)]
    pub expires: u64,
    /// Print hostd's reply as JSON: the link, the code and the id
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct InvitesArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Take this invite back (its id is in the list)
    #[arg(long, value_name = "ID", conflicts_with = "renew")]
    pub revoke: Option<String>,
    /// Make a new link for this pending invite: same role and expiry, and the old link stops working
    #[arg(long, value_name = "ID")]
    pub renew: Option<String>,
    /// Print hostd's reply as JSON
    #[arg(long)]
    pub json: bool,
}

/// `30m`, `24h`, `7d` (or bare seconds) as seconds, within what hostd allows.
pub fn parse_expiry(text: &str) -> Result<u64, String> {
    let bad = || t!("cmd_crew_invite_bad_expiry", value = text);
    let t = text.trim();
    let (digits, unit) = match t.chars().last() {
        Some(c) if c.is_ascii_alphabetic() => (&t[..t.len() - 1], c.to_ascii_lowercase()),
        _ => (t, 's'),
    };
    let n: u64 = digits.parse().map_err(|_| bad())?;
    let seconds = match unit {
        's' => n,
        'm' => n.checked_mul(60).ok_or_else(bad)?,
        'h' => n.checked_mul(3600).ok_or_else(bad)?,
        'd' => n.checked_mul(86_400).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if (MIN_SECONDS..=MAX_SECONDS).contains(&seconds) {
        Ok(seconds)
    } else {
        Err(bad())
    }
}

/// The hostd command and arguments of `atlas crew invite`.
pub fn create_call(a: &InviteArgs) -> (&'static str, Value) {
    let mut v = json!({"expires_in_s": a.expires});
    put_reach(&mut v, &a.role, &a.projects);
    if let Some(n) = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        v["name"] = json!(n);
    }
    if let Some(n) = a.note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        v["note"] = json!(n);
    }
    ("invite_create", v)
}

/// The hostd command and arguments of `atlas crew invites`.
pub fn list_call(a: &InvitesArgs) -> (&'static str, Value) {
    match (&a.revoke, &a.renew) {
        (Some(id), _) => ("invite_revoke", json!({"id": id})),
        (None, Some(id)) => ("invite_renew", json!({"id": id})),
        (None, None) => ("invite_list", json!({})),
    }
}

/// A span as the shortest exact `1d`, `24h` or `30m`.
fn span(seconds: u64) -> String {
    if seconds.is_multiple_of(86_400) {
        format!("{} d", seconds / 86_400)
    } else if seconds.is_multiple_of(3600) {
        format!("{} h", seconds / 3600)
    } else {
        format!("{} min", seconds.div_ceil(60))
    }
}

fn words(v: &Value) -> String {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ability_word)
        .collect::<Vec<_>>()
        .join(", ")
}

/// What `invite_create` and `invite_renew` answered, as lines: the link, the code, the server and what the role allows.
pub fn created_lines(reply: &Value) -> Vec<String> {
    let inv = &reply["invite"];
    let role = role_word(inv["role"].as_str().unwrap_or_default());
    let projects = projects_word(inv);
    let ttl = inv["expires_at"]
        .as_u64()
        .unwrap_or(0)
        .saturating_sub(inv["created_at"].as_u64().unwrap_or(0));
    let id = inv["id"].as_str().unwrap_or_default();
    let head = match inv["name"].as_str() {
        Some(name) => t!(
            "cmd_crew_invite_made_named",
            id = id,
            name = name,
            role = role.as_str(),
            expires = span(ttl)
        ),
        None => t!(
            "cmd_crew_invite_made",
            id = id,
            role = role.as_str(),
            expires = span(ttl)
        ),
    };
    let mut out = vec![format!(
        "  {} {head}",
        atlas_look::Out::stdout().mark(atlas_look::Mark::Done)
    )];
    if let Some(p) = projects {
        out.push(format!(
            "  {}",
            t!("cmd_crew_invite_projects", projects = p)
        ));
    }
    if let Some(code) = reply["short_code"].as_str() {
        out.push(format!("  {}", t!("cmd_crew_short_code", code = code)));
    }
    out.push(format!(
        "  {}: {}",
        t!("cmd_crew_invite_link"),
        reply["link"].as_str().unwrap_or_default()
    ));
    out.push(format!(
        "  {}: {}",
        t!("cmd_crew_invite_code"),
        reply["code"].as_str().unwrap_or_default()
    ));
    out.push(format!(
        "  {}: {}",
        t!("cmd_crew_invite_server_id"),
        reply["node"].as_str().unwrap_or_default()
    ));
    out.push(format!(
        "  {}: {}",
        t!("cmd_crew_members_can"),
        words(&reply["can"])
    ));
    let cannot = words(&reply["cannot"]);
    if !cannot.is_empty() {
        out.push(format!("  {}: {cannot}", t!("cmd_crew_members_cannot")));
    }
    out.extend(super::members::shared_user_line(reply));
    out.push(t!("cmd_crew_invite_single_use"));
    out
}

/// The pending invites as lines, newest first (the order hostd sends).
pub fn list_lines(reply: &Value) -> Vec<String> {
    let all: Vec<&Value> = reply["invites"].as_array().into_iter().flatten().collect();
    if all.is_empty() {
        return vec![t!("cmd_crew_invite_list_none")];
    }
    all.iter()
        .map(|i| {
            let state = match i["state"].as_str() {
                Some("locked") => t!("cmd_crew_invite_list_state_locked"),
                _ => t!("cmd_crew_invite_list_state_pending"),
            };
            let left = i["expires_at"]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(i["created_at"].as_u64().unwrap_or(0));
            format!(
                "{}  {}  {}  {}  {}",
                i["id"].as_str().unwrap_or_default(),
                projects_word(i)
                    .unwrap_or_else(|| role_word(i["role"].as_str().unwrap_or_default())),
                i["name"].as_str().unwrap_or("-"),
                t!("cmd_crew_invite_list_lasts", span = span(left)),
                state
            )
        })
        .collect()
}

async fn ask(ssh: SshPort, target: &str, cmd: &str, args: &Value) -> Result<Value> {
    let o = ssh.remote(target).exec(&script(cmd, args)).await?;
    if o.code != 0 {
        let why = if o.stderr.trim().is_empty() {
            o.stdout.trim()
        } else {
            o.stderr.trim()
        };
        bail!(
            "{}",
            t!("cmd_crew_members_failed", target = target, reason = why)
        );
    }
    serde_json::from_str(o.stdout.trim())
        .with_context(|| t!("cmd_crew_members_bad_reply", reply = o.stdout.trim()))
}

impl AtlasCommand for InviteArgs {
    async fn run(self) -> Result<()> {
        let (cmd, args) = create_call(&self);
        let reply = ask(self.ssh, &self.ssh_target, cmd, &args).await?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
        } else {
            for l in created_lines(&reply) {
                println!("{l}");
            }
        }
        Ok(())
    }
}

impl AtlasCommand for InvitesArgs {
    async fn run(self) -> Result<()> {
        let (cmd, args) = list_call(&self);
        let reply = ask(self.ssh, &self.ssh_target, cmd, &args).await?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        let lines = match cmd {
            "invite_revoke" => vec![format!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!(
                    "cmd_crew_invite_list_revoked",
                    id = reply["revoked"].as_str().unwrap_or_default()
                )
            )],
            "invite_renew" => created_lines(&reply),
            _ => list_lines(&reply),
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
    fn an_expiry_is_a_number_and_a_unit_within_what_hostd_allows() {
        assert_eq!(parse_expiry("24h"), Ok(86_400));
        assert_eq!(parse_expiry("30m"), Ok(1800));
        assert_eq!(parse_expiry("7d"), Ok(604_800));
        assert_eq!(parse_expiry(" 2D "), Ok(172_800));
        assert_eq!(parse_expiry("3600"), Ok(3600));
        for bad in [
            "8d",
            "59s",
            "0h",
            "h",
            "",
            "1w",
            "-1h",
            "1.5h",
            "99999999999999999999d",
        ] {
            assert!(parse_expiry(bad).is_err(), "{bad:?} is not an expiry");
        }
    }

    #[test]
    fn create_sends_the_role_the_time_and_only_the_name_and_note_that_were_given() {
        let a = InviteArgs {
            ssh_target: "box".into(),
            ssh: SshPort { port: 22 },
            role: "operator".into(),
            projects: vec![],
            name: Some(" Luan ".into()),
            note: Some("  ".into()),
            expires: 86_400,
            json: true,
        };
        let (cmd, v) = create_call(&a);
        assert_eq!(cmd, "invite_create");
        assert_eq!(
            v,
            json!({"role": "operator", "expires_in_s": 86400, "name": "Luan"})
        );
    }

    #[test]
    fn invites_lists_revokes_or_renews_by_flag() {
        let mk = |revoke: Option<&str>, renew: Option<&str>| InvitesArgs {
            ssh_target: "box".into(),
            ssh: SshPort { port: 22 },
            revoke: revoke.map(str::to_string),
            renew: renew.map(str::to_string),
            json: false,
        };
        assert_eq!(list_call(&mk(None, None)), ("invite_list", json!({})));
        assert_eq!(
            list_call(&mk(Some("i-1"), None)),
            ("invite_revoke", json!({"id": "i-1"}))
        );
        assert_eq!(
            list_call(&mk(None, Some("i-1"))),
            ("invite_renew", json!({"id": "i-1"}))
        );
    }

    #[test]
    fn the_result_prints_the_link_the_code_the_server_and_what_the_role_allows_from_hostds_table() {
        let reply = json!({
            "invite": {"id": "i-1a2b3c4d", "role": "operator", "name": "Luan", "created_at": 100, "expires_at": 86_500},
            "link": "https://atlas.codeatlas.com.br/join#invite=X",
            "code": "ABCD-EFGH-JKMN-PQRS", "node": "ab12",
            "can": ["see", "task"], "cannot": ["secrets"],
        });
        let lines = created_lines(&reply).join("\n");
        for needle in [
            "i-1a2b3c4d",
            "Luan",
            "1 d",
            "https://atlas.codeatlas.com.br/join#invite=X",
            "ABCD-EFGH-JKMN-PQRS",
            "ab12",
            ability_word("task").as_str(),
            ability_word("secrets").as_str(),
        ] {
            assert!(lines.contains(needle), "{needle} in {lines}");
        }
        let none = list_lines(&json!({"invites": []}));
        assert_eq!(none, vec![t!("cmd_crew_invite_list_none")]);
        let one = list_lines(
            &json!({"invites": [{"id": "i-1", "role": "viewer", "created_at": 0, "expires_at": 3600, "state": "locked"}]}),
        );
        assert!(
            one[0].contains("i-1")
                && one[0].contains("1 h")
                && one[0].contains(&t!("cmd_crew_invite_list_state_locked")),
            "{one:?}"
        );
    }
}
