//! `atlas help --json`: the whole CLI in one document.

use std::ffi::OsString;

use clap::{Arg, ArgAction, Command};
use serde_json::{Value, json};

use super::*;

fn extra_exits(path: &str) -> Vec<(u8, &'static str)> {
    EXITS
        .iter()
        .filter(|(p, _)| match p.strip_suffix('*') {
            Some(under) => path.starts_with(under),
            None => path == *p,
        })
        .flat_map(|(_, codes)| codes.iter().copied())
        .collect()
}

fn codes(list: &[(u8, &str)]) -> Vec<Value> {
    list.iter()
        .map(|(code, meaning)| json!({"code": code, "meaning": meaning}))
        .collect()
}

fn argument(a: &Arg) -> Value {
    let text = |v: &OsString| v.to_string_lossy().into_owned();
    let takes_value = a.get_action().takes_values();
    let mut out = json!({
        "name": a.get_id().as_str(),
        "help": a.get_help().map(ToString::to_string),
        "positional": a.is_positional(),
        "required": a.is_required_set(),
        "takes_value": takes_value,
    });
    let mut put = |k: &str, v: Value| out[k] = v;
    if let Some(l) = a.get_long() {
        put("long", format!("--{l}").into());
    }
    if let Some(s) = a.get_short() {
        put("short", format!("-{s}").into());
    }
    if matches!(a.get_action(), ArgAction::Append | ArgAction::Count) {
        put("repeatable", true.into());
    }
    if takes_value {
        if let Some(n) = a.get_value_names().and_then(|n| n.first()) {
            put("value_name", n.as_str().into());
        }
        let defaults: Vec<String> = a
            .get_default_values()
            .iter()
            .map(|v| text(&v.into()))
            .collect();
        if !defaults.is_empty() {
            put("default", defaults.into());
        }
        let values: Vec<String> = a
            .get_possible_values()
            .iter()
            .filter(|v| !v.is_hide_set())
            .map(|v| v.get_name().to_string())
            .collect();
        if !values.is_empty() {
            put("values", values.into());
        }
    }
    out
}

fn node(cmd: &Command, path: &str) -> Value {
    let args: Vec<Value> = cmd
        .get_arguments()
        .filter(|a| !a.is_hide_set())
        .filter(|a| !matches!(a.get_action(), ArgAction::Help | ArgAction::Version))
        .map(argument)
        .collect();
    let has = |long: &str| cmd.get_arguments().any(|a| a.get_long() == Some(long));
    let mut out = json!({
        "name": cmd.get_name(),
        "path": path,
        "about": cmd.get_about().map(ToString::to_string),
        "args": args,
    });
    let aliases: Vec<&str> = cmd.get_visible_aliases().collect();
    if !aliases.is_empty() {
        out["aliases"] = aliases.into();
    }
    if let Some((_, sub)) = ALONE.iter().find(|(p, _)| p.join(" ") == path)
        && *sub != "--help"
    {
        out["alone"] = (*sub).into();
    }
    if runs(cmd) {
        out["changes"] = WRITES.contains(&path).into();
        out["json"] = has("json").into();
        out["dry_run"] = has("dry-run").into();
        let extra = extra_exits(path);
        if !extra.is_empty() {
            out["exit_codes"] = codes(&extra).into();
        }
        if PASSES_EXIT_CODE.contains(&path) {
            out["passes_exit_code"] = true.into();
        }
    }
    let subcommands: Vec<Value> = visible(cmd)
        .map(|s| node(s, &format!("{path} {}", s.get_name())))
        .collect();
    if !subcommands.is_empty() {
        out["subcommands"] = subcommands.into();
    }
    out
}

/// `atlas --help --json`: the whole CLI for an agent, in English whatever the display language.
pub fn json_tree(mut root: Command) -> Value {
    // Global arguments and value names exist on the subcommands only once the tree is built.
    root.build();
    let groups: Vec<Value> = GROUPS
        .iter()
        .map(|(id, commands)| json!({"id": id, "commands": commands}))
        .collect();
    let commands: Vec<Value> = GROUPS
        .iter()
        .flat_map(|(_, commands)| commands.iter())
        .filter_map(|c| Some(node(root.find_subcommand(c)?, c)))
        .collect();
    json!({
        "name": "atlas",
        "version": env!("CARGO_PKG_VERSION"),
        "exit_codes": codes(&EXIT_CODES),
        "groups": groups,
        "commands": commands,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// The names and flags `scripts/skill-cli.test.ts` checks the atlas skill against.
    #[test]
    fn the_skill_check_reads_the_tree_of_this_cli() {
        fn names(nodes: &Value) -> Vec<Value> {
            let slim = |n: &Value| {
                let flags: Vec<&Value> = n["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.get("long"))
                    .collect();
                json!({"name": n["name"], "flags": flags, "subcommands": names(&n["subcommands"])})
            };
            nodes.as_array().into_iter().flatten().map(slim).collect()
        }
        // Help shows these two only on Linux; the file is the same on every system.
        let cli = crate::Cli::command().mut_subcommand("app", |app| {
            app.mut_arg("appimage", |a| a.hide(false))
                .mut_arg("yes", |a| a.hide(false))
        });
        let want = serde_json::to_string(&names(&json_tree(cli)["commands"])).unwrap() + "\n";
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/cli-tree.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &want).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            want,
            "re-run with UPDATE_FIXTURES=1"
        );
    }

    /// What an agent reads to learn the CLI: a flag, its values and what the command does to the world.
    #[test]
    fn the_json_tree_says_what_a_command_takes_and_does() {
        let v = json_tree(crate::Cli::command());
        let find = |path: &str| {
            let mut nodes = v["commands"].as_array().unwrap().clone();
            let mut found = Value::Null;
            for word in path.split(' ') {
                found = nodes
                    .iter()
                    .find(|n| n["name"] == word)
                    .unwrap_or_else(|| panic!("{path}"))
                    .clone();
                nodes = found["subcommands"].as_array().cloned().unwrap_or_default();
            }
            found
        };
        let new = find("work new");
        assert_eq!(
            (&new["changes"], &new["json"], &new["dry_run"]),
            (&json!(true), &json!(true), &json!(true))
        );
        let args = new["args"].as_array().unwrap();
        let agent = args.iter().find(|a| a["long"] == "--agent").unwrap();
        assert_eq!(agent["default"], json!(["blank"]));
        assert_eq!(find("work status")["changes"], false);
        assert_eq!(find("chat send")["exit_codes"][0]["code"], 3);
        assert!(
            v["commands"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["name"] != "version"),
            "hidden commands stay out"
        );
    }
}
