//! The packages of a JavaScript monorepo (#879): `package.json` `workspaces` (a list, or `{ packages: [...] }`) and
//! `pnpm-workspace.yaml` `packages:`. Each package with a dev script is one service of the generated `atlas.yaml`, run
//! from its own folder, so `atlas init` on a monorepo gets every app instead of the root's `turbo dev`.

use std::path::Path;

/// One package that runs: where, under which name, and why it was picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Relative to the root, with `/`: `apps/web`.
    pub dir: String,
    /// The package's name without its scope (`@shop/web` → `web`), else the folder's name.
    pub name: String,
    /// The script that runs it: `dev`, else `start`.
    pub script: String,
    /// The script's text (`vite --port 5173`), for the port it names and the framework it runs.
    pub command: String,
    pub framework: Option<String>,
}

/// The workspace globs the root declares, `!negations` included; empty for a repo that is not a JS workspace.
pub fn patterns(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(text) = std::fs::read_to_string(root.join("package.json"))
        && let Ok(pkg) = serde_json::from_str::<serde_json::Value>(&text)
    {
        let list = match &pkg["workspaces"] {
            serde_json::Value::Array(a) => Some(a),
            serde_json::Value::Object(o) => o.get("packages").and_then(|p| p.as_array()),
            _ => None,
        };
        out.extend(
            list.into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string)),
        );
    }
    if let Ok(text) = std::fs::read_to_string(root.join("pnpm-workspace.yaml")) {
        out.extend(pnpm_packages(&text));
    }
    out
}

/// The `packages:` list of a `pnpm-workspace.yaml`: block items (`- "apps/*"`) under the top-level key. Anything
/// fancier (a flow list, anchors) yields nothing rather than a guess.
fn pnpm_packages(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with([' ', '\t', '-']) {
            inside = trimmed == "packages:";
            continue;
        }
        if inside && let Some(item) = trimmed.strip_prefix('-') {
            let item = item.split(" #").next().unwrap_or_default().trim();
            let item = item.trim_matches(|c| c == '"' || c == '\'');
            if !item.is_empty() {
                out.push(item.to_string());
            }
        }
    }
    out
}

/// Every package folder the patterns match (at most 4 levels down, never inside `node_modules` or a hidden folder),
/// sorted by folder, that has a `dev` or `start` script.
pub fn packages(root: &Path) -> Vec<Package> {
    let pats = patterns(root);
    if pats.is_empty() {
        return Vec::new();
    }
    let (mut include, mut exclude) = (
        globset::GlobSetBuilder::new(),
        globset::GlobSetBuilder::new(),
    );
    for p in &pats {
        let (set, p) = match p.strip_prefix('!') {
            Some(neg) => (&mut exclude, neg),
            None => (&mut include, p.as_str()),
        };
        let p = p.trim_start_matches("./").trim_end_matches('/');
        if let Ok(g) = globset::GlobBuilder::new(p).literal_separator(true).build() {
            set.add(g);
        }
    }
    let (Ok(include), Ok(exclude)) = (include.build(), exclude.build()) else {
        return Vec::new();
    };
    let mut out: Vec<Package> = ignore::WalkBuilder::new(root)
        .max_depth(Some(4))
        .hidden(true)
        .git_ignore(true)
        .filter_entry(|e| e.file_name() != "node_modules")
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_dir()))
        .filter_map(|e| {
            let rel = e
                .path()
                .strip_prefix(root)
                .ok()?
                .to_str()?
                .replace('\\', "/");
            if rel.is_empty() || !include.is_match(&rel) || exclude.is_match(&rel) {
                return None;
            }
            package(e.path(), rel)
        })
        .collect();
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    out
}

fn package(dir: &Path, rel: String) -> Option<Package> {
    let pkg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("package.json")).ok()?).ok()?;
    let scripts = pkg["scripts"].as_object()?;
    let (script, command) = ["dev", "start"]
        .into_iter()
        .find_map(|s| Some((s.to_string(), scripts.get(s)?.as_str()?.to_string())))?;
    let folder = rel.rsplit('/').next().unwrap_or(&rel).to_string();
    let name = pkg["name"]
        .as_str()
        .map(|n| n.rsplit('/').next().unwrap_or(n).to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or(folder);
    Some(Package {
        dir: rel,
        name,
        script,
        command,
        framework: super::project::js_framework(&pkg).map(str::to_string),
    })
}
