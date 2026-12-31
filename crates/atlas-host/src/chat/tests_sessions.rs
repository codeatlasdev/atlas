//! `chat_sessions` over session files in the formats the engines write, in the home of the rig.

use super::*;

fn line(v: Value) -> String {
    format!("{v}\n")
}

/// A session file of `agent` as it writes one, at `path` under the home; `said`: the messages of the person.
pub(in crate::chat) fn engine_file(
    rig: &Rig,
    agent: &str,
    path: &str,
    id: &str,
    cwd: &std::path::Path,
    said: &[&str],
) {
    let mut text = match agent {
        "omp" => {
            line(json!({"type": "title", "v": 1, "title": format!("\u{e000} About {id}")}))
                + &line(json!({"type": "session", "version": 3, "id": id, "cwd": cwd}))
        }
        "codex" => line(json!({"type": "session_meta", "payload": {"id": id, "cwd": cwd}})),
        _ => line(json!({"type": "queue-operation", "sessionId": id})),
    };
    for words in said {
        text += &line(match agent {
            "omp" => {
                json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": words}]}})
            }
            "codex" => {
                json!({"type": "response_item", "payload": {"type": "message", "role": "user",
                "content": [{"type": "input_text", "text": words}]}})
            }
            _ => {
                json!({"type": "user", "sessionId": id, "cwd": cwd, "message": {"role": "user", "content": words}})
            }
        });
    }
    let file = rig.path("home").join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// `path` was last written `ago` seconds ago.
fn aged(rig: &Rig, path: &str, ago: u64) {
    let file = std::fs::File::options()
        .append(true)
        .open(rig.path("home").join(path))
        .unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(ago))
        .unwrap();
}

async fn titles(rig: &Rig, args: Value) -> Vec<String> {
    let v = rig.ok("chat_sessions", args).await;
    let all = v["sessions"].as_array().unwrap();
    all.iter()
        .map(|s| s["title"].as_str().unwrap_or("-").to_string())
        .collect()
}

const OMP: &str = ".omp/agent/sessions/-work/2026_aa.jsonl";
const CLAUDE: &str = ".claude/projects/-work/bb.jsonl";
const CODEX: &str = ".codex/sessions/2026/12/30/rollout-cc.jsonl";

fn three(rig: &Rig) {
    let work = rig.path("work");
    engine_file(rig, "omp", OMP, "aa", &work, &["fix the cart"]);
    engine_file(rig, "claude", CLAUDE, "bb", &work, &["write the docs"]);
    let said = [
        "# AGENTS.md instructions for /work",
        "<environment_context>x</environment_context>",
        "count the orders",
    ];
    engine_file(rig, "codex", CODEX, "cc", &work, &said);
    for (path, ago) in [(OMP, 300), (CLAUDE, 200), (CODEX, 100)] {
        aged(rig, path, ago);
    }
}

// One list, whatever the engine: the newest first, each by its own title or by what the person first said, never by what a
// program wrote before them.
#[tokio::test]
async fn the_sessions_of_every_engine_are_one_list() {
    let rig = Rig::new();
    three(&rig);
    assert_eq!(
        titles(&rig, json!({})).await,
        ["count the orders", "write the docs", "About aa"]
    );
    // Named afterwards: claude writes it into the same file, codex into one beside its folder.
    let claude = rig.path("home").join(CLAUDE);
    let more = std::fs::read_to_string(&claude).unwrap()
        + &line(json!({"type": "ai-title", "aiTitle": "Docs of the cart", "sessionId": "bb"}));
    std::fs::write(&claude, more).unwrap();
    aged(&rig, CLAUDE, 200);
    std::fs::write(
        rig.path("home").join(".codex/session_index.jsonl"),
        line(json!({"id": "cc", "thread_name": "Old"}))
            + &line(json!({"id": "cc", "thread_name": "Orders of today"})),
    )
    .unwrap();
    assert_eq!(
        titles(&rig, json!({})).await,
        ["Orders of today", "Docs of the cart", "About aa"]
    );
    // Found by any of its words, by its engine and by its folder.
    assert_eq!(
        titles(&rig, json!({"query": "orders codex"})).await,
        ["Orders of today"]
    );
    assert_eq!(
        titles(&rig, json!({"query": "fix CART"})).await,
        ["About aa"]
    );
    let v = rig.ok("chat_sessions", json!({"limit": 2})).await;
    assert_eq!(
        (v["sessions"].as_array().unwrap().len(), &v["more"]),
        (2, &json!(true))
    );
}

// An engine's folder is mostly not that: on a computer of a person who works with omp, 3051 of 3397 files were helpers'.
#[tokio::test]
async fn only_what_a_person_said_something_in_is_a_session() {
    let rig = Rig::new();
    three(&rig);
    let work = rig.path("work");
    let beside = |name: &str| format!(".omp/agent/sessions/-work/{name}.jsonl");
    for (path, id, said) in [
        ("2026_aa/Scout", "h1", "look for the cart"),
        ("2026_aa/Scout/Deeper", "h2", "look further"),
        ("__advisor", "h3", "advise"),
        (
            "2026_dd",
            "dd",
            "[Atlas permissions] Your permission mode is ask.",
        ),
    ] {
        engine_file(&rig, "omp", &beside(path), id, &work, &[said]);
    }
    engine_file(&rig, "omp", &beside("2026_ee"), "ee", &work, &[]);
    engine_file(
        &rig,
        "claude",
        ".claude/projects/-work/ff.jsonl",
        "ff",
        &work,
        &["<local-command-caveat>x</local-command-caveat>"],
    );
    std::fs::write(
        rig.path("home").join(".claude/projects/-work/gg.jsonl"),
        "{",
    )
    .unwrap();
    assert_eq!(
        titles(&rig, json!({})).await,
        ["count the orders", "write the docs", "About aa"]
    );
}

#[tokio::test]
async fn a_folder_has_its_own_sessions_and_those_of_what_is_in_it() {
    let rig = Rig::new();
    three(&rig);
    let app = rig.path("work").join("apps/web");
    std::fs::create_dir_all(&app).unwrap();
    let path = ".omp/agent/sessions/-app/2026_in.jsonl";
    engine_file(&rig, "omp", path, "in", &app, &["in the app"]);
    let gone = rig.path("work-two");
    let path = ".omp/agent/sessions/-two/2026_two.jsonl";
    engine_file(&rig, "omp", path, "two", &gone, &["elsewhere"]);
    assert_eq!(
        titles(&rig, json!({"cwds": [rig.path("work")]}))
            .await
            .len(),
        4
    );
    let v = rig.ok("chat_sessions", json!({"cwds": [gone]})).await;
    assert_eq!(v["sessions"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["sessions"][0]["folder_gone"], true);
    // Written a moment ago, and nothing of Atlas has it.
    assert_eq!(v["sessions"][0]["outside"], true);
}

// A session goes on in a chat, and is then that chat and not two rows; one that began in a subfolder goes on there, where
// its engine finds it.
#[tokio::test]
async fn a_session_opened_in_a_chat_is_that_chat() {
    let rig = Rig::new();
    three(&rig);
    let app = rig.path("work").join("apps/web");
    std::fs::create_dir_all(&app).unwrap();
    engine_file(&rig, "claude", CLAUDE, "bb", &app, &["write the docs"]);
    aged(&rig, CLAUDE, 200);
    let chat = rig
        .ok(
            "chat_open",
            json!({"agent": "claude", "cwd": rig.path("work"), "session_id": "bb"}),
        )
        .await;
    assert_eq!(chat["cwd"], json!(app));
    let v = rig.ok("chat_sessions", json!({})).await;
    let all = v["sessions"].as_array().unwrap();
    assert_eq!(all.len(), 3, "{v}");
    let row = all.iter().find(|s| s["session_id"] == "bb").unwrap();
    assert_eq!(row["conversation"], chat["conversation"]);
    assert_eq!(row["title"], "write the docs");
    // A new chat nothing was said in is no session yet.
    rig.ok(
        "chat_open",
        json!({"agent": "omp", "cwd": rig.path("work")}),
    )
    .await;
    assert_eq!(titles(&rig, json!({})).await.len(), 3);
}

// Its folder was a worktree that is gone: the engine would not find the session from anywhere else, so the chat goes on
// where the person says, with what was said.
#[tokio::test]
async fn a_session_of_a_folder_that_is_gone_goes_on_in_another() {
    let rig = Rig::new();
    let said = ["the cart total is wrong"];
    let path = ".claude/projects/-gone/hh.jsonl";
    engine_file(&rig, "claude", path, "hh", &rig.path("gone"), &said);
    let chat = rig
        .ok(
            "chat_open",
            json!({"agent": "claude", "cwd": rig.path("work"), "session_id": "hh"}),
        )
        .await;
    assert_eq!(chat["cwd"], json!(rig.path("work")));
    let id = chat["conversation"].as_str().unwrap();
    let thread = rig.ok("chat_since", json!({"conversation": id})).await;
    assert!(thread.to_string().contains(said[0]), "{thread}");
    rig.script("claude", APPROVAL);
    rig.send(id, "m1", "go on").await;
    rig.ask(id).await;
    let argv = json!(rig.log("argv.log")).to_string();
    assert!(!argv.contains("hh"), "{argv}");
    let sent = json!(rig.log("in.log")).to_string();
    assert!(sent.contains(said[0]) && sent.contains("go on"), "{sent}");
    assert_eq!(notices(&rig.thread(id).await, "session_moved").len(), 1);
}
