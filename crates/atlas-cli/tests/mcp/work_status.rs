//! `atlas_work_status` and `atlas work status --json` are one document, over a real repository.

use super::*;

#[test]
fn the_mcp_tool_and_the_command_print_the_same_document() {
    let dir = tempfile::TempDir::new().unwrap();
    let home = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("atlas.yaml"),
        "name: fixture\nservices: {}\n",
    )
    .unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir.path())
            .env("HOME", home.path())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "atlas.yaml"]);
    git(&["commit", "-qm", "first"]);

    let home_var = home.path().to_str().unwrap();
    let envs = [
        ("HOME", home_var),
        ("GH_CONFIG_DIR", home_var),
        ("GH_TOKEN", ""),
        ("GITHUB_TOKEN", ""),
    ];
    let mut client =
        McpClient::spawn_with_env(&["mcp", "--dir", dir.path().to_str().unwrap()], None, &envs);
    client.handshake();
    let (error, text) = client.call("atlas_work_status", json!({}));
    assert!(!error, "{text}");
    let printed = Command::new(BIN)
        .args(["work", "status", "--json"])
        .current_dir(dir.path())
        .envs(envs)
        .output()
        .unwrap();
    assert!(printed.status.success());
    // The disk and the queue move between two readings.
    let stable = |bytes: &[u8]| {
        let mut doc: Value = serde_json::from_slice(bytes).unwrap();
        assert!(doc["machine"].take().is_object());
        doc
    };
    let doc = stable(text.as_bytes());
    assert_eq!(doc, stable(&printed.stdout));
    assert_eq!(doc["rows"][0]["branch"], "main");
    assert_eq!(doc["rows"][0]["why_code"], "primary");
}
