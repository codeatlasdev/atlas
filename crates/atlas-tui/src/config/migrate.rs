//! `atlas config migrate` (#878): rewrite what an `atlas.yaml` repeats by hand into what Atlas resolves itself.
//!
//! Today that is one thing: a service's fixed port written into another value (`API_URL: http://localhost:3001` while
//! `api` has `port: 3001`). It becomes `http://localhost:${api.port}`: the same text today, and it follows the service
//! when its port changes (`port: auto`, or a worktree's offset, which shifts only a value that is exactly a port).
//!
//! The file is edited in place, so comments and layout stay. Every edit is proven before it is kept: the edited file
//! must read back with exactly one value changed, in a field where references are filled in (`env:` and `command:` of
//! a service, `command:` of an action), and equal to the old value once the reference is filled in. A match anywhere
//! else (a comment, `health:`, `open_url:`) is left alone; one in an eligible field that does not read back (a flow
//! mapping `{ A: … }` cannot hold `${…}` unquoted) is reported, never written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_norway::Value as Yaml;

/// One rewrite of one occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edit {
    /// 1-based line in the file.
    pub line: usize,
    /// The value it is in: `services.web.env.API_URL`, `services.api.command`, `actions[2].command`.
    pub path: String,
    pub from: String,
    pub to: String,
}

/// An occurrence in an eligible field the migration could not rewrite safely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skip {
    pub line: usize,
    pub path: String,
    pub from: String,
    /// What to write there by hand (quote the value first when it is in a `{ … }` mapping).
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub file: PathBuf,
    pub edits: Vec<Edit>,
    pub skipped: Vec<Skip>,
    /// The file with every kept edit; the original text when `edits` is empty.
    #[serde(skip)]
    pub text: String,
}

/// What `atlas.yaml` in `root` would become. Reads only.
pub fn plan(root: &Path) -> Result<Plan, String> {
    let file = root.join(super::loader::CONFIG_FILE);
    let original =
        std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let doc: Yaml =
        serde_norway::from_str(&original).map_err(|e| format!("{}: {e}", file.display()))?;
    let owners = fixed_ports(&doc);
    let mut lines: Vec<String> = original.split_inclusive('\n').map(str::to_string).collect();
    let (mut edits, mut skipped) = (Vec::new(), Vec::new());
    for i in 0..lines.len() {
        // Right to left, so an edit leaves the offsets of the matches before it valid.
        for (host, start, end, port) in host_ports(&lines[i]).into_iter().rev() {
            let Some(owner) = owners.get(&port) else {
                continue;
            };
            let reference = format!("${{{owner}.port}}");
            let from = lines[i][host..end].to_string();
            let to = format!("{}{reference}", &lines[i][host..start]);
            let mut candidate = lines.clone();
            candidate[i] = format!("{}{reference}{}", &lines[i][..start], &lines[i][end..]);
            let current: Yaml = serde_norway::from_str(&lines.concat()).unwrap_or(Yaml::Null);
            match proven(&current, &candidate.concat(), &reference, port) {
                Proof::Kept(path) => {
                    edits.push(Edit {
                        line: i + 1,
                        path,
                        from,
                        to,
                    });
                    lines = candidate;
                }
                Proof::Unsafe => {
                    if let Some(path) = eligible_holding(&current, &from) {
                        skipped.push(Skip {
                            line: i + 1,
                            path,
                            from,
                            to,
                        });
                    }
                }
                Proof::NotEligible => {}
            }
        }
    }
    edits.sort_by_key(|e| e.line);
    Ok(Plan {
        file,
        edits,
        skipped,
        text: lines.concat(),
    })
}

/// Write the plan's text when it changed. Returns whether it wrote.
pub fn apply(plan: &Plan) -> std::io::Result<bool> {
    if plan.edits.is_empty() {
        return Ok(false);
    }
    atlas_core::fs::write_atomic(
        &plan.file,
        plan.text.as_bytes(),
        atlas_core::fs::Mode::Default,
    )?;
    Ok(true)
}

enum Proof {
    /// The edit changes exactly one eligible value, which reads back equal: its path.
    Kept(String),
    /// The edit is in an eligible value but breaks or changes the document.
    Unsafe,
    /// The match is somewhere references are not filled in (a comment, `health:`, a key).
    NotEligible,
}

fn proven(before: &Yaml, edited: &str, reference: &str, port: u16) -> Proof {
    let Ok(after) = serde_norway::from_str::<Yaml>(edited) else {
        return Proof::Unsafe;
    };
    let mut changed = Vec::new();
    diff(before, &after, &mut Vec::new(), &mut changed);
    match changed.as_slice() {
        [] => Proof::NotEligible,
        [(path, Some(old), Some(new))] if eligible(path) => {
            if new.replace(reference, &port.to_string()) == *old {
                Proof::Kept(render(path))
            } else {
                Proof::Unsafe
            }
        }
        [(path, _, _)] if !eligible(path) => Proof::NotEligible,
        _ => Proof::Unsafe,
    }
}

/// A path step: a mapping key or a list index.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(usize),
}

/// Every place `a` and `b` differ: the path and, when both are strings, the two strings.
fn diff(
    a: &Yaml,
    b: &Yaml,
    at: &mut Vec<Step>,
    out: &mut Vec<(Vec<Step>, Option<String>, Option<String>)>,
) {
    match (a, b) {
        (Yaml::Mapping(x), Yaml::Mapping(y)) => {
            for (k, va) in x {
                let key = k.as_str().map_or_else(|| format!("{k:?}"), str::to_string);
                at.push(Step::Key(key));
                match y.get(k) {
                    Some(vb) => diff(va, vb, at, out),
                    None => out.push((at.clone(), None, None)),
                }
                at.pop();
            }
            if y.keys().any(|k| !x.contains_key(k)) {
                out.push((at.clone(), None, None));
            }
        }
        (Yaml::Sequence(x), Yaml::Sequence(y)) if x.len() == y.len() => {
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                at.push(Step::Index(i));
                diff(va, vb, at, out);
                at.pop();
            }
        }
        _ if a == b => {}
        (Yaml::String(x), Yaml::String(y)) => {
            out.push((at.clone(), Some(x.clone()), Some(y.clone())))
        }
        _ => out.push((at.clone(), None, None)),
    }
}

/// `services.<name>.env.<KEY>`, `services.<name>.command`, `actions[<i>].command`: where references are filled in.
fn eligible(path: &[Step]) -> bool {
    use Step::{Index, Key};
    match path {
        [Key(s), Key(_), Key(f), Key(_)] => s == "services" && f == "env",
        [Key(s), Key(_), Key(f)] => s == "services" && f == "command",
        [Key(a), Index(_), Key(f)] => a == "actions" && f == "command",
        _ => false,
    }
}

fn render(path: &[Step]) -> String {
    let mut out = String::new();
    for step in path {
        match step {
            Step::Key(k) if out.is_empty() => out.push_str(k),
            Step::Key(k) => {
                out.push('.');
                out.push_str(k);
            }
            Step::Index(i) => out.push_str(&format!("[{i}]")),
        }
    }
    out
}

/// The eligible value that contains `text`, for reporting a skipped occurrence.
fn eligible_holding(doc: &Yaml, text: &str) -> Option<String> {
    fn walk(v: &Yaml, at: &mut Vec<Step>, text: &str) -> Option<String> {
        match v {
            Yaml::String(s) if s.contains(text) && eligible(at) => Some(render(at)),
            Yaml::Mapping(m) => m.iter().find_map(|(k, v)| {
                at.push(Step::Key(k.as_str()?.to_string()));
                let hit = walk(v, at, text);
                at.pop();
                hit
            }),
            Yaml::Sequence(s) => s.iter().enumerate().find_map(|(i, v)| {
                at.push(Step::Index(i));
                let hit = walk(v, at, text);
                at.pop();
                hit
            }),
            _ => None,
        }
    }
    walk(doc, &mut Vec::new(), text)
}

/// `port -> service` for each number in a service's `port:` that exactly one service has.
fn fixed_ports(doc: &Yaml) -> BTreeMap<u16, String> {
    let mut seen: BTreeMap<u16, Vec<String>> = BTreeMap::new();
    for (name, def) in doc
        .get("services")
        .and_then(Yaml::as_mapping)
        .into_iter()
        .flatten()
    {
        let (Some(name), Some(port)) = (name.as_str(), def.get("port").and_then(Yaml::as_u64))
        else {
            continue;
        };
        if let Ok(port) = u16::try_from(port) {
            seen.entry(port).or_default().push(name.to_string());
        }
    }
    seen.into_iter()
        .filter(|(_, v)| v.len() == 1)
        .map(|(p, mut v)| (p, v.remove(0)))
        .collect()
}

/// Every `localhost:<port>` / `127.0.0.1:<port>` in `line`: (start of the host, start and end of the digits, port).
pub(crate) fn host_ports(line: &str) -> Vec<(usize, usize, usize, u16)> {
    let mut out = Vec::new();
    for host in ["localhost:", "127.0.0.1:"] {
        let mut from = 0;
        while let Some(i) = line[from..].find(host) {
            let at = from + i;
            let start = at + host.len();
            let end = start + line[start..].bytes().take_while(u8::is_ascii_digit).count();
            from = start;
            if end == start {
                continue;
            }
            if let Ok(port) = line[start..end].parse::<u16>() {
                out.push((at, start, end, port));
            }
        }
    }
    out.sort_by_key(|o| o.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(text: &str) -> tempfile::TempDir {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("atlas.yaml"), text).unwrap();
        dir
    }

    const BEFORE: &str = "\
# yaml-language-server: $schema=x
name: shop
services:
  api:
    command: node api.js --port 3001   # the API: localhost:3001
    port: 3001
    health: http://localhost:3001/health
  web:
    command: vite --port 3002 --api http://localhost:3001
    port: 3002
    env:
      # browser side
      VITE_API_URL: http://localhost:3001/v1
      QUOTED: \"http://127.0.0.1:3001\"
      FLOW_OK: plain
      OTHER: http://localhost:9999
    open_url: http://localhost:3002/admin
  worker:
    command: w
    env: { API: http://localhost:3001 }
actions:
  - key: x
    label: Seed
    command: curl -X POST localhost:3001/seed && open http://127.0.0.1:3002/
";

    #[test]
    fn a_repeated_port_becomes_a_reference_and_everything_else_stays_byte_for_byte() {
        let dir = project(BEFORE);
        let p = plan(dir.path()).unwrap();
        let after = BEFORE
            .replace(
                "--api http://localhost:3001",
                "--api http://localhost:${api.port}",
            )
            .replace(
                "http://localhost:3001/v1",
                "http://localhost:${api.port}/v1",
            )
            .replace(
                "\"http://127.0.0.1:3001\"",
                "\"http://127.0.0.1:${api.port}\"",
            )
            .replace(
                "localhost:3001/seed && open http://127.0.0.1:3002/",
                "localhost:${api.port}/seed && open http://127.0.0.1:${web.port}/",
            );
        assert_eq!(
            p.text, after,
            "comments, health, open_url, an unknown port and the comment stay"
        );
        let paths: Vec<_> = p.edits.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "services.web.command",
                "services.web.env.VITE_API_URL",
                "services.web.env.QUOTED",
                "actions[0].command",
                "actions[0].command"
            ]
        );
        assert_eq!(
            p.edits[1],
            Edit {
                line: 13,
                path: "services.web.env.VITE_API_URL".into(),
                from: "localhost:3001".into(),
                to: "localhost:${api.port}".into()
            }
        );
        // `{ API: http://localhost:${api.port} }` is not valid YAML: reported, never written.
        assert_eq!(
            p.skipped,
            [Skip {
                line: 20,
                path: "services.worker.env.API".into(),
                from: "localhost:3001".into(),
                to: "localhost:${api.port}".into()
            }]
        );
    }

    #[test]
    fn the_migrated_file_loads_with_the_same_values_and_follows_a_port_change() {
        let dir = project(BEFORE);
        let p = plan(dir.path()).unwrap();
        assert!(apply(&p).unwrap());
        let (cfg, errors) = crate::config::load_checked(dir.path()).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let addresses = crate::runtime::manager::addresses_of(&cfg);
        let web = &cfg.services["web"];
        assert_eq!(
            crate::config::refs::expand(&web.env["VITE_API_URL"], Some("web"), &addresses),
            "http://localhost:3001/v1"
        );
        // Nothing left to do: a second run finds no edit.
        assert!(plan(dir.path()).unwrap().edits.is_empty());
        assert!(!apply(&plan(dir.path()).unwrap()).unwrap());
        // The point of it: `api` moves, and the value moves with it (before, it kept saying 3001).
        let file = dir.path().join("atlas.yaml");
        let moved = std::fs::read_to_string(&file)
            .unwrap()
            .replace("    port: 3001\n", "    port: 4001\n");
        std::fs::write(&file, moved).unwrap();
        let (cfg, _) = crate::config::load_checked(dir.path()).unwrap();
        let addresses = crate::runtime::manager::addresses_of(&cfg);
        assert_eq!(
            crate::config::refs::expand(
                &cfg.services["web"].env["VITE_API_URL"],
                Some("web"),
                &addresses
            ),
            "http://localhost:4001/v1"
        );
    }

    #[test]
    fn a_port_two_services_share_is_not_guessed() {
        let dir = project(
            "name: p\nservices:\n  a:\n    command: x\n    port: 3001\n    enabled: false\n  b:\n    command: 'curl localhost:3001'\n    port: 3001\n",
        );
        assert!(plan(dir.path()).unwrap().edits.is_empty());
    }
}
