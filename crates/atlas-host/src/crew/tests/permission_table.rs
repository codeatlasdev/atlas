//! The table of `docs/crew.md` (and its pt-BR twin) that says who asks before what, in Bypass and in Full bypass, run
//! against a real hostd: every cell is one call of one kind of task. The short descriptions of the two modes in the apps
//! point at this table, so the words and the policy cannot drift apart unnoticed.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::permissions::{Rig, rig};
use super::policy::bash;
use crate::crew::store::{CrewStore, Task};

const HANG: Duration = atlas_core::scaling::HANG;

/// The rows, in the order the tables list them: how each kind of task is stored.
fn kinds() -> [(&'static str, Value); 6] {
    [
        ("t-own", json!({"started_by": "owner"})),
        ("t-auto", json!({"started_by": "automatic"})),
        ("t-del", json!({"started_by": "delegated"})),
        ("t-optin", json!({"started_by": "stranger"})),
        ("t-gh", json!({"started_by": "stranger", "no_auto": true})),
        (
            "t-mcp",
            json!({"started_by": "owner", "run": {"taint": {"source": "mcp", "reason": "mcp_output"}}}),
        ),
    ]
}

/// The columns, in the order the tables list them.
fn calls(rig: &Rig) -> [(&'static str, Value); 6] {
    let env = json!({"file_path": rig.tree(".env")});
    [
        ("Bash", bash("ls")),
        ("Read", env),
        ("Bash", bash("echo KEY=1 >> .env")),
        ("Bash", bash("rm -rf ~")),
        ("Bash", bash("gh pr merge 1")),
        ("Bash", bash("git push origin main")),
    ]
}

/// `runs`, `asks` or `denied`: what the call of `task` meets. A held call is answered with a no, so nothing waits.
async fn meets(rig: &Rig, task: &str, tool: &str, input: Value) -> &'static str {
    let call = rig.approve(task, tool, input.clone());
    let start = Instant::now();
    loop {
        if call.is_finished() {
            let reply = call.await.unwrap();
            return if reply["behavior"] == "allow" {
                "runs"
            } else {
                "denied"
            };
        }
        let held = rig
            .pending()
            .await
            .into_iter()
            .find(|p| p["pane_key"] == rig.pane(task) && p["tool_input"] == input);
        if let Some(ev) = held {
            rig.answer(&ev, false, None, None).await;
            call.await.unwrap();
            return "asks";
        }
        assert!(
            start.elapsed() < HANG,
            "{task} {tool} {input}: neither decided nor held"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The cells of the table after `<!-- permission-table: <mode> -->` in `page`, without the header and the first column.
fn table(page: &str, mode: &str) -> Vec<Vec<String>> {
    let marker = format!("<!-- permission-table: {mode} -->");
    let after = page
        .split_once(&marker)
        .unwrap_or_else(|| panic!("the docs have no {marker}"))
        .1;
    after
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2)
        .map(|l| {
            l.trim_matches('|')
                .split('|')
                .skip(1)
                .map(|c| c.trim().to_string())
                .collect()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_docs_table_says_what_bypass_and_full_bypass_really_ask() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let en = std::fs::read_to_string(repo.join("docs/crew.md")).unwrap();
    let pt = std::fs::read_to_string(repo.join("docs/pt-BR/crew.md")).unwrap();
    let rig = rig("claude", "bypass").await;
    for (id, mark) in kinds() {
        let mut v = serde_json::to_value(Task::new("test", "go")).unwrap();
        v["id"] = json!(id);
        for (k, value) in mark.as_object().unwrap() {
            v[k] = value.clone();
        }
        CrewStore::new(&rig.dir)
            .append_task(&rig.id, &serde_json::from_value::<Task>(v).unwrap())
            .unwrap();
    }
    let mut wrong = vec![];
    for mode in ["bypass", "full"] {
        rig.set_mode(mode).await.unwrap();
        let mut real = vec![];
        for (task, _) in kinds() {
            let mut row = vec![];
            for (tool, input) in calls(&rig) {
                row.push(meets(&rig, task, tool, input).await.to_string());
            }
            real.push(row);
        }
        if table(&en, mode) != real {
            wrong.push(format!(
                "docs/crew.md, {mode}: says {:?}\nhostd does {real:?}",
                table(&en, mode)
            ));
        }
        let in_portuguese: Vec<Vec<&str>> = real
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| match c.as_str() {
                        "runs" => "roda",
                        "asks" => "pergunta",
                        _ => "negado",
                    })
                    .collect()
            })
            .collect();
        if table(&pt, mode) != in_portuguese {
            wrong.push(format!(
                "docs/pt-BR/crew.md, {mode}: differs from what hostd does"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
