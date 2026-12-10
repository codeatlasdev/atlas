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

/// Write `opencode/opencode.json` into `dir` (and make the directories), beside which nothing else exists.
#[cfg(unix)]
pub(crate) fn render(dir: &Path, engine: &EngineConfig) -> std::io::Result<()> {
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
    let body = serde_json::to_string_pretty(&config_json(engine)).unwrap_or_default() + "\n";
    let mode = atlas_core::fs::Mode::Exact(0o644); // tree-access: the mode of hostd's own file below
    // tree-access: hostd's own file in crew-runtime/opencode-config, which the crewmate cannot write; written atomically
    atlas_core::fs::write_atomic(&inner.join("opencode.json"), body.as_bytes(), mode)
}

#[cfg(not(unix))]
pub(crate) fn render(_dir: &Path, _engine: &EngineConfig) -> std::io::Result<()> {
    Ok(())
}

/// Whether `dir` is hostd's and nobody else can write in it or in its `opencode/`, which holds only hostd's
/// `opencode.json`. Reads metadata only, never follows a link.
#[cfg(unix)]
pub(crate) fn sealed(dir: &Path) -> bool {
    // tree-access: a trait for reading the metadata of hostd's own directory, no path is opened here
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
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
pub(crate) fn ensure(dir: &Path, engine: &EngineConfig) -> bool {
    render(dir, engine).is_ok() && sealed(dir)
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
        assert!(ensure(&home, &engine(None, Some("m"), None)));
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
}
