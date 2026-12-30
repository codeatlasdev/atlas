//! `atlas work affected`: what the change affects, as the MCP tool `atlas_affected` answers it.

use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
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
            Ok(v) => print!("{}", render(Out::stdout(), &v)),
            Err(e) => {
                if self.json {
                    let refusal =
                        json!({"ok": false, "code": "affected.failed", "message": e, "next": null});
                    println!("{}", serde_json::to_string_pretty(&refusal)?);
                } else {
                    let said = t!("cmd_check_affected_failed", error = e);
                    eprintln!("{}", Out::stderr().said(Mark::Failed, &said));
                }
                std::process::exit(1);
            }
        }
        Ok(())
    }
}

/// Items of one kind that a person is shown; `--json` has all.
const SHOWN: usize = 5;

/// The count of changed files, then what they reach, by kind.
fn render(out: Out, v: &Value) -> String {
    let list = |key: &str| {
        v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    };
    let count = list("files").count();
    let mut text = out.line(Mark::Here, &t!("cmd_check_affected_files", count = count));
    text.push('\n');
    for (key, title) in [
        ("tasks", t!("cmd_check_affected_tasks")),
        ("tests", t!("cmd_check_affected_tests")),
        ("routes", t!("cmd_check_affected_routes")),
        ("builds", t!("cmd_check_affected_builds")),
    ] {
        let count = list(key).count();
        if count == 0 {
            continue;
        }
        text.push_str(&format!("\n  {}\n", out.strong(&title)));
        // An item may be a command to copy: it is not cut.
        for item in list(key).take(SHOWN) {
            text.push_str(&format!("    {item}\n"));
        }
        if count > SHOWN {
            let more = format!("+{}  atlas work affected --json", count - SHOWN);
            text.push_str(&format!("    {}\n", out.dim(&more)));
        }
    }
    text
}
