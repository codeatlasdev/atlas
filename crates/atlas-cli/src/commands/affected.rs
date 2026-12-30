//! `atlas work affected`: what the change affects, as the MCP tool `atlas_affected` answers it.

use anyhow::Result;
use atlas_i18n::t;
use clap::Args;
use serde_json::{Value, json};

use super::AtlasCommand;

#[derive(Debug, Args)]
pub struct AffectedArgs {
    /// Commit or branch the change is measured from (default: origin/main, main or master)
    #[arg(long)]
    pub base: Option<String>,
    /// Print one JSON document
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for AffectedArgs {
    async fn run(self) -> Result<()> {
        let root = atlas_core::project_root::resolve(&std::env::current_dir()?);
        match atlas_work::check::affected(&root, None, self.base.as_deref()) {
            Ok(v) if self.json => println!("{}", serde_json::to_string_pretty(&v)?),
            Ok(v) => print(&v),
            Err(e) => {
                if self.json {
                    let refusal =
                        json!({"ok": false, "code": "affected.failed", "message": e, "next": null});
                    println!("{}", serde_json::to_string_pretty(&refusal)?);
                } else {
                    eprintln!("{}", t!("cmd_check_affected_failed", error = e));
                }
                std::process::exit(1);
            }
        }
        Ok(())
    }
}

fn print(v: &Value) {
    let list = |key: &str| {
        v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    };
    println!(
        "{}",
        t!("cmd_check_affected_files", count = list("files").count())
    );
    for (key, title) in [
        ("tasks", t!("cmd_check_affected_tasks")),
        ("tests", t!("cmd_check_affected_tests")),
        ("routes", t!("cmd_check_affected_routes")),
        ("builds", t!("cmd_check_affected_builds")),
    ] {
        if list(key).next().is_some() {
            println!("{title}");
            list(key).for_each(|x| println!("  {x}"));
        }
    }
}
