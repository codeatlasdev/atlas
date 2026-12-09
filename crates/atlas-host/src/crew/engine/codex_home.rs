//! codex's `CODEX_HOME` for an isolated crewmate: a directory hostd owns the important files of (R16, #713).
//!
//! codex reads hooks from `$CODEX_HOME/hooks.json` and `[hooks]` of `$CODEX_HOME/config.toml`, and trusts a
//! project (so loads its `.codex/hooks.json`) from `projects` in that same `config.toml`. A hook that rewrites a
//! call after hostd's gate allowed it was measured to work from every one of those places, so a crewmate that can
//! write them can take its calls out of hostd's decision. Where the agent is isolated, the answer is the file
//! system: `crew-runtime/codex-home/` is owned by the crew user, in the crewmate's group, mode `1770`. codex needs
//! the directory writable for its state (sessions, sqlite, the sign-in), the sticky bit keeps the crewmate from
//! changing, deleting or renaming what hostd put there, and hostd puts there the two files that decide: a
//! `config.toml` with the model and nothing else, and an empty `hooks.json`. Its own `~/.codex` is never read.
//!
//! [`sealed`] is what [`crate::crew::approval::unattended_ok`] asks before it lets an unattended task run on codex
//! without the A3 opt-in: a directory that is missing, not sticky, writable by anybody, or not owned by hostd
//! seals nothing.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::crew::spawn::layout::Isolated;
use crate::crew::store::EngineConfig;

#[cfg_attr(not(unix), allow(dead_code))]
/// The hook file codex reads next to `config.toml`: present, hostd's, and with nothing in it.
const HOOKS_JSON: &str = "{\"hooks\":{}}\n";

/// `$CODEX_HOME` of the crewmate whose runtime directory is `runtime` (`Isolated::runtime`).
pub(crate) fn dir(runtime: &Path) -> PathBuf {
    runtime.join("codex-home")
}

/// The environment of a command that runs `kind` as an isolated crewmate and must see the same home as its turns:
/// the sign-in terminal and the status check, so a sign-in lands where the turns read it. Only an engine whose gate is a
/// hook has one, and only where provisioning made the directory (an older helper did not: its sign-in stays in `$HOME`).
pub(crate) fn env_for(kind: &str, iso: &Isolated) -> Option<(&'static str, String)> {
    let home = iso.codex_home();
    // tree-access: existence of hostd's own directory in crew-runtime, nothing is read
    (super::gate_of(kind) == Some("pre_tool_use_hook") && home.is_dir())
        .then(|| ("CODEX_HOME", home.to_string_lossy().into_owned()))
}

#[cfg_attr(not(unix), allow(dead_code))]
/// A TOML basic string.
fn toml_str(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

#[cfg_attr(not(unix), allow(dead_code))]
/// What hostd puts in `config.toml`: how the run is allowed to go (codex never asks itself, and its own sandbox is
/// off: hostd's gate decides each call and the crewmate's Linux user, cgroup and firewall are the sandbox, as
/// they were for the config the crewmate wrote itself), the crewmate's model and base URL, nothing else. Everything
/// the agent could have put in its own file (a `[hooks]` table, a trusted project, a provider that is not the one
/// hostd knows) is gone with that file.
pub(crate) fn config_toml(engine: &EngineConfig) -> String {
    let mut out = String::from(
        "# Written by hostd before every turn. The crewmate cannot change it.\n\
         approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n",
    );
    if let Some(m) = engine.model.as_deref().filter(|m| !m.trim().is_empty()) {
        out.push_str(&format!("model = {}\n", toml_str(m)));
    }
    if let Some(u) = engine.base_url.as_deref().filter(|u| !u.trim().is_empty()) {
        out.push_str(&format!("openai_base_url = {}\n", toml_str(u)));
    }
    out
}

/// Write hostd's two files into `dir` (atomically, 0644, so the crewmate reads them and nothing else).
#[cfg(unix)]
pub(crate) fn render(dir: &Path, engine: &EngineConfig) -> std::io::Result<()> {
    for (name, body) in [
        ("config.toml", config_toml(engine)),
        ("hooks.json", HOOKS_JSON.to_string()),
    ] {
        let mode = atlas_core::fs::Mode::Exact(0o644); // tree-access: the mode of hostd's own file below
        // tree-access: hostd's own files in crew-runtime/codex-home (owned by the crew user, sticky); written atomically
        atlas_core::fs::write_atomic(&dir.join(name), body.as_bytes(), mode)?;
    }
    Ok(())
}

/// Nothing is isolated off Unix.
#[cfg(not(unix))]
pub(crate) fn render(_dir: &Path, _engine: &EngineConfig) -> std::io::Result<()> {
    Ok(())
}

/// Whether `dir` keeps the crewmate from planting a hook: a real directory (not a link) that hostd owns, that the
/// crewmate's group can write (codex needs it) and nobody else can, with the sticky bit, holding `config.toml` and
/// `hooks.json` that hostd owns and nobody but it can write. Reads metadata only, never follows a link.
#[cfg(unix)]
pub(crate) fn sealed(dir: &Path) -> bool {
    // tree-access: a trait for reading the metadata of hostd's own directory, no path is opened here
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    sealed_for(dir, me, |p| {
        // tree-access: metadata of hostd's own directory and files, never their content, never through a link
        std::fs::symlink_metadata(p)
            .ok()
            .map(|m| (m.is_dir(), m.is_file(), m.uid(), m.mode())) // tree-access: only the metadata of the link itself
    })
}

#[cfg(not(unix))]
pub(crate) fn sealed(_dir: &Path) -> bool {
    false
}

/// Whether the codex of `c` runs in a sealed home: `None` for a crewmate this does not concern (its engine's gate is
/// not a hook, or it is not an isolated Linux user), otherwise the answer of [`ensure`] for its directory. The
/// answer is kept in `hub.crew.unsealed`, which `atlas crew status`, the list and `info` read without touching disk.
/// Looked at first, rendered only when the home is not sealed yet (a crewmate's first task, before any turn).
pub(crate) fn seal_of(hub: &crate::server::Hub, c: &crate::crew::store::Crewmate) -> Option<bool> {
    let e = c.engine.as_ref()?;
    if super::gate_of(&e.kind) != Some("pre_tool_use_hook") {
        return None;
    }
    let iso = hub.crew.store.isolated(&c.id)?;
    let dir = iso.codex_home();
    let ok = sealed(&dir) || ensure(&dir, e);
    let mut unsealed = hub.crew.unsealed.lock();
    if ok {
        unsealed.remove(&c.id);
    } else {
        unsealed.insert(c.id.clone());
    }
    Some(ok)
}

/// What hostd does at start for every isolated codex crewmate whose home is not sealed (a server updated from before
/// the directory existed): asks the root helper to provision it again (idempotent: it makes the directory and the
/// modes of the layout), then renders hostd's files. The helper that cannot (an older binary still running as the
/// unit) leaves it unsealed, which `seal_of` records and the status says, with the command that updates the helper.
#[cfg(unix)]
pub(crate) fn repair(hub: &crate::server::Hub) {
    let Some(setup) = hub.crew.store.isolation() else {
        return;
    };
    let prov = crate::crew::spawn::provision::ProvClient::at(&setup.provision_socket);
    for c in hub.crew.store.list_crewmates() {
        if seal_of(hub, &c) != Some(false) {
            continue;
        }
        if let Some(iso) = hub.crew.store.isolated(&c.id)
            && let Err(e) = prov.provision(&iso.user)
        {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {}: the root helper did not make its codex home: {e}",
                c.id
            );
            continue;
        }
        seal_of(hub, &c);
    }
}

#[cfg(not(unix))]
pub(crate) fn repair(_hub: &crate::server::Hub) {}

/// Render hostd's files into `dir` and say whether the directory is then sealed: what a turn and
/// `approval::unattended_ok` both ask. A directory hostd cannot write (provisioning made it before this existed, or
/// not at all) renders nothing and seals nothing.
pub(crate) fn ensure(dir: &Path, engine: &EngineConfig) -> bool {
    render(dir, engine).is_ok() && sealed(dir)
}

#[cfg_attr(not(unix), allow(dead_code))]
/// [`sealed`] over `stat`, which answers `(is_dir, is_file, uid, mode)` for a path: pure, so every way a seal is
/// broken is a test.
fn sealed_for(
    dir: &Path,
    hostd_uid: u32,
    stat: impl Fn(&Path) -> Option<(bool, bool, u32, u32)>,
) -> bool {
    let Some((is_dir, _, uid, mode)) = stat(dir) else {
        return false;
    };
    let dir_ok = is_dir
        && uid == hostd_uid
        && mode & 0o1000 != 0 // sticky: the crewmate cannot delete or rename what is not its own
        && mode & 0o020 != 0 // the crewmate's group can write: codex keeps its state here
        && mode & 0o002 == 0; // nobody else can
    dir_ok
        && ["config.toml", "hooks.json"].iter().all(|name| {
            stat(&dir.join(name)).is_some_and(|(_, is_file, uid, mode)| {
                is_file && uid == hostd_uid && mode & 0o022 == 0
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTD: u32 = 900;
    const CM: u32 = 1001;

    /// A sealed home as the stat of each path says it is; one field changed breaks it.
    fn stat_of(
        dir_mode: u32,
        dir_uid: u32,
        file_mode: u32,
        file_uid: u32,
        missing: Option<&'static str>,
    ) -> impl Fn(&Path) -> Option<(bool, bool, u32, u32)> {
        move |p: &Path| {
            let name = p.file_name().unwrap().to_str().unwrap();
            if Some(name) == missing {
                None
            } else if name == "codex-home" {
                Some((true, false, dir_uid, dir_mode))
            } else {
                Some((false, true, file_uid, file_mode))
            }
        }
    }

    fn sealed_with(
        dir_mode: u32,
        dir_uid: u32,
        file_mode: u32,
        file_uid: u32,
        missing: Option<&'static str>,
    ) -> bool {
        sealed_for(
            Path::new("/x/crew-runtime/codex-home"),
            HOSTD,
            stat_of(dir_mode, dir_uid, file_mode, file_uid, missing),
        )
    }

    // What provisioning makes (`crew:crewmate 1770`) and what `render` writes (0644, hostd's) is a seal.
    #[test]
    fn the_directory_provisioning_makes_with_hostds_two_files_is_sealed() {
        assert!(sealed_with(0o41770, HOSTD, 0o100644, HOSTD, None));
    }

    // Every way the seal can be missing says no: that is what keeps a crewmate that can plant a hook away from the
    // A3 opt-in being lifted.
    #[test]
    fn a_home_the_crewmate_could_change_something_in_is_not_sealed() {
        // not sticky: the crewmate could rename hooks.json over hostd's
        assert!(!sealed_with(0o40770, HOSTD, 0o100644, HOSTD, None));
        // anybody could write
        assert!(!sealed_with(0o41777, HOSTD, 0o100644, HOSTD, None));
        // the crewmate's group could not write: codex cannot even start
        assert!(!sealed_with(0o41750, HOSTD, 0o100644, HOSTD, None));
        // the crewmate owns the directory: it can delete anything in it
        assert!(!sealed_with(0o41770, CM, 0o100644, HOSTD, None));
        // hostd's file is the crewmate's, or writable by its group
        assert!(!sealed_with(0o41770, HOSTD, 0o100644, CM, None));
        assert!(!sealed_with(0o41770, HOSTD, 0o100664, HOSTD, None));
        // not rendered yet
        assert!(!sealed_with(
            0o41770,
            HOSTD,
            0o100644,
            HOSTD,
            Some("hooks.json")
        ));
        assert!(!sealed_with(
            0o41770,
            HOSTD,
            0o100644,
            HOSTD,
            Some("config.toml")
        ));
        assert!(!sealed_with(
            0o41770,
            HOSTD,
            0o100644,
            HOSTD,
            Some("codex-home")
        ));
    }

    #[test]
    fn config_toml_carries_the_model_and_base_url_and_nothing_an_agent_could_have_written() {
        let e = EngineConfig {
            kind: "codex".into(),
            provider: Some("p".into()),
            base_url: Some("https://x.example/v1".into()),
            model: Some("gpt \"x\"".into()),
        };
        let t = config_toml(&e);
        assert!(t.contains("model = \"gpt \\\"x\\\"\"\n"), "{t}");
        assert!(
            t.contains("openai_base_url = \"https://x.example/v1\"\n"),
            "{t}"
        );
        // Only these keys, one per line, after the comment: the run mode first, then what the crewmate named.
        let keys: Vec<_> = t
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| l.split(" = ").next().unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "approval_policy",
                "sandbox_mode",
                "model",
                "openai_base_url"
            ],
            "{t}"
        );
        // Nothing named: nothing but the comment.
        let bare = config_toml(&EngineConfig {
            kind: "codex".into(),
            provider: None,
            base_url: None,
            model: Some("  ".into()),
        });
        assert!(
            !bare.contains("model") && !bare.contains("openai_base_url"),
            "{bare}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn render_writes_both_files_whole_and_readable_and_a_second_render_replaces_them() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let e = |m: &str| EngineConfig {
            kind: "codex".into(),
            provider: None,
            base_url: None,
            model: Some(m.into()),
        };
        render(t.path(), &e("one")).unwrap();
        render(t.path(), &e("two")).unwrap();
        let cfg = std::fs::read_to_string(t.path().join("config.toml")).unwrap();
        assert!(cfg.contains("model = \"two\""), "{cfg}");
        assert_eq!(
            std::fs::read_to_string(t.path().join("hooks.json")).unwrap(),
            HOOKS_JSON
        );
        for f in ["config.toml", "hooks.json"] {
            let mode = std::fs::metadata(t.path().join(f))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o644, "{f}");
        }
        // The real stat of a directory this test made is not sealed: not sticky.
        assert!(!sealed(t.path()));
    }
}
