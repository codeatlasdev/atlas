//! `atlas config explain` and the MCP tool `atlas_config_explain` (#878): the config a run would use, with where
//! every value came from (`atlas.yaml`, `atlas.local.yaml`, an automatic lease, an env file, atlas itself, a default)
//! and the command that will actually run. An agent sees what will happen before it starts anything.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use atlas_config::ProjectConfig;

/// Where a value came from.
const FROM_YAML: &str = "atlas.yaml";
const FROM_LOCAL: &str = "atlas.local.yaml";
const FROM_DEFAULT: &str = "default";
const FROM_AUTO: &str = "auto";
const FROM_ENV_FILES: &str = "env_files";
const FROM_ATLAS: &str = "atlas";

/// Why [`explain`] has no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum ExplainError {
    Unknown { known: Vec<String> },
    Config(String),
}

/// The resolved config of every service (or only `service`), each value with its source.
pub fn explain(root: &Path, service: Option<&str>) -> Result<Value, ExplainError> {
    let (mut cfg, source) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| ExplainError::Config(format!("{e:#}")))?;
    crate::runtime::proxy::adopt(&mut cfg, root);
    let texts = Texts {
        base: std::fs::read_to_string(root.join("atlas.yaml")).unwrap_or_default(),
        local: std::fs::read_to_string(root.join("atlas.local.yaml")).unwrap_or_default(),
    };
    let base = parse(&texts.base);
    let local = parse(&texts.local);
    let file_env = crate::runtime::envfile::load_env_files(root, &cfg.env_files);
    let mut names: Vec<&String> = cfg.services.keys().collect();
    names.sort();
    if let Some(s) = service
        && !cfg.services.contains_key(s)
    {
        return Err(ExplainError::Unknown {
            known: names.into_iter().cloned().collect(),
        });
    }
    let services: serde_json::Map<String, Value> = names
        .into_iter()
        .filter(|n| service.is_none_or(|s| s == n.as_str()))
        .map(|n| {
            (
                n.clone(),
                one(&cfg, root, n, &base, &local, &texts, &file_env),
            )
        })
        .collect();
    let source = match source {
        atlas_config::ConfigSource::File(_) => "file",
        atlas_config::ConfigSource::Detected => "detected",
    };
    Ok(
        json!({ "project": cfg.name, "source": source, "port_offset": cfg.port_offset, "services": services }),
    )
}

/// A YAML file's text as a value; `Null` when it is missing or unreadable (the loader already reported that).
fn parse(text: &str) -> serde_norway::Value {
    serde_norway::from_str(text).unwrap_or(serde_norway::Value::Null)
}

/// The two files' texts, to name the line a value is on.
struct Texts {
    base: String,
    local: String,
}

impl Texts {
    /// The 1-based line of `path` in the file `source` names; `None` for a source that is no file.
    fn line(&self, source: &str, path: &[&str]) -> Option<usize> {
        match source {
            FROM_YAML => line_of(&self.base, path),
            FROM_LOCAL => line_of(&self.local, path),
            _ => None,
        }
    }
}

/// The 1-based line where the key at `path` (`["services", "api", "port"]`) is written, walking block mappings by
/// indent and looking inside a one-line flow mapping (`db: { port: 5432 }`). `None` when it is not there or when it
/// sits where this walk cannot be sure (a flow mapping over several lines): no line is better than a wrong one.
fn line_of(text: &str, path: &[&str]) -> Option<usize> {
    let mut open: Vec<(usize, String)> = Vec::new();
    let mut braces = 0i32;
    for (i, raw) in text.lines().enumerate() {
        if braces > 0 {
            braces += brace_balance(raw);
            continue;
        }
        let body = raw.trim_start();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let indent = raw.len() - body.len();
        let Some((key, rest)) = split_key(body) else {
            continue;
        };
        while open.last().is_some_and(|(d, _)| *d >= indent) {
            open.pop();
        }
        open.push((indent, key));
        let keys: Vec<&str> = open.iter().map(|(_, k)| k.as_str()).collect();
        if keys == path {
            return Some(i + 1);
        }
        let rest = rest.trim();
        let balance = brace_balance(rest);
        if balance > 0 {
            braces = balance;
            continue;
        }
        if rest.starts_with('{') && path.len() > keys.len() && path[..keys.len()] == keys[..] {
            return in_flow(rest, &path[keys.len()..]).then_some(i + 1);
        }
    }
    None
}

/// `key: rest` of a mapping line (plain or quoted key); `None` for anything else (a list item, a scalar line).
fn split_key(body: &str) -> Option<(String, &str)> {
    let (key, after) = match body.chars().next()? {
        q @ ('"' | '\'') => {
            let end = body[1..].find(q)? + 1;
            (&body[1..end], &body[end + 1..])
        }
        _ => {
            let end = body.find(':')?;
            (&body[..end], &body[end..])
        }
    };
    let rest = after.strip_prefix(':')?;
    (rest.is_empty() || rest.starts_with(' ')).then(|| (key.trim().to_string(), rest))
}

/// `{` minus `}` outside quotes: how many flow mappings this text leaves open.
fn brace_balance(text: &str) -> i32 {
    let mut quote = None;
    let mut n = 0;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => n += 1,
            (None, '}') => n -= 1,
            (None, '#') => break,
            _ => {}
        }
    }
    n
}

/// Whether the one-line flow mapping `flow` has the keys of `path`, in order (`env: { PG: x }` for `["env", "PG"]`).
fn in_flow(flow: &str, path: &[&str]) -> bool {
    let mut from = 0;
    path.iter().all(|k| {
        let found = [format!("{k}:"), format!("\"{k}\":"), format!("'{k}':")]
            .iter()
            .filter_map(|pat| {
                flow[from..]
                    .match_indices(pat.as_str())
                    .find_map(|(at, _)| {
                        let before = flow[..from + at].chars().next_back();
                        matches!(before, Some('{' | ',' | ' ')).then_some(from + at + pat.len())
                    })
            })
            .min();
        found.map(|end| from = end).is_some()
    })
}

/// Whether `file` sets `services.<service>.<key>`.
fn sets(file: &serde_norway::Value, service: &str, key: &str) -> bool {
    file.get("services")
        .and_then(|s| s.get(service))
        .and_then(|s| s.get(key))
        .is_some()
}

fn source_of(
    base: &serde_norway::Value,
    local: &serde_norway::Value,
    service: &str,
    key: &str,
) -> &'static str {
    if sets(local, service, key) {
        FROM_LOCAL
    } else if sets(base, service, key) {
        FROM_YAML
    } else {
        FROM_DEFAULT
    }
}

fn one(
    cfg: &ProjectConfig,
    root: &Path,
    name: &str,
    base: &serde_norway::Value,
    local: &serde_norway::Value,
    texts: &Texts,
    file_env: &std::collections::HashMap<String, String>,
) -> Value {
    let def = &cfg.services[name];
    let addresses = cfg.addresses();
    let field = |key: &str, value: Value| {
        let source = source_of(base, local, name, key);
        json!({ "value": value, "source": source, "line": texts.line(source, &["services", name, key]) })
    };

    let port_source = if cfg.auto_ports.contains(name) {
        FROM_AUTO
    } else {
        source_of(base, local, name, "port")
    };
    let work_dir = def
        .dir
        .as_ref()
        .map_or_else(|| root.to_path_buf(), |d| root.join(d));
    let runs = def.command.as_ref().map(|c| {
        let c = atlas_config::refs::expand(c, Some(name), &addresses);
        match def.port {
            Some(p) if cfg.auto_ports.contains(name) => {
                crate::runtime::frameworks::adapt(&c, p, &work_dir)
            }
            _ => c,
        }
    });

    // The environment the process gets, lowest layer first, each variable with the layer that set it last.
    let mut env: BTreeMap<String, (String, &str)> = BTreeMap::new();
    if let Some(ca) = crate::runtime::proxy::node_ca() {
        env.insert(
            crate::runtime::proxy::NODE_CA_ENV.into(),
            (ca.display().to_string(), FROM_ATLAS),
        );
    }
    for (k, v) in atlas_config::refs::peer_env(name, &addresses) {
        env.insert(k, (v, FROM_ATLAS));
    }
    for (k, v) in file_env {
        env.insert(k.clone(), (v.clone(), FROM_ENV_FILES));
    }
    let local_env = local
        .get("services")
        .and_then(|s| s.get(name))
        .and_then(|s| s.get("env"));
    for (k, v) in &def.env {
        let from = if local_env.and_then(|e| e.get(k.as_str())).is_some() {
            FROM_LOCAL
        } else {
            FROM_YAML
        };
        env.insert(
            k.clone(),
            (atlas_config::refs::expand(v, Some(name), &addresses), from),
        );
    }
    // The spawner's order: `env:` and `port_env` share one layer, then what atlas always sets.
    if let (Some(var), Some(p)) = (&def.port_env, def.port) {
        env.insert(var.clone(), (p.to_string(), FROM_ATLAS));
    }
    if let Some(p) = def.port {
        env.insert("PORT".into(), (p.to_string(), FROM_ATLAS));
    }
    env.insert("FORCE_COLOR".into(), ("1".into(), FROM_ATLAS));
    env.insert("BROWSER".into(), ("none".into(), FROM_ATLAS));
    let env: serde_json::Map<String, Value> = env
        .into_iter()
        .map(|(k, (v, from))| {
            let line = texts.line(from, &["services", name, "env", &k]);
            (
                k.clone(),
                json!({ "value": redacted(&k, &v), "source": from, "line": line }),
            )
        })
        .collect();

    let address = addresses.get(name);
    json!({
        "hostname": address.map(|a| a.hostname.clone()),
        "url": address.and_then(|a| a.url.clone()),
        "port": {
            "value": def.port,
            "source": port_source,
            "line": texts.line(port_source, &["services", name, "port"]),
        },
        "command": {
            "written": def.command,
            "runs": runs,
            "source": source_of(base, local, name, "command"),
            "line": texts.line(source_of(base, local, name, "command"), &["services", name, "command"]),
        },
        "dir": field("dir", json!(def.dir)),
        "depends_on": field(
            "depends_on",
            json!(def.deps().into_iter().map(|(d, c)| json!({ "service": d, "condition": c.as_str() })).collect::<Vec<_>>()),
        ),
        "health": field("health", json!(def.health)),
        "ready_log": field("ready_log", json!(def.ready_log)),
        "enabled": field("enabled", json!(def.is_enabled())),
        "autostart": field(
            "autostart",
            match def.autostart {
                Some(atlas_config::Autostart::OnRequest) => json!("on_request"),
                _ => json!(def.is_autostart()),
            },
        ),
        "env": env,
    })
}

/// A value whose name or shape looks secret (`*_TOKEN`, `PASSWORD`, an API key, URL credentials) is shown as
/// `[redacted]`, the same rule the crash reports use.
fn redacted(key: &str, value: &str) -> String {
    let line = format!("{key}={value}");
    let scrubbed = atlas_core::redact::redact(&line);
    if scrubbed == line {
        value.to_string()
    } else {
        scrubbed
            .strip_prefix(&format!("{key}="))
            .unwrap_or(atlas_core::redact::REDACTED)
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(base: &str, local: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("atlas.yaml"), base).unwrap();
        if let Some(l) = local {
            std::fs::write(dir.path().join("atlas.local.yaml"), l).unwrap();
        }
        dir
    }

    #[test]
    fn every_value_names_the_file_that_set_it_and_the_command_that_will_run() {
        let dir = project(
            "name: shop\nenv_files: [.env]\nservices:\n  api:\n    command: 'node api.js --base ${self.url}'\n    port: 3001\n    env: { SHARED: one, KEEP: yes }\n  web:\n    command: w\n    port: 3002\n",
            Some("services:\n  api:\n    env: { SHARED: two }\n    dir: apps/api\n"),
        );
        std::fs::write(dir.path().join(".env"), "KEEP=file\nFROM_FILE=x\n").unwrap();
        let v = explain(dir.path(), Some("api")).unwrap();
        let api = &v["services"]["api"];
        assert_eq!(
            api["env"]["FROM_FILE"],
            json!({ "value": "x", "source": "env_files", "line": null })
        );
        assert_eq!(
            api["port"],
            json!({ "value": 3001, "source": "atlas.yaml", "line": 6 })
        );
        assert_eq!(
            api["dir"],
            json!({ "value": "apps/api", "source": "atlas.local.yaml", "line": 4 })
        );
        assert_eq!(api["health"]["source"], "default");
        assert_eq!(
            api["env"]["SHARED"],
            json!({ "value": "two", "source": "atlas.local.yaml", "line": 3 })
        );
        assert_eq!(
            api["env"]["KEEP"],
            json!({ "value": "yes", "source": "atlas.yaml", "line": 7 })
        );
        assert_eq!(api["env"]["PORT"]["source"], "atlas");
        assert_eq!(
            api["env"]["ATLAS_URL_WEB"]["value"],
            "http://localhost:3002"
        );
        assert_eq!(api["health"]["line"], json!(null));
        assert_eq!(
            (&api["command"]["source"], &api["command"]["line"]),
            (&json!("atlas.yaml"), &json!(5)),
            "an agent jumps to atlas.yaml:5"
        );
        assert_eq!(api["command"]["written"], "node api.js --base ${self.url}");
        assert_eq!(
            api["command"]["runs"],
            "node api.js --base http://localhost:3001"
        );
        assert!(
            v["services"].get("web").is_none(),
            "only the service asked for"
        );
    }

    #[test]
    fn an_auto_port_says_auto_and_a_vite_command_shows_its_flags() {
        let home = tempfile::TempDir::new().unwrap();
        unsafe { std::env::set_var("HOME", home.path()) };
        let dir = project(
            "name: shop\nservices:\n  web:\n    command: vite\n    port: auto\n",
            None,
        );
        let v = explain(dir.path(), None).unwrap();
        let web = &v["services"]["web"];
        assert_eq!(web["port"]["source"], "auto");
        let port = web["port"]["value"].as_u64().unwrap();
        assert_eq!(
            web["command"]["runs"],
            format!("vite --port {port} --strictPort --host 127.0.0.1")
        );
    }

    #[test]
    fn a_secret_looking_value_is_redacted_and_an_unknown_service_lists_the_real_ones() {
        let dir = project(
            "name: shop\nservices:\n  api:\n    command: a\n    env: { API_TOKEN: sk-live-1234567890abcdef, LOG: debug }\n",
            None,
        );
        let v = explain(dir.path(), None).unwrap();
        assert_eq!(
            v["services"]["api"]["env"]["API_TOKEN"]["value"],
            atlas_core::redact::REDACTED
        );
        assert_eq!(v["services"]["api"]["env"]["LOG"]["value"], "debug");
        assert_eq!(
            explain(dir.path(), Some("apx")),
            Err(ExplainError::Unknown {
                known: vec!["api".into()]
            })
        );
    }

    // #878: `explain` names the line (`atlas.yaml:12`), found by walking the text, so it must not be fooled by a
    // comment, the same key in another service or a quoted key, and must say "not sure" rather than guess.
    #[test]
    fn a_value_is_located_by_its_path_and_an_unsure_place_is_none() {
        let text = "name: shop\n# port: 1 in a comment\nservices:\n  web:\n    port: 3000\n  api:\n    # port: 2\n    command: a\n    port: 3001\n    env:\n      \"LOG\": debug\n  db: { port: 5432, env: { PG: x } }\n  cache: {\n    port: 6379 }\n";
        let at = |path: &[&str]| line_of(text, path);
        assert_eq!(at(&["services", "api", "port"]), Some(9));
        assert_eq!(at(&["services", "web", "port"]), Some(5));
        assert_eq!(at(&["services", "api", "env", "LOG"]), Some(11));
        assert_eq!(at(&["services", "db", "port"]), Some(12));
        assert_eq!(at(&["services", "db", "env", "PG"]), Some(12));
        assert_eq!(at(&["services", "api", "dir"]), None);
        assert_eq!(
            at(&["services", "cache", "port"]),
            None,
            "a multi-line flow mapping is not guessed"
        );
    }
}
