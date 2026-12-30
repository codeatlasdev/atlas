//! `atlas-deploy` is the deploy code alone: the parts of Atlas it was split from never come back through a dependency.

use std::process::Command;

#[test]
fn the_binary_carries_no_hostd_crew_tui_proxy_or_skills() {
    let out = Command::new(env!("CARGO"))
        .args([
            "tree",
            "--locked",
            "-p",
            "atlas-deploy",
            "-e",
            "normal",
            "--target",
            "all",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8(out.stdout).unwrap();
    let names: Vec<&str> = tree
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(names.contains(&"atlas-config"), "not a tree: {tree}");
    // The CLI (Crew commands), hostd, the runtime with the TUI and MCP, the proxy, skills, the desktop, and the
    // terminal UI libraries.
    for banned in [
        "atlas-cli",
        "atlas-host",
        "atlas-tui",
        "atlas-proxy",
        "atlas-skills",
        "atlas-desktop",
        "atlas-term",
        "atlas-lsp",
        "ratatui",
        "crossterm",
    ] {
        assert!(!names.contains(&banned), "atlas-deploy depends on {banned}");
    }
}
