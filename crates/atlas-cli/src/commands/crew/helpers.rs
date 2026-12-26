//! The two root helpers of a crew server against hostd (#693): `atlas-crew-spawn` and `atlas-crew-provision`.
//!
//! They are `atlas crew-spawn`, socket-activated, and a running one keeps the code it started with: an update of the
//! binary restarts hostd, and a helper that was not restarted with it is older than the hostd that asks it for things
//! (the egress rules, a capture's runner). `atlas crew install` restarts both; `atlas crew status` says when one is older
//! and the command that fixes it. Each helper answers a `Version` request with its own version; one that predates the
//! request answers nothing useful, which is itself the answer: it is older than any hostd that asks.
//!
//! Pure functions, like the rest of this folder: what the server said goes in, lines and JSON come out.

use atlas_i18n::t;
use serde_json::{Value, json};

use super::binary::{Freshness, freshness};
use super::layout::{INSTALL_DIR, WHICH_USER};
use super::units::{self, Found, UnitState};

/// `(key in the report, systemd unit)` of each helper. The containers helper is in the report only on a server installed
/// with `--containers` (its entry is `null` elsewhere and is not listed).
pub const HELPERS: [(&str, &str); 3] = [
    ("spawn", "atlas-crew-spawn"),
    ("provision", "atlas-crew-provision"),
    ("containers", "atlas-crew-containers"),
];

/// Shell, on the server: ask both helpers for their version as the crew user (the only user their sockets let in).
/// Prints one JSON object (`atlas crew-spawn --versions`); a server without the helpers, or an `atlas` that does not
/// know the flag, prints nothing.
pub fn script() -> String {
    format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas crew-spawn --versions 2>/dev/null || true"
    )
}

/// What one helper answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub name: &'static str,
    pub unit: &'static str,
    /// Its socket accepted a connection.
    pub reachable: bool,
    /// Its version, when it answered the question.
    pub version: Option<String>,
    /// What it says it can do (`peer_task`: it can tell which task holds a hook connection, #951).
    pub caps: Vec<String>,
    /// Whether its systemd unit files are the ones this atlas writes ([`with_units`]). The binary can be current and the unit
    /// not: `atlas crew update` used to swap only the binary, and a unit older than its binary can lack a capability the new
    /// helper fails closed without.
    pub unit_file: UnitState,
}

/// Where a helper stands against hostd.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Current,
    Behind,
    /// Nothing to compare: not reachable (no isolation on this server, or the socket is stopped), or hostd's version is
    /// not known.
    Unknown,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Behind => "behind",
            State::Unknown => "unknown",
        }
    }
}

/// The helpers in `text` (the output of [`script`]); empty when it is not the report.
pub fn parse(text: &str) -> Vec<Helper> {
    let Ok(v) = serde_json::from_str::<Value>(text.trim()) else {
        return vec![];
    };
    HELPERS
        .iter()
        .filter_map(|(name, unit)| {
            let h = v.get(name).filter(|h| !h.is_null())?;
            Some(Helper {
                name,
                unit,
                reachable: h["reachable"].as_bool().unwrap_or(false),
                version: h["version"].as_str().map(str::to_owned),
                caps: h["caps"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| c.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                unit_file: UnitState::Unknown,
            })
        })
        .collect()
}

/// Say, for each helper, whether its unit files are the ones this atlas writes (`found` is what the server holds,
/// [`units::probe_script`]; `None` when it was not asked).
pub fn with_units(helpers: &mut [Helper], found: Option<&Found>) {
    for h in helpers {
        h.unit_file = units::state(found, h.unit);
    }
}

/// Whether the crewmates run as Linux users of their own: the spawn helper answers. `Some(false)` when it is listed and
/// its socket does not accept (no isolation on this server: every crewmate is the crew user and reads the others'
/// environment), `None` when the server said nothing about helpers.
pub fn separate_users(helpers: &[Helper]) -> Option<bool> {
    helpers
        .iter()
        .find(|h| h.name == "spawn")
        .map(|h| h.reachable)
}

/// A helper against hostd's version. One that answers but reports no version predates the question: behind.
pub fn state(h: &Helper, hostd: Option<&str>) -> State {
    let Some(hostd) = hostd else {
        return State::Unknown;
    };
    if !h.reachable {
        return State::Unknown;
    }
    match h.version.as_deref() {
        None => State::Behind,
        // The helper is `server`, hostd the version it is compared with.
        Some(v) => match freshness(Some(v), hostd) {
            Freshness::Behind => State::Behind,
            Freshness::Current | Freshness::Ahead => State::Current,
            Freshness::Unknown => State::Unknown,
        },
    }
}

/// The command that brings the helpers up to date: `atlas crew install` again (it rewrites their units and restarts them,
/// the agents they started keep running).
pub fn fix_command(target: &str, port: u16) -> String {
    if port == 22 {
        format!("atlas crew install {target}")
    } else {
        format!("atlas crew install {target} --port {port}")
    }
}

/// The command that brings the binary and the units of the helpers level with this atlas: `atlas crew update` (it swaps the
/// binary, rewrites the units that differ and restarts the helpers; the agents they started keep running).
pub fn update_command(target: &str, port: u16) -> String {
    if port == 22 {
        format!("atlas crew update {target}")
    } else {
        format!("atlas crew update {target} --port {port}")
    }
}

/// The lines `status` prints for a person: one per helper that is behind, with the command; one per helper whose unit
/// differs from this atlas's (`update`: the command that rewrites it); one line when every helper is current and no unit
/// is stale; none when nothing can be said.
pub fn lines(helpers: &[Helper], hostd: Option<&str>, fix: &str, update: &str) -> Vec<String> {
    let mut out = vec![];
    for h in helpers {
        if state(h, hostd) != State::Behind {
            continue;
        }
        let hostd = hostd.unwrap_or_default();
        out.push(match &h.version {
            Some(v) => t!(
                "cmd_crew_helper_behind",
                helper = h.unit,
                version = v.as_str(),
                hostd = hostd,
                command = fix
            ),
            None => t!(
                "cmd_crew_helper_old",
                helper = h.unit,
                hostd = hostd,
                command = fix
            ),
        });
    }
    for h in helpers.iter().filter(|h| h.unit_file == UnitState::Stale) {
        out.push(t!(
            "cmd_crew_units_stale",
            helper = h.unit,
            command = update
        ));
    }
    if out.is_empty()
        && let (Some(hostd), true) = (
            hostd,
            !helpers.is_empty() && helpers.iter().all(|h| state(h, hostd) == State::Current),
        )
    {
        out.push(t!("cmd_crew_helpers_current", version = hostd));
    }
    out
}

/// Whether hook calls of the crewmates are bound to their task (#951), in `atlas crew status --json`: `active` when the
/// spawn helper advertises `peer_task`, and the `kernel.yama.ptrace_scope` of the server (`null` where there is none).
/// With scope 0 a task can `ptrace` a sibling of its user and be it, so the binding holds only as far as Yama does.
pub fn binding(helpers: &[Helper], text: &str) -> Value {
    let active = helpers
        .iter()
        .any(|h| h.name == "spawn" && h.caps.iter().any(|c| c == "peer_task"));
    let ptrace_scope = serde_json::from_str::<Value>(text.trim())
        .ok()
        .and_then(|v| v["hook_binding"]["ptrace_scope"].as_u64());
    json!({ "active": active, "ptrace_scope": ptrace_scope })
}

/// Whether the spawn helper confines the tasks that have a worktree of their own to writing it (#1004), in
/// `atlas crew status --json`: `available` when it advertises `write_sandbox` (the kernel has Landlock ABI 2, Linux 5.19, and
/// the helper is the version that applies it): the server **can** confine such tasks, which it does for every task that has a
/// worktree of its own; a task in the crewmate's own tree is never run beside another one. Not available, the tasks of a crewmate that run beside each other can write what the
/// others run (the clone's `.git/config` and hooks, the home's rc files) and the hook binding of #951 is weaker.
pub fn write_sandbox(helpers: &[Helper]) -> Value {
    let spawn = helpers.iter().find(|h| h.name == "spawn");
    let has = |cap: &str| spawn.is_some_and(|h| h.caps.iter().any(|c| c == cap));
    let available = has("write_sandbox");
    // What the helper says keeps it off (a helper older than this one says nothing).
    let missing: Vec<&str> = [("no_landlock", "Landlock"), ("no_cgroup_v2", "cgroup v2")]
        .into_iter()
        .filter(|(cap, _)| has(cap))
        .map(|(_, name)| name)
        .collect();
    if available || missing.is_empty() {
        json!({ "available": available })
    } else {
        json!({ "available": false, "missing": missing })
    }
}

/// The line `status` prints when crewmates have users of their own and the write sandbox is not active: it names what is missing when
/// the helper says (Landlock, cgroup v2).
pub fn write_sandbox_line(sandbox: &Value, separate_users: Option<bool>) -> Option<String> {
    if separate_users != Some(true) || sandbox["available"] == true {
        return None;
    }
    let missing: Vec<&str> = sandbox["missing"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    Some(if missing.is_empty() {
        t!("cmd_crew_sandbox_off")
    } else {
        t!("cmd_crew_sandbox_missing", missing = missing.join(", "))
    })
}

/// The line `status` prints when the binding rests on nothing: `ptrace_scope` 0 (any task can attach to a sibling).
pub fn binding_line(binding: &Value) -> Option<String> {
    (binding["ptrace_scope"].as_u64() == Some(0)).then(|| t!("cmd_crew_hook_binding_ptrace"))
}

/// The crewmates whose engine has no sealed configuration directory on the server, from hostd's `info`
/// (`engine_unsealed`, an object of crewmate id to engine, R16): `"<id> (<engine>)"` each; empty when hostd names none, or
/// is a version that does not say.
pub fn unsealed(hostd: Option<&Value>) -> Vec<String> {
    hostd
        .and_then(|h| h["engine_unsealed"].as_object())
        .map(|m| {
            m.iter()
                .map(|(id, engine)| format!("{id} ({})", engine.as_str().unwrap_or("?")))
                .collect()
        })
        .unwrap_or_default()
}

/// The line `status` prints for a person when `unsealed` is not empty: what is held, why, and the command that
/// gives the helper the code that makes the directory.
pub fn unsealed_line(unsealed: &[String], fix: &str) -> Option<String> {
    (!unsealed.is_empty()).then(|| {
        t!(
            "cmd_crew_engine_unsealed",
            crewmates = unsealed.join(", "),
            command = fix
        )
    })
}

/// The helpers in `atlas crew status --json`: machine output, never translated.
pub fn json(helpers: &[Helper], hostd: Option<&str>) -> Value {
    Value::Array(
        helpers
            .iter()
            .map(|h| {
                json!({
                    "name": h.name,
                    "unit": h.unit,
                    "reachable": h.reachable,
                    "version": h.version,
                    "caps": h.caps,
                    "state": state(h, hostd).name(),
                    "unit_file": h.unit_file.name(),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(name: &'static str, reachable: bool, version: Option<&str>) -> Helper {
        let unit = HELPERS.iter().find(|(n, _)| *n == name).unwrap().1;
        Helper {
            name,
            unit,
            reachable,
            version: version.map(str::to_owned),
            caps: vec![],
            unit_file: UnitState::Unknown,
        }
    }

    // The status of a server whose crewmates share one Linux user says so: the spawn helper is listed and not reachable. A
    // server that answered nothing, or one whose helper accepts, makes no such claim.
    // #1004: the status says whether tasks are confined to their own tree: the helper's `write_sandbox` capability, and a
    // line only where crewmates have users of their own (tasks that share nothing have no sibling to confine).
    #[test]
    fn the_status_says_whether_the_write_sandbox_is_available() {
        let mut spawn = helper("spawn", true, Some("1.5.0"));
        assert_eq!(
            write_sandbox(std::slice::from_ref(&spawn)),
            json!({"available": false})
        );
        spawn.caps = vec!["peer_task".into(), "write_sandbox".into()];
        let on = write_sandbox(std::slice::from_ref(&spawn));
        assert_eq!(on, json!({"available": true}));
        assert_eq!(write_sandbox_line(&on, Some(true)), None);
        let off = write_sandbox(&[]);
        assert!(write_sandbox_line(&off, Some(true)).is_some());
        // A helper that says what is missing: the line names it.
        spawn.caps = vec!["peer_task".into(), "no_cgroup_v2".into()];
        let named = write_sandbox(std::slice::from_ref(&spawn));
        assert_eq!(named, json!({"available": false, "missing": ["cgroup v2"]}));
        let line = write_sandbox_line(&named, Some(true)).unwrap();
        assert!(
            line.contains("cgroup v2") && !line.contains("Landlock,"),
            "{line}"
        );
        spawn.caps = vec!["no_landlock".into(), "no_cgroup_v2".into()];
        let both = write_sandbox(std::slice::from_ref(&spawn));
        assert!(
            write_sandbox_line(&both, Some(true))
                .unwrap()
                .contains("Landlock, cgroup v2")
        );
        assert_eq!(write_sandbox_line(&off, Some(false)), None);
        assert_eq!(write_sandbox_line(&off, None), None);
    }

    #[test]
    fn the_status_tells_a_server_where_crewmates_share_one_user() {
        let down = parse(
            r#"{"spawn":{"reachable":false,"version":null},"provision":{"reachable":false,"version":null}}"#,
        );
        assert_eq!(separate_users(&down), Some(false));
        let up = parse(
            r#"{"spawn":{"reachable":true,"version":"1.5.0"},"provision":{"reachable":true,"version":"1.5.0"}}"#,
        );
        assert_eq!(separate_users(&up), Some(true));
        assert_eq!(separate_users(&parse("")), None);
    }

    // #951: a helper that advertises `peer_task` binds hook calls to their task; the server's Yama setting says how far
    // that holds. Neither is read from anything but the report.
    #[test]
    fn the_report_says_whether_hook_calls_are_bound_and_what_yama_allows() {
        let on = r#"{"spawn":{"reachable":true,"version":"1.5.0","caps":["peer_task"]},"provision":{"reachable":true,"version":"1.5.0"},"hook_binding":{"ptrace_scope":1}}"#;
        let helpers = parse(on);
        assert_eq!(
            binding(&helpers, on),
            json!({"active": true, "ptrace_scope": 1})
        );
        assert_eq!(binding_line(&binding(&helpers, on)), None);
        let off = r#"{"spawn":{"reachable":true,"version":"1.5.0"},"provision":{"reachable":true,"version":"1.5.0"},"hook_binding":{"ptrace_scope":0}}"#;
        let b = binding(&parse(off), off);
        assert_eq!(b, json!({"active": false, "ptrace_scope": 0}));
        assert!(binding_line(&b).is_some_and(|l| l.contains("ptrace")));
        assert_eq!(
            binding(&[], ""),
            json!({"active": false, "ptrace_scope": null})
        );
    }

    // The containers helper is listed (and compared with hostd like the others) only on a server that has it; elsewhere its entry
    // is `null` and nothing is said about it.
    #[test]
    fn the_containers_helper_is_listed_only_where_it_is_installed() {
        let without = r#"{"spawn":{"reachable":true,"version":"1.5.0"},"provision":{"reachable":true,"version":"1.5.0"},"containers":null}"#;
        assert_eq!(
            parse(without).iter().map(|h| h.name).collect::<Vec<_>>(),
            ["spawn", "provision"]
        );
        let with = r#"{"spawn":{"reachable":true,"version":"1.5.0"},"provision":{"reachable":true,"version":"1.5.0"},"containers":{"reachable":true,"version":"1.4.0"}}"#;
        let helpers = parse(with);
        let c = helpers.iter().find(|h| h.name == "containers").unwrap();
        assert_eq!(c.unit, "atlas-crew-containers");
        assert_eq!(state(c, Some("1.5.0")), State::Behind);
    }

    #[test]
    fn the_report_of_crew_spawn_versions_is_read_for_both_helpers() {
        let text = r#"{"spawn":{"reachable":true,"version":"1.5.0-alpha.28"},"provision":{"reachable":true,"version":null}}"#;
        assert_eq!(
            parse(text),
            [
                helper("spawn", true, Some("1.5.0-alpha.28")),
                helper("provision", true, None)
            ]
        );
        // Nothing, or something that is not the report (an `atlas` that predates the flag): no helpers, no claim.
        assert!(parse("").is_empty());
        assert!(parse("error: unexpected argument '--versions'").is_empty());
    }

    // The helper is the older party: behind when its version is below hostd's, when it is a prerelease of it, and when it
    // does not report one at all; level or ahead is current.
    #[test]
    fn a_helper_is_behind_when_it_is_older_than_hostd_or_cannot_say() {
        let hostd = Some("1.5.0-alpha.29");
        assert_eq!(
            state(&helper("spawn", true, Some("1.5.0-alpha.28")), hostd),
            State::Behind
        );
        assert_eq!(
            state(&helper("spawn", true, Some("1.4.9")), hostd),
            State::Behind
        );
        assert_eq!(state(&helper("spawn", true, None), hostd), State::Behind);
        assert_eq!(
            state(&helper("spawn", true, Some("1.5.0-alpha.29")), hostd),
            State::Current
        );
        assert_eq!(
            state(&helper("spawn", true, Some("1.5.0")), hostd),
            State::Current
        );
        // Nothing to say: no hostd version, a helper that is not there, a version that is no version.
        assert_eq!(
            state(&helper("spawn", true, Some("1.0.0")), None),
            State::Unknown
        );
        assert_eq!(state(&helper("spawn", false, None), hostd), State::Unknown);
        assert_eq!(
            state(&helper("spawn", true, Some("nonsense")), hostd),
            State::Unknown
        );
    }

    #[test]
    fn a_helper_that_is_behind_gets_a_line_with_the_command_that_fixes_it() {
        let fix = fix_command("deploy@10.0.0.5", 22);
        assert_eq!(fix, "atlas crew install deploy@10.0.0.5");
        assert_eq!(
            fix_command("deploy@10.0.0.5", 2222),
            "atlas crew install deploy@10.0.0.5 --port 2222"
        );
        let helpers = [
            helper("spawn", true, Some("1.5.0-alpha.28")),
            helper("provision", true, None),
        ];
        let lines = lines(
            &helpers,
            Some("1.5.0-alpha.29"),
            &fix,
            "atlas crew update x",
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].contains("atlas-crew-spawn")
                && lines[0].contains("1.5.0-alpha.28")
                && lines[0].contains("1.5.0-alpha.29")
                && lines[0].contains(&fix),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].contains("atlas-crew-provision") && lines[1].contains(&fix),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn current_helpers_say_so_once_and_unknown_ones_say_nothing() {
        let current = [
            helper("spawn", true, Some("1.5.0")),
            helper("provision", true, Some("1.5.0")),
        ];
        assert_eq!(
            lines(&current, Some("1.5.0"), "x", "y"),
            ["spawn helper and provisioning service 1.5.0 (up to date)"]
        );
        assert!(lines(&[helper("spawn", false, None)], Some("1.5.0"), "x", "y").is_empty());
        assert!(lines(&current, None, "x", "y").is_empty());
        assert!(lines(&[], Some("1.5.0"), "x", "y").is_empty());
    }

    // Incident (1.5.0-alpha.29): every helper binary was current and `status` said "(up to date)" while the spawn helper's unit
    // was the one of the older install. A stale unit is named, with the command that rewrites it, and the "up to date" line
    // is not printed over it; the JSON says it per helper.
    #[test]
    fn a_stale_unit_is_named_and_never_called_up_to_date() {
        let mut helpers = vec![
            helper("spawn", true, Some("1.5.0")),
            helper("provision", true, Some("1.5.0")),
        ];
        helpers[0].unit_file = UnitState::Stale;
        helpers[1].unit_file = UnitState::Current;
        let fix = update_command("me@box", 22);
        assert_eq!(fix, "atlas crew update me@box");
        assert_eq!(
            update_command("me@box", 2222),
            "atlas crew update me@box --port 2222"
        );
        let out = lines(&helpers, Some("1.5.0"), "atlas crew install me@box", &fix);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].contains("atlas-crew-spawn")
                && out[0].contains("`atlas crew update me@box`")
                && !out[0].contains("up to date"),
            "{}",
            out[0]
        );
        assert!(!out.iter().any(|l| l.contains("(up to date)")));
        let j = json(&helpers, Some("1.5.0"));
        assert_eq!(j[0]["unit_file"], "stale");
        assert_eq!(j[1]["unit_file"], "current");
        // Atlas Desktop reads this from `status --json` to offer the update on a server already at its version.
        let report = serde_json::json!({"atlas": {"freshness": "current"}, "helpers": j});
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/crew/crew_status_stale_unit.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(
                &fixture,
                serde_json::to_string_pretty(&report).unwrap() + "\n",
            )
            .unwrap();
        }
        let committed: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&fixture)
                .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it"),
        )
        .unwrap();
        assert_eq!(
            committed, report,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
        // With every unit current the line is back.
        helpers[0].unit_file = UnitState::Current;
        assert_eq!(
            lines(&helpers, Some("1.5.0"), "x", "y"),
            ["spawn helper and provisioning service 1.5.0 (up to date)"]
        );
    }

    #[test]
    fn the_json_names_each_helper_its_version_and_where_it_stands() {
        let v = json(
            &[
                helper("spawn", true, Some("1.4.0")),
                helper("provision", false, None),
            ],
            Some("1.5.0"),
        );
        assert_eq!(
            v[0],
            serde_json::json!({"name": "spawn", "unit": "atlas-crew-spawn", "reachable": true, "version": "1.4.0", "caps": [], "state": "behind", "unit_file": "unknown"})
        );
        assert_eq!(v[1]["state"], "unknown");
    }

    // `atlas crew status` after an update that did not reach the root helper: hostd names the crewmates, the CLI
    // says what is held and what to run, and the JSON carries the ids for a script.
    #[test]
    fn an_engine_without_a_sealed_directory_is_named_with_the_command_and_a_clean_server_says_nothing()
     {
        let hostd = serde_json::json!({"version": "1.5.0", "engine_unsealed": {"cm-a": "codex", "cm-b": "opencode"}});
        let ids = unsealed(Some(&hostd));
        assert_eq!(ids, ["cm-a (codex)", "cm-b (opencode)"]);
        let line = unsealed_line(&ids, "atlas crew install me@box").unwrap();
        assert!(
            line.contains("cm-a (codex), cm-b (opencode)")
                && line.contains("`atlas crew install me@box`"),
            "{line}"
        );
        for clean in [
            Some(serde_json::json!({"version": "1.5.0"})),
            Some(serde_json::json!({"engine_unsealed": {}})),
            None,
        ] {
            let ids = unsealed(clean.as_ref());
            assert!(ids.is_empty());
            assert_eq!(unsealed_line(&ids, "x"), None);
        }
    }
}
