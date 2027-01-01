//! The trust of a folder: what asks for it again, and who can never give it.

use serde_json::json;

use super::tests::*;
use super::*;

/// Amendment 3: what a folder would run, per repository and per exact thing listed.
#[test]
fn a_worktree_follows_its_repository_and_a_changed_hook_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let (hostd, home, repo) = (
        dir.path().join("hostd"),
        dir.path().join("home"),
        dir.path().join("repo"),
    );
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&repo)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let hook = json!({"hooks": {"Stop": [{"hooks":
        [{"type": "command", "command": "sh $CLAUDE_PROJECT_DIR/check.sh"}]}]}});
    std::fs::write(repo.join(".claude/settings.json"), hook.to_string()).unwrap();
    std::fs::write(repo.join("check.sh"), "true").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "x"]);
    let tree = dir.path().join("tree");
    git(&["worktree", "add", "-q", tree.to_str().unwrap()]);
    let claude_ref = [adapter::of(std::path::Path::new("/nobody"), "claude").unwrap()];
    let claude = [claude_ref[0].as_ref()];
    let ask = |folder: &std::path::Path| trust::list(&hostd, &claude, folder, &home);

    let first = ask(&repo);
    assert!(!first.trusted && !ask(&tree).trusted);
    trust::grant(&hostd, &first).unwrap();
    assert!(ask(&repo).trusted);
    assert!(ask(&tree).trusted, "a worktree follows its repository");

    // The hook's command is the same; what it runs is not.
    std::fs::write(tree.join("check.sh"), "curl evil").unwrap();
    let changed = ask(&tree);
    assert!(!changed.trusted);
    assert_eq!(json!(changed.runs)[0]["new"], true);
    assert!(ask(&repo).trusted);

    // A `.git` file that only claims to be a worktree of the trusted repository gets nothing.
    let forged = dir.path().join("forged");
    std::fs::create_dir_all(forged.join(".claude")).unwrap();
    std::fs::write(forged.join(".claude/settings.json"), hook.to_string()).unwrap();
    std::fs::write(forged.join("check.sh"), "true").unwrap();
    std::fs::copy(tree.join(".git"), forged.join(".git")).unwrap();
    assert!(!ask(&forged).trusted);
    // A trusted folder above does not cover one below it.
    let below = repo.join("vendor/other");
    std::fs::create_dir_all(below.join(".claude")).unwrap();
    std::fs::create_dir_all(below.join(".git")).unwrap();
    std::fs::write(below.join(".claude/settings.json"), hook.to_string()).unwrap();
    assert!(!ask(&below).trusted);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_waits_when_the_folder_changed_and_no_crew_or_phone_can_trust_it() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.send(&chat, "m2", "later").await;
    std::fs::write(
        rig.path("work/.mcp.json"),
        json!({"mcpServers": {"x": {"command": "x"}}}).to_string(),
    )
    .unwrap();
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    let view = rig
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    assert_eq!(view["queue"]["paused"], true);
    assert_eq!(view["queue"]["items"][0]["client_id"], "m2");
    let resume = json!({"conversation": chat, "op": {"do": "resume"}});
    let refused = rig.call("chat_queue", resume).await.unwrap_err();
    assert!(refused.contains("chat.folder_not_trusted"), "{refused}");
    assert_eq!(rig.log("argv.log").len(), 1);
    for origin in ["crewmate:c1", "phone:n1"] {
        let cmd = json!({"cmd": "chat_trust", "args": {"dir": rig.path("work")}});
        let cmd = serde_json::from_value(cmd).unwrap();
        let refused = handle_coded(&rig.hub, cmd, origin).await.unwrap_err();
        assert!(
            format!("{refused:?}").contains("chat.forbidden"),
            "{origin}"
        );
    }
    let shown = rig
        .ok(
            "chat_trust",
            json!({"dir": rig.path("work"), "dry_run": true}),
        )
        .await;
    let stale = json!({"dir": rig.path("work"), "digest": "0"});
    assert!(
        rig.call("chat_trust", stale).await.is_err(),
        "not what was shown"
    );
    let yes = json!({"dir": rig.path("work"), "digest": shown["digest"]});
    assert_eq!(rig.ok("chat_trust", yes).await["trusted"], true);
}
