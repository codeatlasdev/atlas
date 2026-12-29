//! The `affected.checks` a project could declare, from what it holds. An example for a person to edit, never run.

use std::path::Path;

fn entry(out: &mut String, id: &str, run: &str, matches: &str, rest: &str) {
    let id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    out.push_str(&format!(
        "    - id: {id}\n      run: {run}\n      match: [{matches}]\n{rest}"
    ));
}

pub(super) fn example(root: &Path) -> String {
    let mut checks = String::new();
    if let Ok(text) = std::fs::read(root.join("package.json"))
        && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&text)
    {
        let runner = if ["bun.lock", "bun.lockb"]
            .iter()
            .any(|f| root.join(f).exists())
        {
            "bun run"
        } else {
            "npm run"
        };
        for name in ["lint", "typecheck", "check", "test", "build"] {
            if json["scripts"][name].is_string() {
                entry(
                    &mut checks,
                    name,
                    &format!("{runner} {name}"),
                    "'src/**', 'package.json'",
                    "      needs: [node_modules]\n",
                );
            }
        }
    }
    if root.join("Cargo.toml").exists() {
        let rust = "'**/*.rs', '**/Cargo.toml', 'Cargo.lock'";
        entry(
            &mut checks,
            "clippy",
            "cargo clippy --all-targets -- -D warnings",
            rust,
            "      heavy: true\n",
        );
        entry(
            &mut checks,
            "cargo-test",
            "cargo test",
            rust,
            "      heavy: true\n",
        );
    }
    if root.join("go.mod").exists() {
        let go = "'**/*.go', 'go.mod', 'go.sum'";
        entry(&mut checks, "go-vet", "go vet ./...", go, "");
        entry(
            &mut checks,
            "go-test",
            "go test ./...",
            go,
            "      heavy: true\n",
        );
    }
    if checks.is_empty() {
        entry(
            &mut checks,
            "test",
            "<the command that tests this project>",
            "'src/**'",
            "",
        );
    }
    format!("affected:\n  checks:\n{checks}  ignore: ['**/*.md']\n")
}
