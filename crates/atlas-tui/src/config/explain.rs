//! `atlas config explain` and the MCP tool `atlas_config_explain` (#878): the config a run would use, with where
//! every value came from (`atlas.yaml`, `atlas.local.yaml`, an automatic lease, an env file, atlas itself, a default)
//! and the command that will actually run. An agent sees what will happen before it starts anything.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::ProjectConfig;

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
    let (mut cfg, source) = super::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| ExplainError::Config(format!("{e:#}")))?;
    crate::runtime::proxy::adopt(&mut cfg, root);
    let base = raw(&root.join("atlas.yaml"));
    let local = raw(&root.join("atlas.local.yaml"));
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
        .map(|n| (n.clone(), one(&cfg, root, n, &base, &local, &file_env)))
        .collect();
    let source = match source {
        super::ConfigSource::File(_) => "file",
        super::ConfigSource::Detected => "detected",
    };
    Ok(
        json!({ "project": cfg.name, "source": source, "port_offset": cfg.port_offset, "services": services }),
    )
}

/// A YAML file as a value; `Null` when it is missing or unreadable (the loader already reported that).
fn raw(path: &Path) -> serde_norway::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_norway::from_str(&t).ok())
        .unwrap_or(serde_norway::Value::Null)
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
    file_env: &std::collections::HashMap<String, String>,
) -> Value {
    let def = &cfg.services[name];
    let addresses = crate::runtime::manager::addresses_of(cfg);
    let field = |key: &str, value: Value| json!({ "value": value, "source": source_of(base, local, name, key) });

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
        let c = super::refs::expand(c, Some(name), &addresses);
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
    for (k, v) in super::refs::peer_env(name, &addresses) {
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
            (super::refs::expand(v, Some(name), &addresses), from),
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
            (
                k.clone(),
                json!({ "value": redacted(&k, &v), "source": from }),
            )
        })
        .collect();

    let address = addresses.get(name);
    json!({
        "hostname": address.map(|a| a.hostname.clone()),
        "url": address.and_then(|a| a.url.clone()),
        "port": { "value": def.port, "source": port_source },
        "command": {
            "written": def.command,
            "runs": runs,
            "source": source_of(base, local, name, "command"),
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
                Some(super::Autostart::OnRequest) => json!("on_request"),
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
            json!({ "value": "x", "source": "env_files" })
        );
        assert_eq!(
            api["port"],
            json!({ "value": 3001, "source": "atlas.yaml" })
        );
        assert_eq!(
            api["dir"],
            json!({ "value": "apps/api", "source": "atlas.local.yaml" })
        );
        assert_eq!(api["health"]["source"], "default");
        assert_eq!(
            api["env"]["SHARED"],
            json!({ "value": "two", "source": "atlas.local.yaml" })
        );
        assert_eq!(
            api["env"]["KEEP"],
            json!({ "value": "yes", "source": "atlas.yaml" })
        );
        assert_eq!(api["env"]["PORT"]["source"], "atlas");
        assert_eq!(
            api["env"]["ATLAS_URL_WEB"]["value"],
            "http://localhost:3002"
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
}
