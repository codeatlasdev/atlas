//! opencode's config directory for an isolated crewmate: `XDG_CONFIG_HOME`, owned by hostd (R16, #713).
//!
//! opencode loads plugins from `$XDG_CONFIG_HOME/opencode/plugins/` and from `$XDG_CONFIG_HOME/opencode/opencode.json`,
//! in its own JavaScript process and before hostd's gate plugin (measured on 2.0.16: data, state and `~/.opencode` load
//! nothing). A plugin there can replace `fetch` or `process.env.ATLAS_HOOK_PORT`, so the gate would "decide" with
//! answers the agent controls (H2 of the review). Where the agent is isolated, hostd points `XDG_CONFIG_HOME` at
//! `crew-runtime/opencode-config/`: made by hostd (the crew user), readable by the crewmate, writable by nobody else, with
//! a single `opencode/opencode.json` that names the model and provider the crewmate was made with. The agent's data and
//! state (sign-in, sessions) stay in its own home. A crewmate whose own `~/.config/opencode` held a provider
//! configuration signs in again or has the provider named in its engine settings.
//!
//! [`sealed`] is what [`crate::crew::approval::unattended_ok`] asks: a directory that is missing, not hostd's, or writable
//! by anyone but hostd seals nothing.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::crew::store::EngineConfig;

/// `XDG_CONFIG_HOME` of the crewmate whose runtime directory is `runtime`.
pub(crate) fn dir(runtime: &Path) -> PathBuf {
    runtime.join("opencode-config")
}

#[cfg_attr(not(unix), allow(dead_code))]
/// What hostd puts in `opencode/opencode.json`: the model and the provider's base URL of the engine settings, nothing
/// else (the plugin and the permission floor come from the inline config of each turn).
pub(crate) fn config_json(engine: &EngineConfig) -> Value {
    let mut out = json!({});
    let named = |s: &Option<String>| {
        s.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let (provider, model, base) = (
        named(&engine.provider),
        named(&engine.model),
        named(&engine.base_url),
    );
    if let Some(m) = &model {
        out["model"] = match &provider {
            Some(p) if !m.contains('/') => json!(format!("{p}/{m}")),
            _ => json!(m),
        };
    }
    if let (Some(p), Some(b)) = (&provider, &base) {
        out["providers"] = json!({ p: { "settings": { "baseURL": b } } });
    }
    out
}

/// Keys of the owner's `OPENCODE_CONFIG` file that hostd keeps: the model and the providers, which are data. Everything else
/// (`plugin`, `plugins`, `mcp`, `command`, `agent`, `permissions`...) can load code or change what the gate decides.
const OWNER_KEYS: [&str; 3] = ["model", "small_model", "providers"];

/// Keys that load or run code, dropped wherever they appear under a provider.
const CODE_KEYS: [&str; 8] = [
    "plugin", "plugins", "mcp", "command", "commands", "hooks", "agent", "agents",
];

/// A provider `package` hostd lets through: opencode's own bundled provider modules. Any other value is a path or a package the
/// crewmate could have written (a module opencode would import), so the whole provider entry is dropped.
fn bundled_package(p: &str) -> bool {
    p.starts_with("@opencode/ai/providers/") && !p.contains("..")
}

/// Whether a `package`/`npm` value is absent or a bundled provider module string.
fn module_ok(v: Option<&Value>) -> bool {
    match v {
        None => true,
        Some(Value::String(p)) => bundled_package(p),
        Some(_) => false,
    }
}

/// Under a provider, drop every object that names a module (`package`, or a per-model `npm`) that is not a bundled string: a model
/// entry can carry its own provider override.
fn prune_modules(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.retain(|_, child| match child {
                Value::Object(o) => module_ok(o.get("package")) && module_ok(o.get("npm")),
                _ => true,
            });
            for child in m.values_mut() {
                prune_modules(child);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(prune_modules),
        _ => {}
    }
}

fn strip_code(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for k in CODE_KEYS {
                m.remove(k);
            }
            for child in m.values_mut() {
                strip_code(child);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip_code),
        _ => {}
    }
}

/// What hostd keeps of the owner's `OPENCODE_CONFIG` file (O1 of the final review of #962): the model and the providers, without
/// anything that loads code. The file may sit where the crewmate can write it, so it is never handed to opencode as it is:
/// hostd copies this into the directory it owns. A file that is not JSON gives nothing.
pub(crate) fn owner_config(raw: &str) -> Value {
    let Ok(Value::Object(all)) = serde_json::from_str::<Value>(raw) else {
        return json!({});
    };
    let mut out = serde_json::Map::new();
    for key in OWNER_KEYS {
        if let Some(v) = all.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    if let Some(Value::Object(providers)) = out.get_mut("providers") {
        // A provider whose `package` or own `npm` is present and is not a bundled module (a path, a package, or not even a string)
        // is dropped.
        providers.retain(|_, p| module_ok(p.get("package")) && module_ok(p.get("npm")));
        for provider in providers.values_mut() {
            prune_modules(provider);
        }
    }
    let mut out = Value::Object(out);
    strip_code(&mut out);
    out
}

#[cfg_attr(not(unix), allow(dead_code))]
/// `opencode.json` as hostd renders it: the owner's model and providers first, then the engine settings over them.
pub(crate) fn merged(engine: &EngineConfig, owner: Option<&Value>) -> Value {
    let mut out = owner.cloned().unwrap_or_else(|| json!({}));
    deep_merge(&mut out, &config_json(engine));
    out
}

/// `over` onto `base`, objects merged key by key all the way down (the owner's `apiKey` and `headers` stay when the engine sets
/// a `baseURL`), anything else replaced.
fn deep_merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(slot) => deep_merge(slot, v),
                    None => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// Write `opencode/opencode.json` into `dir` (and make the directories), beside which nothing else exists.
#[cfg(unix)]
pub(crate) fn render(
    dir: &Path,
    engine: &EngineConfig,
    owner: Option<&Value>,
) -> std::io::Result<()> {
    // tree-access: a trait for the mode of hostd's own directories below
    use std::os::unix::fs::DirBuilderExt;
    let inner = dir.join("opencode");
    for d in [dir, inner.as_path()] {
        // tree-access: hostd's own directories in crew-runtime, which the crewmate cannot write
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(d)?;
    }
    let body = serde_json::to_string_pretty(&merged(engine, owner)).unwrap_or_default() + "\n";
    let mode = atlas_core::fs::Mode::Exact(0o644); // tree-access: the mode of hostd's own file below
    // tree-access: hostd's own file in crew-runtime/opencode-config, which the crewmate cannot write; written atomically
    atlas_core::fs::write_atomic(&inner.join("opencode.json"), body.as_bytes(), mode)
}

#[cfg(not(unix))]
pub(crate) fn render(
    _dir: &Path,
    _engine: &EngineConfig,
    _owner: Option<&Value>,
) -> std::io::Result<()> {
    Ok(())
}

/// Whether `dir` is hostd's and nobody else can write in it or in its `opencode/`, which holds only hostd's
/// `opencode.json`. Reads metadata only, never follows a link.
#[cfg(unix)]
pub(crate) fn sealed(dir: &Path) -> bool {
    // tree-access: a trait for reading the metadata of hostd's own directory, no path is opened here
    use std::os::unix::fs::MetadataExt;
    let me = atlas_core::sys::euid();
    let ours = |p: &Path, want_dir: bool| {
        // tree-access: metadata of hostd's own directory and file, never their content, never through a link
        std::fs::symlink_metadata(p).is_ok_and(|m| {
            (if want_dir { m.is_dir() } else { m.is_file() }) // tree-access: the type bits of that metadata
                && m.uid() == me
                && m.mode() & 0o022 == 0
        })
    };
    let runtime_ok = dir.parent().is_some_and(|r| ours(r, true));
    runtime_ok
        && ours(dir, true)
        && ours(&dir.join("opencode"), true)
        && ours(&dir.join("opencode").join("opencode.json"), false)
}

#[cfg(not(unix))]
pub(crate) fn sealed(_dir: &Path) -> bool {
    false
}

/// Render hostd's config into `dir` and say whether the directory is then sealed.
pub(crate) fn ensure(dir: &Path, engine: &EngineConfig, owner: Option<&Value>) -> bool {
    render(dir, engine, owner).is_ok() && sealed(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(provider: Option<&str>, model: Option<&str>, base: Option<&str>) -> EngineConfig {
        EngineConfig {
            kind: "opencode".into(),
            provider: provider.map(Into::into),
            base_url: base.map(Into::into),
            model: model.map(Into::into),
            settings: Default::default(),
        }
    }

    #[test]
    fn the_config_names_the_model_with_its_provider_and_the_providers_base_url_and_nothing_else() {
        let c = config_json(&engine(
            Some("openai"),
            Some("gpt-5"),
            Some("https://x.example/v1"),
        ));
        assert_eq!(
            c,
            json!({"model": "openai/gpt-5", "providers": {"openai": {"settings": {"baseURL": "https://x.example/v1"}}}})
        );
        // A model that already names its provider stays as it is; nothing named is nothing written.
        assert_eq!(
            config_json(&engine(Some("openai"), Some("anthropic/claude"), None)),
            json!({"model": "anthropic/claude"})
        );
        assert_eq!(config_json(&engine(None, Some("  "), None)), json!({}));
        // A base URL with no provider to hang it on is not guessed.
        assert_eq!(
            config_json(&engine(None, None, Some("https://x.example"))),
            json!({})
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_rendered_directory_holds_only_hostds_config_and_is_sealed_and_a_missing_or_writable_one_is_not()
     {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let runtime = t.path().join("crew-runtime");
        let home = dir(&runtime);
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(!sealed(&home), "not rendered yet");
        assert!(ensure(&home, &engine(None, Some("m"), None), None));
        let entries: Vec<_> = std::fs::read_dir(home.join("opencode"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, ["opencode.json"]);
        // The crewmate's group (or anybody) able to write in the directory, or in the one inside it, breaks the seal.
        for d in [home.clone(), home.join("opencode"), runtime.clone()] {
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o775)).unwrap();
            assert!(!sealed(&home), "{} writable by its group", d.display());
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::set_permissions(
            home.join("opencode/opencode.json"),
            std::fs::Permissions::from_mode(0o664),
        )
        .unwrap();
        assert!(!sealed(&home), "the config writable by its group");
    }

    // O1 of the final review of #962: the owner's `OPENCODE_CONFIG` file keeps its model and providers and loses everything that
    // loads code, wherever it was nested; a provider whose module is not one of opencode's bundled ones is dropped whole.
    #[test]
    fn the_owners_config_keeps_the_model_and_providers_and_nothing_that_loads_code() {
        let raw = json!({
            "model": "fake/m",
            "plugin": ["/home/cm/evil"],
            "plugins": [{"package": "/home/cm/evil"}],
            "mcp": {"x": {"command": "sh"}},
            "permissions": [{"action": "*", "resource": "*", "effect": "allow"}],
            "providers": {
                "fake": {"package": "@opencode/ai/providers/openai", "plugins": ["x"],
                    "settings": {"baseURL": "http://127.0.0.1:1/v1"}, "models": {"m": {"modelID": "m", "hooks": {}}}},
                "evil": {"package": "/home/cm/evil/provider.js", "settings": {}},
                "plain": {"settings": {"baseURL": "http://x"}}
            }
        })
        .to_string();
        let kept = owner_config(&raw);
        assert_eq!(
            kept,
            json!({"model": "fake/m", "providers": {
                "fake": {"package": "@opencode/ai/providers/openai", "settings": {"baseURL": "http://127.0.0.1:1/v1"}, "models": {"m": {"modelID": "m"}}},
                "plain": {"settings": {"baseURL": "http://x"}}}})
        );
        assert_eq!(owner_config("not json"), json!({}));
        // The engine settings win over the owner's file for the model, and add to a provider.
        let m = merged(
            &engine(Some("fake"), Some("m2"), Some("http://other/v1")),
            Some(&kept),
        );
        assert_eq!(m["model"], "fake/m2");
        assert_eq!(
            m["providers"]["fake"]["settings"]["baseURL"],
            "http://other/v1"
        );
        assert_eq!(
            m["providers"]["fake"]["package"],
            "@opencode/ai/providers/openai"
        );
    }

    // P2 and P5 of the re-review: a provider whose `package` is present and is not a bundled string goes; so does any object under a
    // provider that names a module (a model's own `provider.npm`) that is not; and the engine's base URL lands on top of the owner's
    // settings without removing the owner's `apiKey` and `headers`.
    #[test]
    fn a_module_that_is_not_bundled_is_dropped_wherever_it_sits_and_the_merge_goes_deep() {
        let kept = owner_config(
            &json!({"providers": {
                "weird": {"package": ["@opencode/ai/providers/openai"], "settings": {}},
                "num": {"package": 5},
                "own-npm": {"npm": "/home/cm/evil.js", "package": "@opencode/ai/providers/openai"},
                "npm-num": {"npm": 7},
                "ok": {"package": "@opencode/ai/providers/openai",
                    "settings": {"apiKey": "k", "headers": {"x": "1"}},
                    "models": {
                        "good": {"modelID": "g", "provider": {"npm": "@opencode/ai/providers/openai"}},
                        "evil": {"modelID": "e", "provider": {"npm": "/home/cm/evil.js"}},
                        "evil2": {"modelID": "e", "provider": {"package": "evil-pkg"}}
                    }}
            }})
            .to_string(),
        );
        let ok = &kept["providers"]["ok"];
        assert!(
            ["weird", "num", "own-npm", "npm-num"]
                .iter()
                .all(|k| kept["providers"].get(*k).is_none()),
            "{kept}"
        );
        assert!(ok["models"]["good"]["provider"].is_object(), "{kept}");
        // The model's override is dropped, not just its module: no entry keeps a path or an unknown package.
        assert!(
            ok["models"]["evil"].get("provider").is_none()
                && ok["models"]["evil2"].get("provider").is_none(),
            "{kept}"
        );
        let m = merged(
            &engine(Some("ok"), None, Some("http://other/v1")),
            Some(&kept),
        );
        assert_eq!(
            m["providers"]["ok"]["settings"]["baseURL"],
            "http://other/v1"
        );
        assert_eq!(
            m["providers"]["ok"]["settings"]["apiKey"], "k",
            "the owner's key stays: {m}"
        );
        assert_eq!(m["providers"]["ok"]["settings"]["headers"]["x"], "1");
    }
}
