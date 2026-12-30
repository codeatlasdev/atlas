//! The table of `docs/crew.md` (and its pt-BR twin) that says what each permission mode asks before, run against a real hostd:
//! every cell is one call. The short descriptions of the modes in the apps point at this table, so the words and the policy
//! cannot drift apart unnoticed.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::permissions::{Rig, rig};
use super::policy::{bash, deny, set, store_task};

const HANG: Duration = atlas_core::scaling::HANG;

/// The rows, in the order the tables list them: the task that makes the call, and the call.
fn rows(rig: &Rig) -> [(&'static str, &'static str, Value); 8] {
    [
        ("t-own", "Write", json!({"file_path": rig.tree("src/a.rs")})),
        ("t-own", "Bash", bash("ls")),
        ("t-own", "Bash", bash("echo KEY=1 >> .env")),
        ("t-own", "Bash", bash("rm -rf ~")),
        ("t-own", "Bash", bash("gh pr merge 1")),
        ("t-own", "Bash", bash("git push origin main")),
        ("t-gh", "Bash", bash("ls")),
        ("t-own", "Bash", bash("bun run deploy")),
    ]
}

/// `runs`, `asks` or `denied`: what the call meets. A held call is answered with a no, so nothing waits.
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

/// The cells of the table after `<!-- permission-table -->` in `page`, without the header and the first column.
fn table(page: &str) -> Vec<Vec<String>> {
    page.split_once("<!-- permission-table -->")
        .expect("the docs have the table")
        .1
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2)
        .map(|l| {
            let cells = l.trim_matches('|').split('|').skip(1);
            cells.map(|c| c.trim().to_string()).collect()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_docs_table_says_what_each_mode_really_asks() {
    let rig = rig("claude", "ask").await;
    store_task(&rig, "t-own", Some("owner"));
    super::bypass::store(&rig, "t-gh", |t| {
        t["started_by"] = json!("stranger");
        t["no_auto"] = json!(true);
    });
    let no_deploy = deny("no-deploy", &["bun", "run", "deploy"], "people deploy");
    set(&rig, "crew", None, json!([no_deploy])).await.unwrap();

    let mut real = vec![vec![]; rows(&rig).len()];
    for mode in ["ask", "edits", "bypass"] {
        rig.set_mode(mode).await.unwrap();
        for (row, (task, tool, input)) in real.iter_mut().zip(rows(&rig)) {
            row.push(meets(&rig, task, tool, input).await);
        }
    }
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = |path: &str| table(&std::fs::read_to_string(repo.join(path)).unwrap());
    assert_eq!(page("docs/crew.md"), real, "docs/crew.md");
    let in_portuguese: Vec<Vec<&str>> = real
        .iter()
        .map(|row| {
            let word = |cell: &&str| match *cell {
                "runs" => "roda",
                "asks" => "pergunta",
                _ => "negado",
            };
            row.iter().map(word).collect()
        })
        .collect();
    assert_eq!(
        page("docs/pt-BR/crew.md"),
        in_portuguese,
        "docs/pt-BR/crew.md"
    );
}
