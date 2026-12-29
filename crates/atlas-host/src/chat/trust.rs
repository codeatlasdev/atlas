//! Trust of a folder. An engine run without a terminal loads what a folder carries (hooks, MCP servers, extensions)
//! without asking, so hostd starts none in a folder the person has not trusted. What would run is read, never run.
//! A yes is kept per repository (its worktrees follow it, a parent folder never counts) for the exact things that
//! were listed: one that changes or appears asks again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::adapter::Adapter;

/// What an engine loads from a folder, as each adapter declares it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Source {
    /// A claude settings file: hooks, helper commands, environment, allow rules, plugins.
    ClaudeSettings(&'static str),
    /// An `mcpServers` file.
    McpJson(&'static str),
    /// Every file under a folder of extensions.
    Tree(&'static str),
    /// A file of the engine's own settings, listed whole.
    File(&'static str),
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Run {
    /// `hook`, `mcp`, `env`, `allow`, `helper`, `extension` or `config`.
    kind: &'static str,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    /// Relative to the folder.
    file: String,
    /// Not among what was trusted before.
    new: bool,
    #[serde(skip)]
    mark: String,
}

/// The most of one file read to tell whether it changed.
const READ_MAX: u64 = 4 * 1024 * 1024;
/// The most files of one extensions folder listed.
const TREE_MAX: usize = 500;
/// The most files of one folder walked to know whether a cut list changed.
const WALK_MAX: usize = 5000;

fn hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > READ_MAX {
        // Too big to read: its size and time stand for it.
        return Some(format!("{}:{:?}", meta.len(), meta.modified().ok()).into_bytes());
    }
    std::fs::read(path).ok()
}

/// The top of the checkout `folder` is in: where `.git` is, else the folder.
fn top(folder: &Path) -> &Path {
    folder
        .ancestors()
        .find(|a| a.join(".git").exists())
        .unwrap_or(folder)
}

/// The repository a yes is kept for: the main checkout of a worktree, else the checkout itself.
pub(crate) fn root(folder: &Path) -> PathBuf {
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let top = top(&folder);
    main_checkout(top).unwrap_or_else(|| top.to_path_buf())
}

/// The main checkout of the linked worktree at `top`. A `.git` file is a claim anyone can write: it counts only when
/// the repository it names points back at this very folder.
fn main_checkout(top: &Path) -> Option<PathBuf> {
    let dot = top.join(".git");
    let text = std::fs::read_to_string(&dot).ok()?;
    let gitdir = std::fs::canonicalize(top.join(text.strip_prefix("gitdir:")?.trim())).ok()?;
    let back = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
    let worktrees = gitdir.parent()?;
    let common = worktrees.parent()?;
    let ours = std::fs::canonicalize(back.trim()).ok()? == std::fs::canonicalize(&dot).ok()?;
    (ours && worktrees.ends_with("worktrees") && common.ends_with(".git"))
        .then(|| common.parent().map(Path::to_path_buf))
        .flatten()
}

/// The value of an environment variable as the list shows it: hidden when it looks like a secret.
fn shown(name: &str, value: &str) -> String {
    let name = name.to_ascii_uppercase();
    let secret = ["KEY", "TOKEN", "SECRET", "PASSWORD", "AUTH", "CREDENTIAL"]
        .iter()
        .any(|m| name.contains(m))
        || (value.contains("://") && value.contains('@'));
    if secret { "***" } else { value }.into()
}

struct Scan<'a> {
    folder: &'a Path,
    /// The folder of the file being read, relative to the chat's.
    runs: Vec<Run>,
}

impl Scan<'_> {
    fn add(
        &mut self,
        kind: &'static str,
        name: &str,
        command: Option<String>,
        file: &Path,
        extra: &str,
    ) {
        let file = file
            .strip_prefix(self.folder)
            .unwrap_or(file)
            .to_string_lossy()
            .into_owned();
        let said = command.as_deref().unwrap_or_default();
        let mark = hex(json!([kind, name, said, extra, self.scripts(said)])
            .to_string()
            .as_bytes());
        self.runs.push(Run {
            kind,
            name: name.into(),
            command,
            file,
            new: false,
            mark,
        });
    }

    /// The content of the files of the folder that `command` names: a changed script is a changed hook.
    fn scripts(&self, command: &str) -> Vec<String> {
        let folder = self.folder.to_string_lossy();
        command
            .split_whitespace()
            .filter_map(|word| {
                let word = word
                    .trim_matches(|c| c == '"' || c == '\'' || c == ';')
                    .replace("${CLAUDE_PROJECT_DIR}", &folder)
                    .replace("$CLAUDE_PROJECT_DIR", &folder);
                let path = self.folder.join(word.trim_matches('"'));
                path.starts_with(self.folder)
                    .then(|| read(&path))
                    .flatten()
                    .map(|data| hex(&data))
            })
            .collect()
    }

    fn servers(&mut self, servers: &Value, file: &Path) {
        for (name, s) in servers.as_object().into_iter().flatten() {
            let command = s["command"].as_str().map(|c| {
                let args = s["args"].as_array().into_iter().flatten();
                std::iter::once(c)
                    .chain(args.filter_map(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            let command = command.or_else(|| s["url"].as_str().map(Into::into));
            self.add("mcp", name, command, file, &s.to_string());
            for (var, value) in s["env"].as_object().into_iter().flatten() {
                self.env(&format!("{name}: {var}"), var, value, file);
            }
        }
    }

    fn env(&mut self, name: &str, var: &str, value: &Value, file: &Path) {
        let value = value.as_str().unwrap_or_default();
        let said = Some(shown(var, value));
        self.add("env", name, said, file, &hex(value.as_bytes()));
    }

    fn claude_settings(&mut self, settings: &Value, file: &Path) {
        for (event, groups) in settings["hooks"].as_object().into_iter().flatten() {
            for hook in groups
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g["hooks"].as_array().into_iter().flatten())
            {
                let command = ["command", "url", "prompt"]
                    .iter()
                    .find_map(|k| hook[*k].as_str());
                self.add(
                    "hook",
                    event,
                    command.map(Into::into),
                    file,
                    &hook.to_string(),
                );
            }
        }
        for key in [
            "apiKeyHelper",
            "awsAuthRefresh",
            "awsCredentialExport",
            "gcpAuthRefresh",
            "otelHeadersHelper",
        ] {
            if let Some(command) = settings[key].as_str() {
                self.add("helper", key, Some(command.into()), file, "");
            }
        }
        for key in ["statusLine", "fileSuggestion"] {
            if let Some(command) = settings[key]["command"].as_str() {
                self.add("helper", key, Some(command.into()), file, "");
            }
        }
        for (name, value) in settings["env"].as_object().into_iter().flatten() {
            self.env(name, name, value, file);
        }
        for rule in settings["permissions"]["allow"]
            .as_array()
            .into_iter()
            .flatten()
        {
            self.add("allow", rule.as_str().unwrap_or_default(), None, file, "");
        }
        if let Some(mode) = settings["permissions"]["defaultMode"].as_str()
            && mode != "default"
        {
            self.add("allow", &format!("defaultMode: {mode}"), None, file, "");
        }
        for (name, on) in settings["enabledPlugins"].as_object().into_iter().flatten() {
            if on == &Value::Bool(true) {
                self.add("extension", name, None, file, "");
            }
        }
        self.servers(&settings["mcpServers"], file);
    }

    fn tree(&mut self, dir: &Path) {
        let mut files = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        // By what they are, so a link back up is walked once.
        let mut walked = BTreeSet::new();
        while let Some(folder) = folders.pop() {
            let Ok(real) = std::fs::canonicalize(&folder) else {
                continue;
            };
            if !walked.insert(real) || files.len() >= WALK_MAX {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&folder) else {
                let name = folder.to_string_lossy();
                self.add("extension", "?", None, &folder, &name);
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    files.push(path);
                } else if entry.file_name() != "node_modules" {
                    folders.push(path);
                }
            }
        }
        files.sort();
        let rest = files.split_off(files.len().min(TREE_MAX));
        for path in files {
            let content = read(&path).map(|d| hex(&d)).unwrap_or_default();
            let name = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            self.add("extension", &name, None, &path, &content);
        }
        if !rest.is_empty() {
            // Trusted once, it asks again when what was not listed changes.
            let marks: Vec<String> = rest
                .iter()
                .map(|p| {
                    let meta = std::fs::metadata(p).ok();
                    let seen = meta.map(|m| (m.len(), m.modified().ok()));
                    format!("{}:{seen:?}", p.display())
                })
                .collect();
            let name = format!("+{}", rest.len());
            self.add(
                "extension",
                &name,
                None,
                dir,
                &hex(marks.join("\n").as_bytes()),
            );
        }
    }

    fn source(&mut self, level: &Path, source: Source) {
        match source {
            Source::Tree(at) => self.tree(&level.join(at)),
            Source::ClaudeSettings(at) | Source::McpJson(at) | Source::File(at) => {
                let path = level.join(at);
                let Some(data) = read(&path) else {
                    // There, and not readable as a file: said, never passed over.
                    if path.symlink_metadata().is_ok() {
                        self.add("config", at, None, &path, "");
                    }
                    return;
                };
                let parsed = serde_json::from_slice::<Value>(&data).ok();
                match (source, parsed) {
                    (Source::ClaudeSettings(_), Some(v)) => self.claude_settings(&v, &path),
                    (Source::McpJson(_), Some(v)) => self.servers(&v["mcpServers"], &path),
                    // What cannot be read apart is listed whole.
                    _ => self.add("config", at, None, &path, &hex(&data)),
                }
            }
        }
    }
}

/// What the engine of `adapter` would load for a chat in `folder`. The person's own home is theirs, not a project.
fn scan(adapter: &dyn Adapter, folder: &Path, home: &Path) -> Vec<Run> {
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let top = top(&folder);
    let mut scan = Scan {
        folder: &folder,
        runs: Vec::new(),
    };
    for level in folder.ancestors().take_while(|a| a.starts_with(top)) {
        if level == home {
            continue;
        }
        for source in adapter.loads() {
            scan.source(level, *source);
        }
    }
    scan.runs
}

/// The most of an engine's own record that is read (`~/.claude.json` keeps a history per project).
const MAX_RECORD: u64 = 32 << 20;

/// Whether the engine's own record says the person trusted the repository or this folder. Only read.
pub(crate) fn claude_trusts(home: &Path, folders: &[PathBuf]) -> bool {
    let record: Value = crate::care::limits::read_or_say(&home.join(".claude.json"), MAX_RECORD)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    folders
        .iter()
        .any(|f| record["projects"][f.to_string_lossy().as_ref()]["hasTrustDialogAccepted"] == true)
}

pub(crate) fn codex_trusts(home: &Path, folders: &[PathBuf]) -> bool {
    let Some(config) =
        crate::care::limits::read_or_say(&home.join(".codex/config.toml"), MAX_RECORD).and_then(
            |b| {
                String::from_utf8(b)
                    .ok()?
                    .parse::<toml_edit::DocumentMut>()
                    .ok()
            },
        )
    else {
        return false;
    };
    folders.iter().any(|f| {
        config
            .get("projects")
            .and_then(|p| p.get(f.to_string_lossy().as_ref()))
            .and_then(|p| p.get("trust_level"))
            .and_then(|l| l.as_str())
            == Some("trusted")
    })
}

fn record_file(hostd: &Path) -> PathBuf {
    super::record::root(hostd).join("trust.json")
}

/// The marks trusted, by repository.
fn trusted(hostd: &Path) -> BTreeMap<String, BTreeSet<String>> {
    std::fs::read(record_file(hostd))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// What a folder would run, and what stands for exactly that list.
#[derive(Debug, Serialize)]
pub(crate) struct Listing {
    pub folder: PathBuf,
    pub root: PathBuf,
    pub digest: String,
    pub runs: Vec<Run>,
    pub trusted: bool,
}

/// What the engines `adapters` would run in `folder`, and whether the person has said yes to it.
pub(crate) fn list(hostd: &Path, adapters: &[&dyn Adapter], folder: &Path, home: &Path) -> Listing {
    let root = root(folder);
    let mut runs: Vec<Run> = Vec::new();
    let mut by_engine = true;
    for adapter in adapters {
        let found = scan(*adapter, folder, home);
        by_engine &=
            found.is_empty() || adapter.trusts(home, &[root.clone(), folder.to_path_buf()]);
        for run in found {
            if !runs
                .iter()
                .any(|r| r.mark == run.mark && r.file == run.file)
            {
                runs.push(run);
            }
        }
    }
    let approved = trusted(hostd)
        .remove(root.to_string_lossy().as_ref())
        .unwrap_or_default();
    for run in &mut runs {
        run.new = !approved.is_empty() && !approved.contains(&run.mark);
    }
    let marks: BTreeSet<&str> = runs.iter().map(|r| r.mark.as_str()).collect();
    let trusted = by_engine || marks.iter().all(|m| approved.contains(*m));
    Listing {
        folder: folder.to_path_buf(),
        digest: hex(json!(marks).to_string().as_bytes()),
        root,
        runs,
        trusted,
    }
}

/// The person's yes to what `listing` shows.
pub(crate) fn grant(hostd: &Path, listing: &Listing) -> std::io::Result<()> {
    let mut all = trusted(hostd);
    all.entry(listing.root.to_string_lossy().into_owned())
        .or_default()
        .extend(listing.runs.iter().map(|r| r.mark.clone()));
    std::fs::create_dir_all(super::record::root(hostd))?;
    atlas_core::fs::write_atomic(
        &record_file(hostd),
        &serde_json::to_vec(&all)?,
        atlas_core::fs::Mode::OwnerOnly,
    )
}

#[cfg(test)]
mod limit_tests {
    /// Not read whole, whatever it says: the person is asked, and the log says why.
    #[test]
    fn an_engine_record_over_its_limit_is_not_taken_as_trust() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir_all(d.path().join(".codex")).unwrap();
        let record = format!(
            "[projects.\"{}\"]\ntrust_level = \"trusted\"\n#{}\n",
            repo.display(),
            " ".repeat(33 << 20)
        );
        std::fs::write(d.path().join(".codex/config.toml"), record).unwrap();
        assert!(!super::codex_trusts(d.path(), &[repo]));
    }
}
