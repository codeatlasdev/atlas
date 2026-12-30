//! `atlas crew members <ssh-target> …`: the people of a crew server and their roles (#1254). It asks the running hostd through its
//! client (`atlas hostd --crew-call`), as the crew user, the same commands the desktop sends (`member_list`, `member_add`,
//! `member_set`, `member_remove`, `member_assign`); the crew user is the owner, so nothing here is refused by a role.
//! `--json` prints hostd's reply untouched; the words around it come from the catalog, and what each role can do comes
//! from the reply's own `roles` table, never from a copy in this file.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::SshPort;
use super::resources::script;
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct MembersArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print hostd's reply as JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub action: Option<Action>,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// List the members, their roles and their devices (the default)
    List,
    /// Show what each role can and cannot do
    Roles,
    /// Add a member: they reach the crew once a paired device is assigned to them
    Add(AddArgs),
    /// Change a member's name, role or linked GitHub account
    Set(SetArgs),
    /// Give a member a role in a project, change it, or take them out of it. For someone who is here for some projects
    /// only: taking the last one away removes them
    Project(ProjectArgs),
    /// Remove a member: their devices are cut off at once and their past actions stay in the audit
    Remove {
        /// The member's id (see `list`)
        id: String,
    },
    /// Link a Telegram chat to a member: prints the code their chat sends to the bot (`/start <code>`)
    LinkTelegram {
        /// The member's id (see `list`), or `owner`
        id: String,
    },
    /// Who has a crewmate's chat open right now and who is typing in it
    Presence,
    /// Give a paired device to a member (`owner` gives it back to the owner)
    Assign {
        /// The member's id, or `owner`
        id: String,
        /// The device's node id (see `atlas crew pair` and the phone's devices)
        node_id: String,
    },
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// The member's name
    pub name: String,
    /// What they may do: `operator` starts and cancels tasks and answers cards, `viewer` only reads
    #[arg(long, value_parser = ["operator", "viewer"])]
    pub role: String,
    /// Let them see this project only (a group's name or id), with --role in it. Repeat it for more; without it they see
    /// the whole server
    #[arg(long = "project", value_name = "PROJECT")]
    pub projects: Vec<String>,
    /// Their GitHub login: pull requests of tasks they steered credit them. Needs --github-id
    /// (`gh api users/<login> --jq .id` prints it)
    #[arg(long, value_name = "LOGIN", requires = "github_id")]
    pub github: Option<String>,
    /// The numeric id of that GitHub account
    #[arg(long, value_name = "ID", requires = "github")]
    pub github_id: Option<u64>,
}

#[derive(Debug, Args)]
pub struct SetArgs {
    /// The member's id (see `list`)
    pub id: String,
    /// A new name
    #[arg(long)]
    pub name: Option<String>,
    /// A new role: `operator` or `viewer` (the owner's cannot change)
    #[arg(long, value_parser = ["operator", "viewer"])]
    pub role: Option<String>,
    /// Link a GitHub account by its login. Needs --github-id
    #[arg(
        long,
        value_name = "LOGIN",
        requires = "github_id",
        conflicts_with = "no_github"
    )]
    pub github: Option<String>,
    /// The numeric id of that GitHub account
    #[arg(long, value_name = "ID", requires = "github")]
    pub github_id: Option<u64>,
    /// Unlink their GitHub account: no trailer credits them any more
    #[arg(long)]
    pub no_github: bool,
}

#[derive(Debug, Args)]
pub struct ProjectArgs {
    /// The member's id (see `list`)
    pub id: String,
    /// The project: a group's name or id
    pub project: String,
    /// Their role in it
    #[arg(long, value_parser = ["operator", "viewer"], required_unless_present = "remove")]
    pub role: Option<String>,
    /// Take them out of it
    #[arg(long, conflicts_with = "role")]
    pub remove: bool,
    /// Say what would change, and change nothing
    #[arg(long)]
    pub dry_run: bool,
}

/// `role` on the whole server, or in each of `projects`: hostd takes one of the two, and one from before projects refuses the
/// second instead of giving the whole server.
pub(super) fn put_reach(v: &mut Value, role: &str, projects: &[String]) {
    if projects.is_empty() {
        v["role"] = json!(role);
    } else {
        v["projects"] = projects
            .iter()
            .map(|p| json!({"group": p, "role": role}))
            .collect();
    }
}

/// `AC (Operator), Site (Viewer)`: the projects of a member or an invite, `None` for the whole server.
pub(super) fn projects_word(v: &Value) -> Option<String> {
    let all: Vec<String> = v["projects"]
        .as_array()?
        .iter()
        .map(|p| {
            format!(
                "{} ({})",
                p["name"].as_str().or(p["group"].as_str()).unwrap_or("-"),
                role_word(p["role"].as_str().unwrap_or_default())
            )
        })
        .collect();
    (!all.is_empty()).then(|| all.join(", "))
}

fn github_of(login: &Option<String>, id: Option<u64>) -> Option<Value> {
    login
        .as_ref()
        .zip(id)
        .map(|(login, id)| json!({"login": login, "id": id}))
}

/// The hostd command and its arguments for `action`; `list` and `roles` both read `member_list`.
pub fn call(action: &Action) -> Result<(&'static str, Value)> {
    Ok(match action {
        Action::List | Action::Roles => ("member_list", json!({})),
        Action::Presence => ("crew_presence", json!({})),
        Action::Add(a) => {
            let mut v = json!({"name": a.name});
            put_reach(&mut v, &a.role, &a.projects);
            if let Some(g) = github_of(&a.github, a.github_id) {
                v["github"] = g;
            }
            ("member_add", v)
        }
        Action::Set(a) => {
            let mut v = json!({"id": a.id});
            if let Some(n) = &a.name {
                v["name"] = json!(n);
            }
            if let Some(r) = &a.role {
                v["role"] = json!(r);
            }
            if let Some(g) = github_of(&a.github, a.github_id) {
                v["github"] = g;
            } else if a.no_github {
                v["github"] = Value::Null;
            }
            if v.as_object().map_or(0, |o| o.len()) == 1 {
                bail!("{}", t!("cmd_crew_members_nothing_to_set"));
            }
            ("member_set", v)
        }
        Action::Project(a) => (
            "member_project_set",
            json!({"id": a.id, "group": a.project, "role": a.role, "dry_run": a.dry_run}),
        ),
        Action::Remove { id } => ("member_remove", json!({"id": id})),
        Action::LinkTelegram { id } => ("crew_telegram_link", json!({"member": id})),
        Action::Assign { id, node_id } => ("member_assign", json!({"id": id, "node_id": node_id})),
    })
}

/// The word for a role.
pub(super) fn role_word(role: &str) -> String {
    match role {
        "owner" => t!("cmd_crew_members_role_owner"),
        "operator" => t!("cmd_crew_members_role_operator"),
        "viewer" => t!("cmd_crew_members_role_viewer"),
        other => other.to_string(),
    }
}

/// The words of an ability: what a role "can" and "cannot" is worded here from hostd's own table.
pub(super) fn ability_word(ability: &str) -> String {
    match ability {
        "see" => t!("cmd_crew_members_ability_see"),
        "task" => t!("cmd_crew_members_ability_task"),
        "answer" => t!("cmd_crew_members_ability_answer"),
        "mode" => t!("cmd_crew_members_ability_mode"),
        "rails" => t!("cmd_crew_members_ability_rails"),
        "policy" => t!("cmd_crew_members_ability_policy"),
        "budgets" => t!("cmd_crew_members_ability_budgets"),
        "secrets" => t!("cmd_crew_members_ability_secrets"),
        "bypass" => t!("cmd_crew_members_ability_bypass"),
        "settings" => t!("cmd_crew_members_ability_settings"),
        "crew" => t!("cmd_crew_members_ability_crew"),
        "members" => t!("cmd_crew_members_ability_members"),
        "computer" => t!("cmd_crew_members_ability_computer"),
        other => other.to_string(),
    }
}

/// The reply of `crew_presence` as lines: one per chat somebody has open, the crewmate and who is there, on which device.
pub fn presence_lines(reply: &Value) -> Vec<String> {
    let rooms: Vec<&Value> = reply["rooms"].as_array().into_iter().flatten().collect();
    if rooms.is_empty() {
        return vec![t!("cmd_crew_members_presence_none")];
    }
    rooms
        .iter()
        .map(|r| {
            let people = r["people"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    let device = match p["device"].as_str().unwrap_or_default() {
                        "phone" => t!("cmd_crew_members_presence_phone"),
                        "desktop" => t!("cmd_crew_members_presence_desktop"),
                        other => other.to_string(),
                    };
                    let typing = if p["typing"] == json!(true) {
                        format!(", {}", t!("cmd_crew_members_presence_typing"))
                    } else {
                        String::new()
                    };
                    format!(
                        "{} ({device}{typing})",
                        p["name"].as_str().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{}  {people}",
                r["crewmate_id"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

/// One member as a line: id, name, role, GitHub account and how many devices.
fn member_line(m: &Value) -> String {
    let github = m["github"]["login"]
        .as_str()
        .map_or_else(|| t!("cmd_crew_members_no_github"), |l| format!("@{l}"));
    let devices = m["devices"].as_array().map_or(0, Vec::len);
    let silent = m["channels"]["telegram"] == json!(0) && m["channels"]["push"] == json!(0);
    format!(
        "{}  {}  {}  {}  {}{}",
        m["id"].as_str().unwrap_or_default(),
        m["name"].as_str().unwrap_or_default(),
        projects_word(m).unwrap_or_else(|| role_word(m["role"].as_str().unwrap_or_default())),
        github,
        t!("cmd_crew_members_devices", count = devices),
        if silent {
            format!("  ({})", t!("cmd_crew_members_no_channel"))
        } else {
            String::new()
        }
    )
}

/// The reply of `member_list` as lines.
pub fn list_lines(reply: &Value) -> Vec<String> {
    let members: Vec<&Value> = reply["members"].as_array().into_iter().flatten().collect();
    let mut out: Vec<String> = members.iter().map(|m| member_line(m)).collect();
    if reply["active"] != json!(true) {
        out.push(t!("cmd_crew_members_only_owner"));
    }
    out
}

/// The warning under a reply that let an operator into a project on a server whose crewmates all run as one user.
pub(super) fn shared_user_line(reply: &Value) -> Option<String> {
    (reply["shared_user"] == json!(true)).then(|| {
        format!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Needs),
            t!("cmd_crew_members_shared_user")
        )
    })
}

/// What `member_project_set` did, or with `--dry-run` would do.
pub fn project_line(a: &ProjectArgs, reply: &Value) -> String {
    let dry = reply["dry_run"] == json!(true);
    if reply["removes_member"] == json!(true) {
        return if dry {
            t!("cmd_crew_members_project_last", id = a.id.as_str())
        } else {
            t!(
                "cmd_crew_members_removed",
                id = a.id.as_str(),
                count = reply["devices"].as_array().map_or(0, Vec::len)
            )
        };
    }
    if dry {
        let word = |v: &Value| {
            v.as_str()
                .map_or_else(|| t!("cmd_crew_members_project_out"), role_word)
        };
        return t!(
            "cmd_crew_members_project_would",
            project = a.project.as_str(),
            from = word(&reply["from"]),
            to = word(&reply["to"])
        );
    }
    t!(
        "cmd_crew_members_saved",
        name = reply["member"]["name"].as_str().unwrap_or_default(),
        id = a.id.as_str()
    )
}

/// What each role can and cannot do, from the `roles` table of `member_list`.
pub fn role_lines(reply: &Value) -> Vec<String> {
    let words = |v: &Value| {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(ability_word)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = vec![];
    for r in reply["roles"].as_array().into_iter().flatten() {
        out.push(role_word(r["role"].as_str().unwrap_or_default()));
        out.push(format!(
            "  {}: {}",
            t!("cmd_crew_members_can"),
            words(&r["can"])
        ));
        let cannot = words(&r["cannot"]);
        if !cannot.is_empty() {
            out.push(format!("  {}: {cannot}", t!("cmd_crew_members_cannot")));
        }
    }
    out
}

impl AtlasCommand for MembersArgs {
    async fn run(self) -> Result<()> {
        let action = self.action.as_ref().unwrap_or(&Action::List);
        let (cmd, args) = call(action)?;
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&script(cmd, &args))
            .await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!(
                "{}",
                t!(
                    "cmd_crew_members_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let reply: Value = serde_json::from_str(o.stdout.trim())
            .with_context(|| t!("cmd_crew_members_bad_reply", reply = o.stdout.trim()))?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        let mut lines = match action {
            Action::List => list_lines(&reply),
            Action::Roles => role_lines(&reply),
            Action::Presence => presence_lines(&reply),
            Action::Add(_) | Action::Set(_) => vec![format!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!(
                    "cmd_crew_members_saved",
                    name = reply["member"]["name"].as_str().unwrap_or_default(),
                    id = reply["member"]["id"].as_str().unwrap_or_default()
                )
            )],
            Action::Project(a) => vec![format!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                project_line(a, &reply)
            )],
            Action::LinkTelegram { id } => vec![t!(
                "cmd_crew_members_link_code",
                code = reply["code"].as_str().unwrap_or_default(),
                name = id.as_str()
            )],
            Action::Remove { id } => vec![format!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!(
                    "cmd_crew_members_removed",
                    id = id.as_str(),
                    count = reply["devices"].as_array().map_or(0, Vec::len)
                )
            )],
            Action::Assign { id, node_id } => vec![format!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!(
                    "cmd_crew_members_assigned",
                    node = node_id.as_str(),
                    name = reply["member"]["name"].as_str().unwrap_or(id.as_str())
                )
            )],
        };
        lines.extend(shared_user_line(&reply));
        for l in lines {
            println!("{l}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(name: &str, role: &str, github: Option<(&str, u64)>) -> Action {
        Action::Add(AddArgs {
            name: name.into(),
            role: role.into(),
            projects: vec![],
            github: github.map(|(l, _)| l.to_string()),
            github_id: github.map(|(_, i)| i),
        })
    }

    fn project(id: &str, role: Option<&str>) -> ProjectArgs {
        ProjectArgs {
            id: id.into(),
            project: "AC".into(),
            role: role.map(str::to_string),
            remove: role.is_none(),
            dry_run: false,
        }
    }

    // A server from before projects does not know the key and would add the person to all of it: with no `role` beside it, it
    // refuses the request.
    #[test]
    fn a_member_of_some_projects_is_sent_without_a_role_on_the_server() {
        let Action::Add(mut a) = add("Ana", "viewer", None) else {
            unreachable!()
        };
        a.projects = vec!["AC".into(), "Site".into()];
        let (cmd, v) = call(&Action::Add(a)).unwrap();
        assert_eq!(cmd, "member_add");
        assert_eq!(
            v,
            json!({"name": "Ana", "projects": [{"group": "AC", "role": "viewer"}, {"group": "Site", "role": "viewer"}]})
        );
    }

    #[test]
    fn the_list_names_the_projects_of_a_member_and_a_dry_run_says_what_the_last_one_takes_away() {
        let m = json!({"id": "m-1", "name": "Ana", "role": "operator", "devices": [], "projects": [
            {"group": "g1", "name": "AC", "role": "operator"}, {"group": "g2", "role": "viewer"}]});
        let line = &list_lines(&json!({"active": true, "members": [m]}))[0];
        let words = format!(
            "AC ({}), g2 ({})",
            role_word("operator"),
            role_word("viewer")
        );
        assert!(line.contains(&words), "{line}");

        let out = project("m-1", None);
        assert_eq!(
            call(&Action::Project(project("m-1", None))).unwrap().1["role"],
            Value::Null
        );
        assert_eq!(
            project_line(
                &out,
                &json!({"dry_run": true, "from": "operator", "to": null, "removes_member": true})
            ),
            t!("cmd_crew_members_project_last", id = "m-1")
        );
        assert_eq!(
            project_line(
                &out,
                &json!({"removed": "m-1", "devices": ["n"], "removes_member": true})
            ),
            t!("cmd_crew_members_removed", id = "m-1", count = 1usize)
        );
        let would = project_line(
            &out,
            &json!({"dry_run": true, "from": "operator", "to": null, "removes_member": false}),
        );
        assert!(would.contains(&role_word("operator")), "{would}");
    }

    // The owner is told that this server cannot keep the files of its projects apart, and only when hostd says so.
    #[test]
    fn letting_an_operator_into_a_project_warns_when_the_crewmates_share_a_user() {
        assert_eq!(shared_user_line(&json!({"member": {}})), None);
        let said = shared_user_line(&json!({"member": {}, "shared_user": true})).unwrap();
        assert!(said.contains("atlas crew install"), "{said}");
    }

    // `atlas crew members` and `atlas crew invites` run their command through `atlas hostd --crew-call`, which refuses what is
    // not in its list: a command added here and not there fails on the server only, so every one is checked against it.
    #[test]
    fn every_command_the_people_commands_send_is_one_hostd_runs() {
        let actions = [
            Action::List,
            Action::Roles,
            Action::Presence,
            add("Ana", "operator", None),
            Action::Remove { id: "m".into() },
            Action::Project(project("m", Some("viewer"))),
            Action::LinkTelegram { id: "m".into() },
            Action::Assign {
                id: "m".into(),
                node_id: "n".into(),
            },
            Action::Set(SetArgs {
                id: "m".into(),
                name: Some("A".into()),
                role: None,
                github: None,
                github_id: None,
                no_github: false,
            }),
        ];
        for a in &actions {
            let (cmd, _) = call(a).unwrap();
            assert!(crate::commands::hostd::CREW_CALLS.contains(&cmd), "{cmd}");
        }
    }

    #[test]
    fn presence_says_who_is_in_which_chat_on_what_and_who_types() {
        let reply = json!({"rooms": [{"crewmate_id": "c-1", "people": [
            {"id": "m-1", "name": "Luan", "device": "phone", "typing": true},
            {"id": "o", "name": "Matheus", "device": "desktop", "typing": false},
        ]}]});
        let lines = presence_lines(&reply);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("c-1  Luan ("), "{lines:?}");
        assert!(
            lines[0].contains(&t!("cmd_crew_members_presence_typing")),
            "{lines:?}"
        );
        assert!(lines[0].contains("Matheus ("), "{lines:?}");
        assert_eq!(
            presence_lines(&json!({"rooms": []})),
            vec![t!("cmd_crew_members_presence_none")]
        );
    }

    #[test]
    fn a_member_with_a_github_account_is_added_with_login_and_id_together() {
        let (cmd, v) = call(&add("Ana", "operator", Some(("octocat", 583231)))).unwrap();
        assert_eq!(cmd, "member_add");
        assert_eq!(
            v,
            json!({"name": "Ana", "role": "operator", "github": {"login": "octocat", "id": 583231}})
        );
        let (_, v) = call(&add("Bo", "viewer", None)).unwrap();
        assert!(v.get("github").is_none(), "{v}");
    }

    #[test]
    fn unlinking_sends_null_and_a_change_with_nothing_in_it_is_refused_before_ssh() {
        let set = |a: SetArgs| call(&Action::Set(a));
        let unlink = set(SetArgs {
            id: "m-1".into(),
            name: None,
            role: None,
            github: None,
            github_id: None,
            no_github: true,
        })
        .unwrap();
        assert_eq!(unlink.1, json!({"id": "m-1", "github": null}));
        let nothing = set(SetArgs {
            id: "m-1".into(),
            name: None,
            role: None,
            github: None,
            github_id: None,
            no_github: false,
        });
        assert!(nothing.is_err());
    }

    #[test]
    fn the_roles_are_worded_from_the_servers_own_table() {
        let reply = json!({"roles": [
            {"role": "viewer", "can": ["see"], "cannot": ["task", "secrets"]},
            {"role": "owner", "can": ["see", "members"], "cannot": []},
        ]});
        let lines = role_lines(&reply);
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert!(lines[1].contains(&ability_word("see")), "{lines:?}");
        assert!(lines[2].contains(&ability_word("secrets")), "{lines:?}");
        // The owner cannot nothing: no empty "cannot" line.
        assert!(
            !lines[3..]
                .iter()
                .any(|l| l.contains(&t!("cmd_crew_members_cannot"))),
            "{lines:?}"
        );
    }

    #[test]
    fn a_telegram_link_is_asked_for_one_member_and_the_list_says_who_cannot_be_reached() {
        let (cmd, v) = call(&Action::LinkTelegram { id: "m-1".into() }).unwrap();
        assert_eq!((cmd, v), ("crew_telegram_link", json!({"member": "m-1"})));
        let member = |telegram: u32, push: u32| {
            json!({"id": "m-1", "name": "Ana", "role": "operator", "devices": [],
                   "channels": {"telegram": telegram, "push": push}})
        };
        let says = |m: Value| {
            list_lines(&json!({"active": true, "members": [m]}))[0]
                .contains(&t!("cmd_crew_members_no_channel"))
        };
        assert!(says(member(0, 0)));
        assert!(!says(member(1, 0)));
        assert!(!says(member(0, 2)));
    }
}
